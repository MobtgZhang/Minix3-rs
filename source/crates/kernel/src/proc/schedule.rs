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



use spin::Mutex;
use core::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "smp")]
use crate::smp;
use crate::proc::{pcb, pcb::Process, pcb::State};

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

/// Per-CPU scheduler active flag
static CPU_ACTIVE: [AtomicUsize; MAX_SCHED_CPUS] = 
    [const { AtomicUsize::new(0) }; MAX_SCHED_CPUS];

/// The idle task body (runs in slot 0 when nothing else is ready): enable
/// interrupts and park until the next tick, then try to find work again.
extern "C" fn idle_main() -> ! {
    arch::enable_irqs();
    loop {
        schedule();
        arch::idle();
    }
}

/// Seed slot 0 with the idle task. Must be called once before the first
/// `schedule()`: the scheduler parks on slot 0 whenever nothing is ready.
fn seed_idle() {
    const IDLE_STACK_SIZE: usize = 16 * 1024;
    // Aligned static stack for the idle task (its address is stable).
    //
    // Must be a *writable* global: an immutable zero-initialised static
    // would be placed in `.rodata`, so the idle task's stack would sit
    // inside the kernel image's read-only data and every idle-frame push
    // would corrupt kernel constants. `static mut` keeps it in `.bss`
    // (same pattern as the boot stack in main.rs).
    #[repr(C, align(16))]
    struct IdleStack([u8; IDLE_STACK_SIZE]);
    static mut IDLE_STACK: IdleStack = IdleStack([0; IDLE_STACK_SIZE]);

    let base = &raw mut IDLE_STACK as *const u8 as u64;
    let top = (base + IDLE_STACK_SIZE as u64) & !0xF_u64;

    let mut table = super::procs_lock();
    if table[0].is_none() {
        // No idle process yet (slot 0 is normally created by proc::init).
        table[0] = Some(super::pcb::Process::new_idle());
    }
    let idle = table[0].as_mut().unwrap();
    idle.state = State::Ready;
    idle.kstack = base as usize;
    idle.kstack_top = top;
    arch::set_kernel_context(&mut idle.context, idle_main as extern "C" fn() -> ! as u64, top);
}

/// Yield the current process and pick the next one to run.
///
/// Reentrancy is handled with interrupts disabled rather than a global
/// flag: `schedule_inner` "returns" only after this stack is resumed
/// (possibly much later), so a global busy-flag would wrongly block every
/// other context from scheduling while this process is parked. Instead we
/// disable interrupts for the duration; `was_enabled` lives on this
/// process's kernel stack and is restored when it comes back.
pub fn schedule() {
    let was_enabled = arch::disable_irqs();
    // A tick can arrive while the interrupted context holds the process
    // table lock: kernel syscall paths (fork, wait4, …) hold it across
    // sections that IRQ entry can preempt. Blocking on the lock here
    // self-deadlocks the only running CPU — the holder resumes only
    // when this trap unwinds, and this trap cannot unwind while it
    // spins. Probe the lock instead: when the table is busy, keep the
    // current slice and retry on the next tick. The console wake flag
    // survives untouched, so the blocked waiter is woken by a later
    // schedule() once the holder releases the table.
    let probed = super::procs_try_lock();
    if probed.is_none() {
        arch::restore_irqs(was_enabled);
        return;
    }
    drop(probed);
    // Deliver any pending console wakeups before picking.
    crate::usys::wake_console_waiter();

    schedule_inner(false);
    arch::restore_irqs(was_enabled);
}

/// Like [`schedule`], but never lets the current process keep the CPU when
/// it is no longer runnable (exit / execve / block). Used by paths that
/// must not return to the caller's old context.
pub fn schedule_force() {
    let was_enabled = arch::disable_irqs();
    schedule_inner(true);
    arch::restore_irqs(was_enabled);
}

/// Switch straight into a freshly seeded user context (the execve success
/// path). The current kernel call chain is abandoned: the outgoing register
/// state is saved into a scratch context that is never resumed, so the
/// seeded context survives the switch and the process re-enters ring 3 at
/// its new image. Going through `schedule_force()` cannot work — its
/// switch-out would overwrite the seeded context with a resume-here rip,
/// and the process would return into the dead execve call chain.
///
/// CR3, the TSS kernel-stack pointer and CURR already belong to `slot`
/// (we are running on its stack), so only the context switch is needed.
/// The seeded context's rflags (IF=1) re-enable interrupts on the way in.
pub fn exec_reenter(slot: usize) -> ! {
    // Scratch context for the outgoing (abandoned) register state.
    // exec_reenter is single-direction (never returns) and runs with
    // interrupts disabled, so the scratch is never read again and needs
    // no locking — a Mutex here would be held forever and deadlock any
    // subsequent execve.
    static mut SCRATCH: arch::context::Context = arch::context::Context::empty();

    let _ = arch::disable_irqs();

    let next_ctx: *const arch::context::Context = {
        let table = super::procs_lock();
        // Point the architecture's "current kernel stack" register at the
        // exec'd image's kernel stack BEFORE entering it. On x86 the TSS
        // already belongs to `slot` (the execve ran on its own stack), but
        // on RISC-V `sscratch` still holds whatever stack the exec call
        // chain ran on — the boot stack for `spawn_init` — and the image's
        // first trap would otherwise land there, clobbering whatever
        // statics sit at that stack's tail.
        let top = {
            let p = table[slot].as_ref().unwrap();
            (p.kstack + pcb::KSTACK_SIZE) & !0xF
        };
        arch::set_kernel_stack(top as u64);
        &table[slot].as_ref().unwrap().context as *const _
    };
    // `&raw mut` on a `static mut` is a raw borrow and needs no unsafe; the
    // call itself dereferences it, so it stays inside an unsafe block.
    let scratch_ptr: *mut arch::context::Context = &raw mut SCRATCH;
    unsafe {
        arch::context_switch(scratch_ptr, next_ctx);
    }
    unreachable!("scheduler: exec_reenter context_switch returned")
}


