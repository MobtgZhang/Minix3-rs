//! IPC protocol implementation for PM server.
//!
//! This module implements the communication protocol between PM and other
//! servers (VFS, VM, SCHED) in the Minix3 architecture.

use crate::proc::{MProc, get_mprocs_mut, find_by_endpoint_mut, ProcFlags};
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::error::Error;

/// VFS endpoint
const VFS_ENDPOINT: Endpoint = Endpoint::new(0x14);
/// VM endpoint
const VM_ENDPOINT: Endpoint = Endpoint::new(0x13);
/// SCHED endpoint
const SCHED_ENDPOINT: Endpoint = Endpoint::new(0x15);
/// RS endpoint
const RS_ENDPOINT: Endpoint = Endpoint::new(0x1A);

/// VFS Reply types (matching C implementation)
mod vfs_reply {
    /// VFS Reply codes
    pub const VFS_REPLY: u32 = 0xFFFF_FF20;

    /// Successful reply
    pub const OK: i32 = 0;
}

/// VM Reply types
mod vm_reply {
    /// VM Reply codes
    pub const VM_REPLY: u32 = 0xFFFF_FF25;

    /// Successful reply
    pub const OK: i32 = 0;
}

/// SCHED Reply types
mod sched_reply {
    /// SCHED Reply codes
    pub const SCHED_REPLY: u32 = 0xFFFF_FF30;

    /// Successful reply
    pub const OK: i32 = 0;
}

/// VFS message types for PM-VFS protocol
mod vfs_msg {
    /// Fork notification from PM to VFS
    pub const VFS_PM_FORK: u32 = 0x1A0;
    /// Exit notification from PM to VFS
    pub const VFS_PM_EXIT: u32 = 0x1A1;
    /// Exec notification from PM to VFS
    pub const VFS_PM_EXEC: u32 = 0x1A2;
    /// Setuid notification from PM to VFS
    pub const VFS_PM_SETUID: u32 = 0x1A3;
    /// Setgid notification from PM to VFS
    pub const VFS_PM_SETGID: u32 = 0x1A4;
    /// Setsid notification from PM to VFS
    pub const VFS_PM_SETSID: u32 = 0x1A5;
    /// Core dump notification from PM to VFS
    pub const VFS_PM_COREDUMP: u32 = 0x1A6;
    /// Brk notification from PM to VFS
    pub const VFS_PM_BRK: u32 = 0x1A7;
    /// Reopen notification from PM to VFS
    pub const VFS_PM_REOPEN: u32 = 0x1A8;
    /// Unpause notification from PM to VFS
    pub const VFS_PM_UNPAUSE: u32 = 0x1A9;
    /// Exit restart notification
    pub const VFS_PM_EXIT_RESTART: u32 = 0x1AA;
}

/// Sched message types
mod sched_msg {
    /// Start scheduling a process
    pub const SCHEDULING_START: u32 = 0x500;
    /// Stop scheduling a process
    pub const SCHEDULING_STOP: u32 = 0x501;
    /// Change nice value
    pub const SCHEDULING_NICE: u32 = 0x502;
    /// Process quantum expired
    pub const SCHEDULING_NO_QUANTUM: u32 = 0x503;
}

/// Sched scheduling flags
mod sched_flags {
    /// Change priority
    pub const SCHEDULE_CHANGE_PRIO: u32 = 0x1;
    /// Change quantum (time slice)
    pub const SCHEDULE_CHANGE_QUANTUM: u32 = 0x2;
    /// Change CPU assignment
    pub const SCHEDULE_CHANGE_CPU: u32 = 0x4;
    /// Change all parameters
    pub const SCHEDULE_CHANGE_ALL: u32 = 0x7;
}

/// VM message types for PM-VM protocol
mod vm_msg {
    /// Fork memory
    pub const VM_FORK: u32 = 0x20C;
    /// Exit memory
    pub const VM_EXIT: u32 = 0x20B;
    /// Exit notification
    pub const VM_WILLEXIT: u32 = 0x20A;
    /// Memory clear
    pub const VM_CLEAR: u32 = 0x211;
    /// Get process info
    pub const VM_INFO: u32 = 0x20F;
}

/// Scheduler priorities
mod sched_priority {
    /// Minimum user priority (highest priority)
    pub const MIN_USER_Q: u8 = 0;
    /// Maximum user priority (lowest priority)
    pub const MAX_USER_Q: u8 = 15;
    /// Default user priority
    pub const USER_Q: u8 = 10;
    /// System process priority
    pub const SYS_Q: u8 = 0;
}

/// Default time slice in milliseconds
pub const DEFAULT_USER_TIME_SLICE: u32 = 200;

/// Maximum number of user processes (reserve some for root)
const LAST_FEW: usize = 2;

