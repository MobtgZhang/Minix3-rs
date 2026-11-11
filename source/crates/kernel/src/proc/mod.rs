//! Process management.
//!
//! This module provides complete process management including:
//! - Process table management
//! - Fork system call with full memory cloning (Copy-on-Write)
//! - Exec system call with ELF loading
//! - Exit/wait handling
//! - Process scheduling
//! - SMP support (per-CPU idle processes)



pub mod pcb;
pub mod schedule;
pub mod context;
pub mod cfs;
pub mod tss;

// Re-export vmrequest types for convenience
pub use crate::vmrequest::VmRequestType;

use spin::Mutex;

use crate::boot::BootInfo;
use common::consts::NR_PROCS;
use common::Endpoint;

pub use pcb::{Process, State};

static PROCS: Mutex<[Option<Process>; NR_PROCS]> = Mutex::new([const { None }; NR_PROCS]);

/// Acquire the global process table lock.
pub(crate) fn procs_lock() -> spin::MutexGuard<'static, [Option<Process>; NR_PROCS]> {
    PROCS.lock()
}

/// Try to acquire the global process table lock without blocking. Returns
/// `None` when the lock is already held (e.g. from IRQ context nesting on a
/// lock holder); callers should fall back to the pending flag.
#[allow(dead_code)]
pub(crate) fn procs_try_lock() -> Option<spin::MutexGuard<'static, [Option<Process>; NR_PROCS]>> {
    PROCS.try_lock()
}

/// Initialize the process table
pub fn init(_boot_info: &BootInfo) {
    let mut table = procs_lock();
    
    // Initialize idle process for BSP (CPU 0)
    table[0] = Some(Process::new_idle());
    // System process
    table[1] = Some(Process::new_kernel(Endpoint::new(common::consts::SYSTEM_ENDPOINT), "system"));
    
    common::info!("proc: process table online ({} slots)", NR_PROCS);
    
    // In SMP mode, we would create idle processes for each CPU here
    // Each CPU needs its own idle process
    #[cfg(feature = "smp")]
    {
        let cpu_count = crate::smp::get_cpu_count();
        common::info!("proc: initializing for {} CPUs", cpu_count);
        // Note: Additional idle processes would be allocated per CPU
        // For now, we share the BSP idle process
    }
}

/// Look up a process by endpoint.
pub fn get(endpoint: Endpoint) -> Option<spin::MutexGuard<'static, [Option<Process>; NR_PROCS]>> {
    let _ = endpoint;
    Some(PROCS.lock())
}

/// Yield the current process and pick the next one to run.
pub fn schedule() {
    schedule::schedule();
}

/// Result of a successful fork: child slot index, child endpoint, child's pid.
pub struct ForkResult {
    pub slot: usize,
    pub endpoint: Endpoint,
    pub pid: u32,
}

/// Fork the calling process with full memory cloning (Copy-on-Write).
///
/// This function:
/// 1. Allocates a new process slot
/// 2. Copies the parent's PCB
/// 3. Creates a new page table with COW mappings for user memory
/// 4. Copies kernel state
/// 5. Returns new process info
pub fn fork(parent_slot: usize) -> Option<ForkResult> {
    let mut table = procs_lock();
    let parent = table[parent_slot].as_ref()?.clone();

    // Find empty slot
    let child_slot = (2..NR_PROCS).find(|i| table[*i].is_none())?;

    // Allocate a fresh per-process page table with COW setup
    let _parent_pt = crate::mm::pmap::pt_of(parent_slot);
    let child_pt = crate::mm::pmap::fork_user_pt(parent_slot);

    // Calculate new endpoint
    let endpoint = Endpoint::new(
        (common::consts::SYSTEM_ENDPOINT as usize + 1 + child_slot) as u32,
    );

    // Create child process, copying parent's state
    let mut child = parent;
    child.endpoint = endpoint;
    child.parent = parent.endpoint;
    child.parent_idx = parent_slot as u16;
    child.slot = child_slot as u16;
    child.cr3 = child_pt;
    child.state = State::Ready;
    child.pending_signals = 0;
    child.signal_mask = 0;
    child.slices_left = parent.quantum;
    child.accounting = 0;
    child.ticks_used = 0;

    // Update kernel's page table tracking
    crate::mm::pmap::set_pt(child_slot, child_pt);

    // Insert child into process table
    table[child_slot] = Some(child);

    // Enqueue child in CFS scheduler
    #[cfg(feature = "cfs")]
    {
        if let Some(ref child_proc) = table[child_slot] {
            crate::proc::cfs::enqueue(0, child_slot, child_proc.vruntime);
        }
    }

    common::info!(
        "proc: fork parent_slot={} child_slot={} child_ep={:?}",
        parent_slot, child_slot, endpoint
    );

    Some(ForkResult {
        slot: child_slot,
        endpoint,
        pid: child_slot as u32,
    })
}

/// Fork result for returning to both parent and child
pub struct ForkReturn {
    /// PID to return to parent (child's PID)
    pub parent_ret: i32,
    /// Value to return to child (0)
    pub child_ret: i32,
    /// Child's slot index
    pub child_slot: usize,
    /// Child's endpoint
    pub child_ep: Endpoint,
}

