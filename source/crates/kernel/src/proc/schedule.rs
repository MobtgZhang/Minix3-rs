//! Scheduler – CFS (Completely Fair Scheduler) with priority queues.
//!
//! All architecture-specific concerns (context switch, idle, halt) are
//! delegated to the `arch` crate. The scheduler itself is ISA-agnostic.
//!
//! CFS (Completely Fair Scheduler) tracks "virtual runtime" (vruntime) for
//! each process. The process with the lowest vruntime is selected to run next,
//! ensuring fair CPU time distribution.
//!
//! SMP Support:
//! - Per-CPU scheduling queues
//! - IPI-based preemption
//! - CPU affinity support

#![no_std]

use spin::Mutex;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::proc::{pcb, pcb::Process, pcb::State};
use crate::smp;

// CFS functions are re-exported from proc::cfs via proc/mod.rs
// Use: crate::proc::cfs::enqueue, crate::proc::cfs::dequeue, etc.

/// Maximum CPUs for scheduling
const MAX_SCHED_CPUS: usize = 64;

/// Index of the currently running process inside `PROCS`.
///
/// The slot 0 is reserved for the BSP / idle loop and slot 1 for the
/// first server we bring up (system task). In a multi-process build the
/// scheduler advances `CURR` whenever it picks the next ready slot.
static CURR: AtomicUsize = AtomicUsize::new(0);

/// Per-CPU current process index (index by CPU ID)
static CPU_CURRENT: [AtomicUsize; MAX_SCHED_CPUS] = 
    [const { AtomicUsize::new(0) }; MAX_SCHED_CPUS];

/// Per-CPU next process index (index by CPU ID)
static CPU_NEXT: [Mutex<usize>; MAX_SCHED_CPUS] = 
    [const { Mutex::new(2) }; MAX_SCHED_CPUS];

/// Per-CPU scheduler active flag
static CPU_ACTIVE: [AtomicUsize; MAX_SCHED_CPUS] = 
    [const { AtomicUsize::new(0) }; MAX_SCHED_CPUS];

/// Yield the current process and pick the next one to run using CFS.
pub fn schedule() {
    // Get current CPU ID
    #[cfg(feature = "smp")]
    let cpu_id = smp::current_cpu() as usize;
    #[cfg(not(feature = "smp"))]
    let cpu_id = 0;

    let curr = CPU_CURRENT[cpu_id].load(Ordering::Relaxed);

    // Update vruntime for current process before scheduling
    // This is done by calculating how long the process ran
    if curr != 0 {
        let table = super::procs_lock();
        if let Some(ref proc) = table[curr] {
            // Get current timestamp and calculate delta
            let _now = arch::read_timestamp();
            // delta_exec in nanoseconds (simplified - using fixed time quantum)
            let delta_exec = 1_000_000u64; // 1ms as a tick approximation
            let delta_vruntime = proc.calc_vruntime_delta(delta_exec);

            // Update CFS with new vruntime
            drop(table);
            crate::proc::cfs::cfs_update_curr(cpu_id, curr, delta_vruntime);
        }
    }

    // Use CFS to pick the next process
    let mut next_slot = None;

    // First, try CFS if the feature is enabled
    #[cfg(feature = "cfs")]
    {
        if let Some(slot) = crate::proc::cfs::cfs_pick_next(cpu_id) {
            next_slot = Some(slot);
        }
    }

    // Fallback: round-robin if CFS didn't return a process
    if next_slot.is_none() {
        let mut next = CPU_NEXT[cpu_id].lock();
        *next = (*next + 1) % pcb::slots();
        next_slot = Some(*next);
    }

    let n = next_slot.unwrap_or(0);

    // Early exit if no change
    if curr == n {
        return;
    }

    let mut table = super::procs_lock();
    let prev_idx = curr;
    let next_alive = table[n].is_some();
    let prev_alive = table[prev_idx].is_some();
    if !next_alive || !prev_alive {
        return;
    }

    // Remove current process from CFS queue (it will be re-enqueued when it runs again)
    #[cfg(feature = "cfs")]
    {
        crate::proc::cfs::dequeue(cpu_id, prev_idx);
    }

    // Update states in-place.
    if let Some(prev) = table[prev_idx].as_mut() {
        if prev.state == State::Running {
            prev.state = State::Ready;
        }
        // Re-enqueue prev process with updated vruntime
        #[cfg(feature = "cfs")]
        {
            crate::proc::cfs::enqueue(cpu_id, prev_idx, prev.vruntime);
        }
    }
    if let Some(next_proc) = table[n].as_mut() {
        next_proc.state = State::Running;
    }

    // Store current PID for this CPU
    CPU_CURRENT[cpu_id].store(n, Ordering::Relaxed);
    CURR.store(n, Ordering::Relaxed);

    // Drop the table guard before the unsafe context switch to avoid
    // holding a spinlock across an unbounded period.
    let prev_ctx_ptr: *mut arch::context::Context =
        &mut table[prev_idx].as_mut().unwrap().context as *mut _;
    let next_ctx_ptr: *const arch::context::Context =
        &table[n].as_ref().unwrap().context as *const _;
    drop(table);

    unsafe {
        arch::context_switch(prev_ctx_ptr, next_ctx_ptr);
    }

    // Restore Running on the way back.
    let mut table = super::procs_lock();
    if let Some(p) = table[prev_idx].as_mut() {
        if p.state == State::Ready {
            p.state = State::Running;
        }
    }
}