/// Pending reply tracking for asynchronous operations
static mut PENDING_VFS_REPLY: bool = false;
static mut PENDING_VM_REPLY: bool = false;
static mut PENDING_SCHED_REPLY: bool = false;

/// Check if tables might fill up during fork
pub fn tables_might_fill_up(proc: &MProc) -> bool {
    let procs_in_use = crate::proc::count_active() as u32;
    let max_procs = crate::proc::MAX_PROCS as u32;

    procs_in_use >= max_procs ||
    (procs_in_use >= max_procs - LAST_FEW as u32 && proc.mp_effuid != 0)
}

/// Notify VFS about fork operation
///
/// Creates a new VFS_FORK message to inform VFS about the fork.
/// VFS needs to update its file descriptor table for the child process.
///
/// # Arguments
/// * `child` - Pointer to child's mproc entry
/// * `parent` - Pointer to parent's mproc entry
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vfs_fork(child: &MProc, parent: &MProc) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_FORK);
    msg.set_u32(4, child.mp_endpoint);    // Child endpoint
    msg.set_u32(8, parent.mp_endpoint);   // Parent endpoint
    msg.set_u32(12, child.mp_pid);        // Child PID

    common::info!(
        "pm: tell_vfs_fork child_ep={} parent_ep={} child_pid={}",
        child.mp_endpoint, parent.mp_endpoint, child.mp_pid
    );

    // In a real implementation, this would use libsys::ipc::sendrec
    // For now, just log the operation
    true
}

/// Notify VFS about exit operation
///
/// Creates a VFS_EXIT message to inform VFS that a process is exiting.
/// VFS needs to close all file descriptors for this process.
///
/// # Arguments
/// * `proc` - Pointer to the exiting process's mproc entry
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vfs_exit(proc: &MProc) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_EXIT);
    msg.set_u32(4, proc.mp_endpoint);    // Process endpoint
    msg.set_u32(8, proc.mp_parent as u32); // Parent index

    common::info!(
        "pm: tell_vfs_exit ep={} pid={}",
        proc.mp_endpoint, proc.mp_pid
    );

    true
}

/// Notify VFS about exec operation
///
/// Creates a VFS_EXEC message to inform VFS about program execution.
/// VFS needs to perform permission checks and prepare for the new image.
///
/// # Arguments
/// * `proc` - Pointer to the process's mproc entry
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vfs_exec(proc: &MProc) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_EXEC);
    msg.set_u32(4, proc.mp_endpoint);    // Process endpoint

    common::info!(
        "pm: tell_vfs_exec ep={} pid={}",
        proc.mp_endpoint, proc.mp_pid
    );

    true
}

/// Notify VFS about UID change
///
/// Creates a VFS_SETUID message to inform VFS about credential changes.
/// VFS needs to update its permission checks for this process.
///
/// # Arguments
/// * `proc` - Pointer to the process's mproc entry
/// * `new_uid` - The new effective UID
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vfs_setuid(proc: &MProc, new_uid: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_SETUID);
    msg.set_u32(4, proc.mp_endpoint);    // Process endpoint
    msg.set_u32(8, new_uid);             // New UID

    common::info!(
        "pm: tell_vfs_setuid ep={} uid={}",
        proc.mp_endpoint, new_uid
    );

    true
}

/// Notify VFS about GID change
///
/// Creates a VFS_SETGID message to inform VFS about credential changes.
///
/// # Arguments
/// * `proc` - Pointer to the process's mproc entry
/// * `new_gid` - The new effective GID
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vfs_setgid(proc: &MProc, new_gid: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_SETGID);
    msg.set_u32(4, proc.mp_endpoint);    // Process endpoint
    msg.set_u32(8, new_gid);             // New GID

    common::info!(
        "pm: tell_vfs_setgid ep={} gid={}",
        proc.mp_endpoint, new_gid
    );

    true
}

/// Notify VFS about session leadership change
///
/// Creates a VFS_SETSID message to inform VFS about session changes.
///
/// # Arguments
/// * `proc` - Pointer to the process's mproc entry
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vfs_setsid(proc: &MProc) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_SETSID);
    msg.set_u32(4, proc.mp_endpoint);    // Process endpoint
    msg.set_u32(8, proc.mp_pid);         // New session ID (= PID)

    common::info!(
        "pm: tell_vfs_setsid ep={} sid={}",
        proc.mp_endpoint, proc.mp_pid
    );

    true
}