fn schedule_inner(force: bool) {
    // Get current CPU ID
    #[cfg(feature = "smp")]
    let cpu_id = smp::current_cpu() as usize;
    #[cfg(not(feature = "smp"))]
    let cpu_id = 0;

    let curr = CPU_CURRENT[cpu_id].load(Ordering::Relaxed);

    // Pick the next ready slot, scanning forward from the current one so
    // every runnable process gets a round-robin slice.
    let mut next_slot: Option<usize> = None;
    {
        let mut table = super::procs_lock();
        let now = crate::fault::ticks();
        let mut k = 1;
        while k < pcb::slots() {
            let idx = (curr + k) % pcb::slots();
            // Slot 0 is the idle task. It must only run when no other
            // process is ready; otherwise the wrap-around scan would let
            // idle preempt a just-exited child's parent before wait4 resumes.
            if idx == 0 {
                k += 1;
                continue;
            }
            if let Some(p) = &mut table[idx] {
                if matches!(p.state, State::Sleeping(deadline) if now >= deadline) {
                    p.state = State::Ready;
                }
                let runnable = (p.state == State::Ready || p.state == State::Running)
                    && arch::context_entry(&p.context) != 0
                    && arch::context_stack(&p.context) != 0;
                if runnable {
                    next_slot = Some(idx);
                    break;
                }
            }
            k += 1;
        }
        // Nothing else ready: if the current process is still runnable,
        // it simply keeps the CPU (unless a switch was forced).
        if next_slot.is_none() {
            let curr_runnable = if let Some(p) = &table[curr] {
                (p.state == State::Ready || p.state == State::Running)
                    && arch::context_entry(&p.context) != 0
                    && arch::context_stack(&p.context) != 0
            } else {
                false
            };
            if curr_runnable && !force {
                return;
            }
            // Park on the idle task.
            next_slot = Some(0);
            if curr == 0 {
                return;
            }
        }
    }

    let n = next_slot.unwrap_or(0);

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
        // Update vruntime accounting for the incoming process.
        next_proc.add_vruntime(1);
    }

    // Capture the incoming process's address space and kernel stack top
    // before dropping the lock. The CR3 switch happens before the context
    // switch: kernel mappings are shared across all page tables, so the
    // remainder of this function runs identically under the new CR3.
    let next_cr3 = table[n].as_ref().unwrap().cr3;
    let next_kstack_top = {
        let base = table[n].as_ref().unwrap().kstack as u64;
        (base + pcb::KSTACK_SIZE as u64) & !0xF_u64
    };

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
        // Switch address space: user processes run on their own PML4;
        // kernel processes fall back to the boot (kernel) page table.
        let target_cr3 = if next_cr3 != 0 {
            next_cr3
        } else {
            crate::mm::pmap::kernel_pt()
        };
        if target_cr3 != 0 {
            arch::write_page_table_root(target_cr3);
        }
        // On x86 the ring-3 gate reads the kernel stack pointer from the
        // TSS; other architectures keep their own trap stack state.
        arch::set_kernel_stack(next_kstack_top);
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

/// Entry point of the scheduler. Seeds the idle task, then loops forever:
/// `schedule()` picks the next ready slot; when nothing is ready we park
/// on the idle task (slot 0).
pub fn run() -> ! {
    // Get current CPU ID
    #[cfg(feature = "smp")]
    let cpu_id = smp::current_cpu() as usize;
    #[cfg(not(feature = "smp"))]
    let cpu_id = 0;

    common::info!("scheduler: online on CPU {}", cpu_id);

    // Mark this CPU as active
    CPU_ACTIVE[cpu_id].store(1, Ordering::Relaxed);

    // Slot 0 is the idle task; slot 1 was the boot-time "system" shell,
    // which user mode replaces — mark it dead so the scheduler never
    // switches into its unseeded context.
    seed_idle();
    {
        let mut table = super::procs_lock();
        if let Some(p) = &mut table[1] {
            if arch::context_entry(&p.context) == 0 {
                p.state = State::Dead;
            }
        }
        // Start executing the idle task: it will pick up real work on the
        // first schedule() pass.
        CPU_CURRENT[cpu_id].store(0, Ordering::Relaxed);
        CURR.store(0, Ordering::Relaxed);
    }

    unsafe {
        // Enter the idle task's context (rip = idle_main). Never returns.
        let (prev_ctx, idle_ctx): (*mut arch::context::Context, *const arch::context::Context) = {
            let mut table = super::procs_lock();
            let idle_ctx: *const arch::context::Context =
                &table[0].as_ref().unwrap().context;
            let prev_ctx: *mut arch::context::Context =
                &mut table[1].as_mut().unwrap().context;
            (prev_ctx, idle_ctx)
        };
        arch::context_switch(prev_ctx, idle_ctx);
    }
    unreachable!("scheduler: context_switch into idle returned")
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
#[allow(unused_variables)]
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