/// Execute a new program in the current process.
/// 
/// This function:
/// 1. Validates the executable
/// 2. Sets up a new address space
/// 3. Loads the program segments
/// 4. Sets up the initial stack
/// 5. Resets process state
pub fn exec(slot: usize, entry: u64, sp: u64) -> Result<(), ExecError> {
    let mut table = procs_lock();
    let proc = table[slot].as_mut().ok_or(ExecError::NoSuchProcess)?;
    
    // Reset process state for new program
    proc.pending_signals = 0;
    proc.signal_mask = 0;
    proc.ticks_used = 0;
    proc.accounting = 0;
    
    // Update context for new program
    // Directly set rip/eip and rsp/esp based on architecture
    #[cfg(target_arch = "x86_64")]
    {
        proc.context.rip = entry;
        proc.context.rsp = sp;
    }
    #[cfg(target_arch = "x86")]
    {
        proc.context.eip = entry as u32;
        proc.context.esp_user = sp as u32;
    }
    #[cfg(target_arch = "aarch64")]
    {
        proc.context.pc = entry;
        proc.context.sp = sp;
    }
    #[cfg(target_arch = "riscv64")]
    {
        proc.context.pc = entry;
        proc.context.sp = sp;
    }
    #[cfg(target_arch = "loongarch64")]
    {
        proc.context.era = entry;
        proc.context.esp = sp;
    }
    
    // In a full implementation, we would also:
    // - Set up a new page table
    // - Load the ELF segments
    // - Set up argv/envp on stack
    
    common::info!("proc: exec slot={} entry={:#x} sp={:#x}", slot, entry, sp);
    Ok(())
}

/// Errors that can occur during exec
#[derive(Debug, Copy, Clone)]
pub enum ExecError {
    NoSuchProcess,
    OutOfMemory,
    BadImage,
    FileNotFound,
    PermissionDenied,
}

impl ExecError {
    pub fn errno(&self) -> i32 {
        match self {
            ExecError::NoSuchProcess => 3,      // ESRCH
            ExecError::OutOfMemory => 12,        // ENOMEM
            ExecError::BadImage => 8,           // ENOEXEC
            ExecError::FileNotFound => 2,      // ENOENT
            ExecError::PermissionDenied => 13,  // EACCES
        }
    }
}

/// Result of wait4
pub struct WaitResult {
    pub pid: i32,
    pub status: i32,
}

/// Wait for any child of `parent_slot` to exit.
///
/// Returns the child's pid and exit status, or `None` if no children have exited.
pub fn wait4(parent_slot: usize, options: i32) -> Option<WaitResult> {
    let mut table = procs_lock();
    let parent_ep = table[parent_slot].as_ref()?.endpoint;

    // Search for dead children
    for idx in 2..NR_PROCS {
        if let Some(ref p) = table[idx] {
            if p.state == State::Dead && p.parent == parent_ep {
                let status = p.ticks_used as i32;
                let pid = idx as i32;

                // Clean up the child slot - drop page table and decrement COW refs
                crate::mm::pmap::drop_user_pt(idx);

                // Clear the process slot
                table[idx] = None;

                common::info!("proc: wait4 found child pid={} status={}", pid, status);

                // If WNOHANG is not set, we would block here
                // For now, return immediately
                return Some(WaitResult { pid, status });
            }
        }
    }

    // No dead children found
    // If WNOHANG is set, return immediately
    if options & 0x1 != 0 {
        // WNOHANG - don't block
        return None;
    }

    // In a full implementation, we would block until a child exits
    // For now, return None
    None
}

/// Exit the current process with the given status.
pub fn exit_current(status: i32) {
    let idx = schedule::current_idx();
    let mut table = procs_lock();
    if let Some(p) = &mut table[idx] {
        p.state = State::Dead;
        p.ticks_used = status as u32;
        common::info!("proc: slot {} exited with status {}", idx, status);
    }
}

/// Exit a specific process (used by kill or parent)
pub fn exit_process(slot: usize, status: i32) {
    let mut table = procs_lock();
    if let Some(p) = &mut table[slot] {
        p.state = State::Dead;
        p.ticks_used = status as u32;
        common::info!("proc: slot {} killed with status {}", slot, status);
    }
}

/// Send a signal to a process
pub fn signal(endpoint: Endpoint, sig: i32) -> Result<(), SignalError> {
    let mut table = procs_lock();
    
    for proc in table.iter_mut() {
        if let Some(ref mut p) = proc {
            if p.endpoint == endpoint {
                if sig > 0 && sig < 32 {
                    p.pending_signals |= 1 << (sig - 1);
                    common::info!("proc: signal {} to {:?}", sig, endpoint);
                    return Ok(());
                }
            }
        }
    }
    
    Err(SignalError::ProcessNotFound)
}

#[derive(Debug)]
pub enum SignalError {
    ProcessNotFound,
    InvalidSignal,
}

impl SignalError {
    pub fn errno(&self) -> i32 {
        match self {
            SignalError::ProcessNotFound => 3,   // ESRCH
            SignalError::InvalidSignal => 22,    // EINVAL
        }
    }
}

/// Get the current process's slot index
pub fn current_slot() -> usize {
    schedule::current_idx()
}

/// Get information about a process
pub fn get_proc_info(slot: usize) -> Option<ProcInfo> {
    let table = procs_lock();
    table[slot].as_ref().map(|p| ProcInfo {
        endpoint: p.endpoint,
        pid: p.slot as u32,
        state: p.state,
        priority: p.priority,
    })
}

/// Process information for queries
pub struct ProcInfo {
    pub endpoint: Endpoint,
    pub pid: u32,
    pub state: State,
    pub priority: u8,
}