/// Notify VFS to unpause a process
///
/// Creates a VFS_UNPAUSE message to allow a blocked process to continue.
///
/// # Arguments
/// * `proc_ep` - The process endpoint to unpause
/// * `who` - The endpoint that sent the request (usually PM)
pub fn tell_vfs_unpause(proc_ep: u32, who: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vfs_msg::VFS_PM_UNPAUSE);
    msg.set_u32(4, proc_ep);    // Process to unpause
    msg.set_u32(8, who);        // Who is requesting

    common::info!(
        "pm: tell_vfs_unpause proc={} by={}",
        proc_ep, who
    );

    true
}

/// Notify VM about fork operation
///
/// Creates a VM_FORK message to inform VM about the fork.
/// VM needs to set up the child's memory map based on parent's regions.
///
/// # Arguments
/// * `parent_ep` - Parent process endpoint
/// * `child_slot` - Child's slot index in mproc table
/// * `child_ep_out` - Output buffer for child's endpoint
///
/// # Returns
/// * `Ok(())` if message was sent successfully
/// * `Err(error)` on failure
pub fn tell_vm_fork(parent_ep: u32, child_slot: usize) -> Result<u32, i32> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vm_msg::VM_FORK);
    msg.set_u32(4, 0);              // Will be filled with child endpoint
    msg.set_u32(8, parent_ep);      // Parent endpoint

    common::info!(
        "pm: tell_vm_fork parent_ep={} child_slot={}",
        parent_ep, child_slot
    );

    // In a real implementation, this would use libsys::ipc::sendrec
    // and wait for VM's reply with the child's endpoint
    Ok(0x100 + (child_slot as u32))
}

/// Notify VM about exit operation
///
/// Creates a VM_WILLEXIT message to inform VM that a process is exiting.
/// VM needs to prepare for cleanup (mark process as exiting).
///
/// # Arguments
/// * `proc_ep` - Process endpoint
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vm_willexit(proc_ep: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vm_msg::VM_WILLEXIT);
    msg.set_u32(4, proc_ep);    // Process endpoint

    common::info!(
        "pm: tell_vm_willexit ep={}",
        proc_ep
    );

    true
}

/// Notify VM about full exit
///
/// Creates a VM_EXIT message to inform VM that exit is complete.
/// VM can now release all resources for this process.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vm_exit(proc_ep: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vm_msg::VM_EXIT);
    msg.set_u32(4, proc_ep);    // Process endpoint

    common::info!(
        "pm: tell_vm_exit ep={}",
        proc_ep
    );

    true
}

/// Notify VM to clear process memory
///
/// Creates a VM_CLEAR message to inform VM to clear all memory mappings.
/// This is used during exec to set up a fresh address space.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
///
/// # Returns
/// * `true` if message was sent successfully
pub fn tell_vm_clear(proc_ep: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(vm_msg::VM_CLEAR);
    msg.set_u32(4, proc_ep);    // Process endpoint

    common::info!(
        "pm: tell_vm_clear ep={}",
        proc_ep
    );

    true
}

/// Request scheduler to start scheduling a process
///
/// Creates a SCHEDULING_START message to hand process scheduling control
/// to the scheduler server.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
/// * `parent_ep` - Parent process endpoint
/// * `is_user` - True if this is a user process
/// * `quantum` - Time slice in milliseconds
///
/// # Returns
/// * `true` if message was sent successfully
pub fn sched_init(proc_ep: u32, parent_ep: u32, is_user: bool, quantum: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(sched_msg::SCHEDULING_START);
    msg.set_u32(4, proc_ep);       // Process endpoint
    msg.set_u32(8, parent_ep);     // Parent endpoint
    msg.set_u32(12, if is_user { 1 } else { 0 });  // Is user process
    msg.set_u32(16, quantum);      // Time slice in ms

    common::info!(
        "pm: sched_init ep={} parent={} is_user={} quantum={}",
        proc_ep, parent_ep, is_user, quantum
    );

    true
}

/// Request scheduler to stop scheduling a process
///
/// Creates a SCHEDULING_STOP message to release process from scheduler.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
///
/// # Returns
/// * `true` if message was sent successfully
pub fn sched_stop(proc_ep: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(sched_msg::SCHEDULING_STOP);
    msg.set_u32(4, proc_ep);    // Process endpoint

    common::info!(
        "pm: sched_stop ep={}",
        proc_ep
    );

    true
}

/// Request scheduler to change process nice value
///
/// Creates a SCHEDULING_NICE message to update process priority.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
/// * `nice` - New nice value (-20 to 19)
///
/// # Returns
/// * `true` if message was sent successfully
pub fn sched_nice(proc_ep: u32, nice: i8) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(sched_msg::SCHEDULING_NICE);
    msg.set_u32(4, proc_ep);    // Process endpoint
    msg.set_u32(8, nice as u32); // Nice value

    common::info!(
        "pm: sched_nice ep={} nice={}",
        proc_ep, nice
    );

    true
}

