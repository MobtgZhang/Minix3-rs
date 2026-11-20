//! IPC protocol implementation for PM server.
//!
//! This module implements the communication protocol between PM and other
//! servers (VFS, VM, SCHED) in the Minix3 architecture.

use crate::proc::MProc;
use common::RawMessage;

/// VFS message types for PM-VFS protocol
mod vfs_msg {
    /// Fork notification from PM to VFS
    pub const VFS_PM_FORK: u32 = 0x1A0;
    /// Exit notification from PM to VFS
    pub const VFS_PM_EXIT: u32 = 0x1A1;
    /// Exec notification from PM to VFS
    pub const VFS_PM_EXEC: u32 = 0x1A2;
}

/// Sched message types
mod sched_msg {
    /// Stop scheduling a process
    pub const SCHEDULING_STOP: u32 = 0x501;
    /// Change nice value
    pub const SCHEDULING_NICE: u32 = 0x502;
}

/// VM message types for PM-VM protocol
mod vm_msg {
    /// Fork memory
    pub const VM_FORK: u32 = 0x20C;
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