/// Schedule from IPI (called when receiving scheduler IPI)
/// This preempts the current process and may trigger a reschedule
pub fn smp_schedule() {
    // Check if we have a pending sched IPI
    // In a full implementation, we would check the per-CPU flag
    // For now, just trigger a schedule
    schedule();
}

/// Entry point of the scheduler. Once we have at least the idle and system
/// tasks online, this loops forever: for every timer tick we call
/// `schedule()`; otherwise we park the CPU until the next interrupt.
pub fn run() -> ! {
    // Get current CPU ID
    #[cfg(feature = "smp")]
    let cpu_id = smp::current_cpu() as usize;
    #[cfg(not(feature = "smp"))]
    let cpu_id = 0;

    common::info!("scheduler: online (preemptive) on CPU {}", cpu_id);
    
    // Mark this CPU as active
    CPU_ACTIVE[cpu_id].store(1, Ordering::Relaxed);

    // Mark first real process as Running so it picks up on the first switch.
    {
        let mut table = super::procs_lock();
        if let Some(p) = &mut table[1] {
            p.state = State::Running;
        }
        CPU_CURRENT[cpu_id].store(1, Ordering::Relaxed);
        CURR.store(1, Ordering::Relaxed);
    }
    
    loop {
        arch::idle();
        
        // Check for pending scheduler IPI
        #[cfg(feature = "smp")]
        {
            if crate::smp::check_sched_ipi() {
                schedule();
            }
        }
        
        schedule();
    }
}

/// Returns the index of the process currently holding the CPU.
pub fn current_idx() -> usize {
    CURR.load(Ordering::Relaxed)
}

pub fn current_pid() -> usize {
    current_idx()
}

/// Look up the current process by mutable reference.
pub fn current() -> Option<Process> {
    let table = super::procs_lock();
    table[current_idx()].clone()
}

/// Set CPU affinity for a process
pub fn set_affinity(slot: usize, affinity: u32) -> bool {
    let mut table = super::procs_lock();
    if let Some(ref mut p) = table[slot] {
        p.cpu_affinity = affinity;
        true
    } else {
        false
    }
}

/// Get CPU affinity for a process
pub fn get_affinity(slot: usize) -> u32 {
    let table = super::procs_lock();
    if let Some(ref p) = table[slot] {
        p.cpu_affinity
    } else {
        0xFFFFFFFF // All CPUs
    }
}

/// Migrate a process to a specific CPU
/// Returns true if migration was initiated
pub fn migrate_to(slot: usize, cpu_id: u32) -> bool {
    // Get current CPU
    #[cfg(feature = "smp")]
    let current_cpu = smp::current_cpu();
    #[cfg(not(feature = "smp"))]
    let current_cpu = 0;

    // If already on target CPU, nothing to do
    if current_cpu == cpu_id {
        return true;
    }

    // Get process
    let mut table = super::procs_lock();
    if let Some(ref mut p) = table[slot] {
        // Update CPU affinity
        p.cpu_affinity = 1 << cpu_id;
        p.current_cpu = cpu_id;
        
        // If this is the current process, we need to trigger migration
        if current_idx() == slot {
            // Send scheduler IPI to target CPU to pick up this process
            #[cfg(feature = "smp")]
            {
                crate::smp::send_sched_ipi(cpu_id);
            }
        }
        
        true
    } else {
        false
    }
}

static NEXT_PID: Mutex<usize> = Mutex::new(2);