/// Convert nice value to scheduler priority
///
/// Nice values range from -20 (highest priority) to 19 (lowest priority).
/// Scheduler uses priorities from 0 (highest) to MAX_USER_Q (lowest).
///
/// # Arguments
/// * `nice` - Nice value (-20 to 19)
///
/// # Returns
/// * Scheduler priority
pub fn nice_to_priority(nice: i32) -> u8 {
    use sched_priority::*;

    // Clamp nice to valid range
    let nice = nice.clamp(-20, 19);

    // Map nice to priority
    // nice = -20 -> priority = MIN_USER_Q (0)
    // nice = 0   -> priority = USER_Q (10)
    // nice = 19  -> priority = MAX_USER_Q (15)
    let base = nice + 20;        // Range: 0 to 39
    let range = MAX_USER_Q - MIN_USER_Q;  // 15
    let offset = (base as f64 * range as f64 / 39.0) as u8;

    (USER_Q + offset).min(MAX_USER_Q)
}

/// Get default time slice for a priority
///
/// Higher priority processes get shorter time slices to improve responsiveness.
///
/// # Arguments
/// * `priority` - Process priority
///
/// # Returns
/// * Time slice in milliseconds
pub fn priority_to_quantum(priority: u8) -> u32 {
    use sched_priority::*;

    // Higher priority = shorter quantum
    // Priority 0 (highest) = 100ms
    // Priority 15 (lowest) = 500ms
    let base: u32 = 100;
    let max_extra: u32 = 400;
    let range = priority as u32;
    let max_range = MAX_USER_Q as u32;

    base + (range * max_extra / max_range)
}

/// Notify parent about child exit (zombie)
///
/// Sends a SIGCHLD to the parent process to inform it about the child's exit.
///
/// # Arguments
/// * `child` - Pointer to child's mproc entry
/// * `parent` - Pointer to parent's mproc entry
///
/// # Returns
/// * `true` if signal was delivered
pub fn tell_parent(child: &MProc, parent: &mut MProc) -> bool {
    // Mark parent as waiting for this child
    parent.mp_wpid = child.mp_pid;

    common::info!(
        "pm: tell_parent child_pid={} parent_ep={}",
        child.mp_pid, parent.mp_endpoint
    );

    // In a real implementation, this would send SIGCHLD to parent
    true
}

/// Notify tracer about child exit
///
/// If the child has a tracer attached, inform the tracer about the exit.
///
/// # Arguments
/// * `child` - Pointer to child's mproc entry
///
/// # Returns
/// * `true` if tracer was notified
pub fn tell_tracer(child: &MProc) -> bool {
    if !child.has_tracer() {
        return false;
    }

    common::info!(
        "pm: tell_tracer child_pid={} tracer={}",
        child.mp_pid, child.mp_tracer
    );

    // In a real implementation, this would send a signal to the tracer
    true
}

/// Handle VFS reply
///
/// Processes the reply from VFS after a fork/exec/exit operation.
///
/// # Arguments
/// * `msg` - The reply message from VFS
///
/// # Returns
/// * `Ok(())` on success
/// * `Err(error_code)` on failure
pub fn handle_vfs_reply(msg: &RawMessage) -> Result<(), i32> {
    let result = msg.get_u32(4) as i32;

    if result < 0 {
        common::warn!("pm: VFS reply error: {}", result);
        return Err(result);
    }

    common::info!("pm: VFS reply OK");
    Ok(())
}

/// Handle VM reply
///
/// Processes the reply from VM after a fork/exit operation.
///
/// # Arguments
/// * `msg` - The reply message from VM
/// * `child_ep_out` - Output buffer for child's endpoint
///
/// # Returns
/// * `Ok(child_endpoint)` on success
/// * `Err(error_code)` on failure
pub fn handle_vm_reply(msg: &RawMessage, child_ep_out: &mut u32) -> Result<u32, i32> {
    let result = msg.get_u32(4) as i32;

    if result < 0 {
        common::warn!("pm: VM reply error: {}", result);
        return Err(result);
    }

    let child_ep = msg.get_u32(8);
    *child_ep_out = child_ep;

    common::info!("pm: VM reply OK, child_ep={}", child_ep);
    Ok(child_ep)
}

/// Handle scheduler reply
///
/// Processes the reply from SCHED after a scheduling operation.
///
/// # Arguments
/// * `msg` - The reply message from SCHED
///
/// # Returns
/// * `Ok(())` on success
/// * `Err(error_code)` on failure
pub fn handle_sched_reply(msg: &RawMessage) -> Result<(), i32> {
    let result = msg.get_u32(4) as i32;

    if result < 0 {
        common::warn!("pm: SCHED reply error: {}", result);
        return Err(result);
    }

    common::info!("pm: SCHED reply OK");
    Ok(())
}