// Per-CPU load tracking for SMP load balancing
static CPU_LOAD: [Mutex<u32>; MAX_SCHED_CPUS] =
    [const { Mutex::new(0) }; MAX_SCHED_CPUS];

/// Select the best CPU for a process (load balancing)
/// 
/// This function implements the pick_cpu() logic from Minix's schedule.c.
/// It selects the least loaded CPU that the process is allowed to run on.
/// 
/// System processes are restricted to the BSP, while user processes can
/// run on any available CPU with load balancing.
pub fn pick_cpu(proc: &Process) -> u32 {
    #[cfg(feature = "smp")]
    {
        let cpu_count = smp::get_cpu_count();
        if cpu_count <= 1 {
            return 0; // Only BSP available
        }
        
        // System processes (priv_level == 0) run on BSP only
        if proc.priv_level == 0 {
            return smp::BSP_CPU_ID;
        }
        
        // Find the least loaded CPU in the affinity mask
        let mut best_cpu = 0u32;
        let mut min_load = u32::MAX;
        
        for cpu in 0..cpu_count as u32 {
            // Check if CPU is available
            if !smp::cpu_is_online(cpu) {
                continue;
            }
            
            // Check CPU affinity
            if (proc.cpu_affinity & (1 << cpu)) == 0 {
                continue;
            }
            
            // Get CPU load
            let load = *CPU_LOAD[cpu as usize].lock();
            
            if load < min_load {
                min_load = load;
                best_cpu = cpu;
            }
        }
        
        common::debug!(
            "schedule: pick_cpu for {:?} best_cpu={} load={}",
            proc.endpoint,
            best_cpu,
            min_load
        );
        
        best_cpu
    }
    
    #[cfg(not(feature = "smp"))]
    {
        0 // Only BSP available in non-SMP mode
    }
}

/// Balance scheduling queues across CPUs
/// 
/// This function is called periodically to balance the scheduling queues.
/// It implements the balance_queues() logic from Minix's schedule.c.
///
/// The goal is to periodically boost the priority of processes that have
/// been waiting for too long in lower priority queues.
pub fn balance_queues() {
    #[cfg(feature = "smp")]
    {
        let cpu_count = smp::get_cpu_count();
        
        for cpu in 0..cpu_count as usize {
            // Get load of this CPU
            let load = *CPU_LOAD[cpu].lock();
            
            // If load is very low, we could migrate processes
            // For now, this is a placeholder for the full load balancing algorithm
            if load > 10 {
                // High load - consider offloading
                common::debug!("schedule: CPU {} has high load {}", cpu, load);
            }
        }
        
        common::debug!("schedule: queue balancing complete");
    }
}

/// Update CPU load after process state change
/// 
/// Called when a process is added to or removed from a CPU's run queue.
pub fn update_cpu_load(cpu: usize, delta: i32) {
    if cpu >= MAX_SCHED_CPUS {
        return;
    }
    
    let mut load = CPU_LOAD[cpu].lock();
    if delta > 0 {
        *load = load.saturating_add(delta as u32);
    } else {
        *load = load.saturating_sub((-delta) as u32);
    }
}

/// Get the current load of a CPU
pub fn get_cpu_load(cpu: usize) -> u32 {
    if cpu >= MAX_SCHED_CPUS {
        return 0;
    }
    *CPU_LOAD[cpu].lock()
}

/// Periodic queue balance timer callback
///
/// This should be called by the scheduler timer to periodically
/// balance the queues. In a full implementation, this would be
/// registered as a periodic callback.
pub fn on_timer_tick() {
    // Balance queues periodically
    // In a full implementation, this would be controlled by a counter
    // to only balance every N ticks
    balance_queues();

    // Process pending async sends
    // This delivers any queued async messages to receivers that are ready
    crate::kernel_missing::process_async_sends();

    // Update CPU time accounting for current process
    let slot = current_idx();
    let mut table = super::procs_lock();
    if let Some(ref mut p) = table[slot] {
        if p.priv_level == 0 {
            // Kernel process - add to system time
            p.add_stime(1);
        } else {
            // User process - add to user time
            p.add_utime(1);
        }
        // Check CPU time limit
        if p.check_cputime_limit() {
            common::info!(
                "proc: slot {} exceeded CPU time limit ({} seconds)",
                slot,
                p.cputime_limit
            );
            // Signal the process (SIGXCPU)
            p.pending_signals |= 1 << (24 - 1); // SIGXCPU = 24
        }
    }
}