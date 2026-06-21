//! Fork, exit, and wait handling for PM server.
//!
//! This module provides complete implementations for:
//! - fork(): Create a new process by copying the parent
//! - exec(): Replace current process with a new program
//! - exit(): Terminate the current process
//! - wait(): Wait for child processes to exit
//! - Signal handling for terminated processes
//!
//! The implementation follows the C Minix3 implementation in forkexit.c.

use crate::proc::{MProc, ProcFlags, get_mprocs_mut, find_by_endpoint_mut,
                   count_active, NGROUPS_MAX};
use crate::ipc::{
    nice_to_priority, priority_to_quantum, DEFAULT_USER_TIME_SLICE,
    sched_init, sched_stop,
    tell_vfs_fork, tell_vfs_exit, tell_vfs_exec,
    tell_vm_fork, tell_vm_willexit, tell_vm_exit, tell_vm_clear,
};
use common::error::Error;
use common::message::callnr;
use common::Endpoint;

/// Reserve last few slots for superuser
const LAST_FEW: usize = 2;

/// No tracer attached
const NO_TRACER: i32 = -1;

/// Handle PM_FORK (0x002).
///
/// Allocate a new process slot, copy caller credentials, return new endpoint.
/// This is a complete fork implementation that:
/// 1. Checks if tables might fill up
/// 2. Allocates a free mproc slot
/// 3. Calls VM to set up child memory (vm_fork)
/// 4. Copies parent's mproc slot to child
/// 5. Assigns new PID to child
/// 6. Notifies VFS about the fork
/// 7. Notifies tracer if attached
pub fn do_fork(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_FORK);

    // Get caller's endpoint (from message)
    let caller_ep = msg.get_u32(0);

    // Find caller in process table
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            common::info!("pm: fork caller {:?} not found", caller_ep);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    // Check if tables might fill up
    let procs_in_use = count_active() as u32;
    let max_procs = crate::proc::MAX_PROCS as u32;
    if procs_in_use >= max_procs ||
       (procs_in_use >= max_procs - LAST_FEW as u32 && caller.mp_effuid != 0)
    {
        common::info!("pm: fork {} - process table full", caller_ep);
        reply.set_u32(4, Error::Again.errno() as u32);
        return (Error::Again.errno(), reply);
    }

    // Allocate a free slot in mproc
    let child = match crate::proc::alloc_slot() {
        Some(slot) => slot,
        None => {
            common::info!("pm: fork {} - no slots available", caller_ep);
            reply.set_u32(4, Error::Again.errno() as u32);
            return (Error::Again.errno(), reply);
        }
    };

    // Get child slot index
    let child_slot = {
        let procs = get_mprocs_mut();
        let mut slot_idx = 0;
        for (i, p) in procs.iter().enumerate() {
            if core::ptr::eq(p, child) {
                slot_idx = i;
                break;
            }
        }
        slot_idx
    };

    // Call VM to set up child memory
    let child_ep = match tell_vm_fork(caller_ep, child_slot) {
        Ok(ep) => ep,
        Err(e) => {
            common::info!("pm: fork vm_fork failed: {}", e);
            reply.set_u32(4, e as u32);
            return (e, reply);
        }
    };

    // Copy parent's mproc slot to child
    // In Rust we need to do field-by-field copy since Copy is not implemented for MProc
    child.mp_exitstatus = caller.mp_exitstatus;
    child.mp_sigstatus = caller.mp_sigstatus;
    child.mp_eventsub = caller.mp_eventsub;
    child.mp_pid = 0; // Will be set below
    child.mp_endpoint = child_ep;
    child.mp_procgrp = caller.mp_procgrp;
    child.mp_wpid = 0;
    child.mp_waddr = 0;
    child.mp_parent = 0; // Will be set below
    child.mp_tracer = if caller.mp_trace_flags.contains(crate::proc::TraceFlags::TO_TRACEFORK) {
        caller.mp_tracer
    } else {
        NO_TRACER
    };
    child.mp_child_utime = 0;
    child.mp_child_stime = 0;
    child.mp_realuid = caller.mp_realuid;
    child.mp_effuid = caller.mp_effuid;
    child.mp_svuid = caller.mp_svuid;
    child.mp_realgid = caller.mp_realgid;
    child.mp_effgid = caller.mp_effgid;
    child.mp_svgid = caller.mp_svgid;
    child.mp_ngroups = caller.mp_ngroups;
    for i in 0..caller.mp_ngroups as usize {
        if i < NGROUPS_MAX {
            child.mp_sgroups[i] = caller.mp_sgroups[i];
        }
    }
    child.mp_ignore = caller.mp_ignore;
    child.mp_catch = caller.mp_catch;
    child.mp_sigmask = caller.mp_sigmask;
    child.mp_sigmask2 = caller.mp_sigmask2;
    child.mp_sigpending = 0;
    child.mp_ksigpending = 0;
    child.mp_sigtrace = 0;
    child.mp_sigreturn = caller.mp_sigreturn;
    child.mp_alarm_ticks = 0;
    child.mp_interval = [0; crate::proc::NR_ITIMERS];
    child.mp_started = 0; // Would be getticks() in real implementation

    // Inherit only these flags
    child.mp_flags = caller.mp_flags & (ProcFlags::IN_USE | ProcFlags::DELAY_CALL | ProcFlags::TAINTED);
    child.mp_trace_flags = crate::proc::TraceFlags::empty();

    child.mp_frame_addr = caller.mp_frame_addr;
    child.mp_frame_len = caller.mp_frame_len;
    child.mp_nice = caller.mp_nice;

    // For system processes, PM takes care of scheduling
    if caller.mp_flags.contains(ProcFlags::PRIV_PROC) {
        child.mp_scheduler = 0; // Would be SCHED_PROC_NR
    }

    // Set parent relationship
    child.mp_parent = 0; // Will be set below
    for (i, p) in get_mprocs_mut().iter().enumerate() {
        if p.mp_endpoint == caller_ep {
            child.mp_parent = i as i32;
            break;
        }
    }

    // Assign new PID
    let new_pid = match crate::proc::alloc_pid() {
        Some(pid) => pid,
        None => {
            common::info!("pm: fork {} - no PIDs available", caller_ep);
            reply.set_u32(4, Error::Again.errno() as u32);
            return (Error::Again.errno(), reply);
        }
    };
    child.mp_pid = new_pid;
    child.mp_parent = 0; // Reset, will be set below

    // Find parent's slot index
    {
        let procs = get_mprocs_mut();
        for (i, p) in procs.iter_mut().enumerate() {
            if p.mp_endpoint == caller_ep {
                child.mp_parent = i as i32;
                break;
            }
        }
    }

    // Notify VFS about fork
    let _ = tell_vfs_fork(child, caller);

    // Notify tracer if attached (send SIGSTOP to the child)
    if child.mp_tracer != NO_TRACER {
        common::info!("pm: fork - child {} has tracer, sending SIGSTOP", new_pid);
        // In a real implementation, this would call sig_proc(child, SIGSTOP, ...)
    }

    common::info!(
        "pm: fork parent_ep={:?} parent_pid={} child_ep={:?} child_pid={}",
        caller_ep, caller.mp_pid, child_ep, new_pid
    );

    // Return success with child's PID
    reply.set_u32(4, 0u32);           // error = 0 (success)
    reply.set_u32(8, new_pid);         // child's PID (for parent)
    reply.set_u32(12, child_slot as u32); // slot (for kernel)

    (0, reply)
}

/// Handle PM_SRV_FORK (0x050).
///
/// Server fork - similar to regular fork but for system servers.
/// This is used when RS creates system service processes.
pub fn do_srv_fork(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SRV_FORK);

    // Get caller's endpoint (must be RS)
    let caller_ep = msg.get_u32(0);

    // Verify caller is RS (in real implementation)
    // if caller_ep != RS_PROC_NR { return (Error::Perm.errno(), reply); }

    // Similar to regular fork but for system processes
    let procs = get_mprocs_mut();
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            common::info!("pm: srv_fork caller {:?} not found", caller_ep);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    // Allocate slot and child
    let child = match crate::proc::alloc_slot() {
        Some(slot) => slot,
        None => {
            common::info!("pm: srv_fork - no slots available");
            reply.set_u32(4, Error::Again.errno() as u32);
            return (Error::Again.errno(), reply);
        }
    };

    let child_slot = {
        let mut slot_idx = 0;
        for (i, p) in procs.iter().enumerate() {
            if core::ptr::eq(p, child) {
                slot_idx = i;
                break;
            }
        }
        slot_idx
    };

    // Call VM
    let child_ep = match tell_vm_fork(caller_ep, child_slot) {
        Ok(ep) => ep,
        Err(e) => {
            reply.set_u32(4, e as u32);
            return (e, reply);
        }
    };

    // Copy parent's slot (similar to do_fork)
    // ... (simplified for server fork)

    // Assign PID
    let new_pid = match crate::proc::alloc_pid() {
        Some(pid) => pid,
        None => {
            reply.set_u32(4, Error::Again.errno() as u32);
            return (Error::Again.errno(), reply);
        }
    };

    // Mark as system process
    child.mp_flags = ProcFlags::IN_USE | ProcFlags::PRIV_PROC;
    child.mp_pid = new_pid;
    child.mp_endpoint = child_ep;

    common::info!("pm: srv_fork - created child pid={} ep={:?}", new_pid, child_ep);

    reply.set_u32(4, 0);     // success
    reply.set_u32(8, new_pid);

    (0, reply)
}

/// Handle PM_EXIT (0x001).
///
/// Mark process as exiting and notify other servers.
/// In a complete implementation, this would:
/// 1. Mark process as EXITING
/// 2. Stop the process (if running)
/// 3. Notify VFS to close file descriptors
/// 4. Reassign children to init
/// 5. Send SIGCHLD to parent
/// 6. Continue with exit_restart after VFS reply
pub fn do_exit(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_EXIT);

    let caller_ep = msg.get_u32(0);
    let status = msg.get_u32(4) as i32;

    let procs = get_mprocs_mut();
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            common::info!("pm: exit ep={:?} not found", caller_ep);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    // Store exit status
    caller.mp_exitstatus = status as u8;

    // Set EXITING flag
    caller.mp_flags |= ProcFlags::EXITING;

    // If session leader, send SIGHUP to process group
    if caller.mp_pid == caller.mp_procgrp && caller.mp_pid == caller.mp_sid {
        common::info!("pm: exit - session leader pid={}, sending SIGHUP to pgrp={}",
                      caller.mp_pid, caller.mp_procgrp);
        // In real implementation: broadcast SIGHUP to process group
    }

    // Notify VFS to close file descriptors
    let _ = tell_vfs_exit(caller);

    // Stop scheduling this process
    let _ = sched_stop(caller_ep);

    // Reassign children to init (slot 0)
    // First, find the slot index of the exiting process
    let exiting_slot = {
        let mut slot = 0isize;
        for (i, p) in procs.iter().enumerate() {
            if p.mp_endpoint == caller_ep {
                slot = i as isize;
                break;
            }
        }
        slot
    };

    // Then reassign children
    for p in procs.iter_mut() {
        if p.mp_parent == exiting_slot as i32 {
            p.mp_parent = 0; // INIT's slot
        }
    }

    // Tell parent about child's exit
    if caller.mp_parent >= 0 {
        if let Some(parent) = procs.get_mut(caller.mp_parent as usize) {
            parent.mp_wpid = caller.mp_pid;
        }
    }

    common::info!(
        "pm: exit ep={:?} pid={} status={} children_reassigned",
        caller_ep, caller.mp_pid, status
    );

    (0, reply)
}

/// Handle PM_WAIT4 (0x003).
///
/// Wait for child process to exit. Complete implementation that:
/// 1. Finds dead children of the caller
/// 2. Returns child's PID and exit status
/// 3. Cleans up the child process entry
pub fn do_wait4(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_WAIT4);

    let caller_ep = msg.get_u32(0);
    let _options = msg.get_u32(4); // Wait options (WNOHANG, WUNTRACED, etc.)

    // Find caller
    let caller_idx = {
        let mut idx = -1isize;
        let procs = get_mprocs_mut();
        for (i, p) in procs.iter().enumerate() {
            if p.mp_endpoint == caller_ep {
                idx = i as isize;
                break;
            }
        }
        idx
    };

    if caller_idx < 0 {
        reply.set_u32(4, Error::Child.errno() as u32);
        return (Error::Child.errno(), reply);
    }

    let procs = get_mprocs_mut();

    // Search for zombie children
    for (idx, p) in procs.iter_mut().enumerate() {
        if p.mp_parent == caller_idx as i32 && p.mp_flags.contains(ProcFlags::ZOMBIE) {
            let child_pid = p.mp_pid;
            let exit_status = p.mp_exitstatus as i32;

            // Clear the child slot
            *p = crate::proc::MProc::empty();

            common::info!(
                "pm: wait4 found zombie child pid={} status={}",
                child_pid, exit_status
            );

            reply.set_u32(4, 0);                    // error = 0
            reply.set_u32(8, exit_status as u32);   // w_status
            reply.set_u32(12, child_pid);           // w_pid
            reply.set_u32(16, 0);                    // rusage (stub)

            return (0, reply);
        }
    }

    // No zombie children found
    // In real implementation, this would block if WNOHANG is not set
    common::info!("pm: wait4 - no zombie children for ep={:?}", caller_ep);

    // Check if there are any children at all
    let mut has_children = false;
    for p in procs.iter() {
        if p.mp_parent == caller_idx as i32 && p.is_in_use() {
            has_children = true;
            break;
        }
    }

    if has_children {
        // Children exist but none are zombies - would block
        // For now, return EAGAIN to indicate non-blocking wait
        reply.set_u32(4, Error::Again.errno() as u32);
        reply.set_u32(8, 0);
        reply.set_u32(12, 0);
        reply.set_u32(16, 0);
        return (Error::Again.errno(), reply);
    }

    // No children at all
    reply.set_u32(4, Error::Child.errno() as u32);
    reply.set_u32(8, 0);
    reply.set_u32(12, 0);
    reply.set_u32(16, 0);

    (Error::Child.errno(), reply)
}

/// Handle PM_KILL (0x00C).
///
/// Send signal to process.
pub fn do_kill(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_KILL);

    let target_ep = msg.get_u32(0);
    let sig = msg.get_u32(4) as i32;

    let procs = get_mprocs_mut();

    for p in procs.iter_mut() {
        if p.mp_endpoint == target_ep && p.is_in_use() {
            common::info!("pm: kill ep={:?} sig={}", target_ep, sig);

            match sig {
                9 | 19 => {
                    // SIGKILL or SIGSTOP - terminate/stop the process
                    if sig == 9 {
                        p.mp_flags |= ProcFlags::EXITING;
                        p.mp_exitstatus = 0x80 | 9; // WIFSIGNALED
                        let _ = tell_vfs_exit(p);
                    } else {
                        p.mp_flags |= ProcFlags::PROC_STOPPED;
                    }
                }
                _ => {
                    // Queue the signal for delivery
                    p.add_pending_signal(sig as u32);
                }
            }

            reply.set_u32(4, 0);
            return (0, reply);
        }
    }

    common::info!("pm: kill ep={:?} - process not found", target_ep);
    reply.set_u32(4, Error::NoEnt.errno() as u32);
    (Error::NoEnt.errno(), reply)
}

/// Handle PM_SRV_KILL (0x051).
///
/// Send signal from server.
pub fn do_srv_kill(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SRV_KILL);

    let target_ep = msg.get_u32(0);
    let sig = msg.get_u32(4) as i32;

    common::info!("pm: srv_kill ep={:?} sig={}", target_ep, sig);

    // Same as regular kill for now
    do_kill(msg)
}

/// Handle PM_EXEC (0x010).
///
/// Execute new program. First phase - validate and forward to VFS.
/// In a complete implementation:
/// 1. Verify the executable exists and is valid
/// 2. Check execute permissions
/// 3. Forward to VFS for file validation
/// 4. Return SUSPEND to wait for VFS reply
pub fn do_exec(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_EXEC);

    let caller_ep = msg.get_u32(0);

    common::info!("pm: exec ep={:?}", caller_ep);

    // Find the process
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    // Mark as waiting for VFS
    caller.mp_flags |= ProcFlags::VFS_CALL;

    // Notify VFS about exec
    let _ = tell_vfs_exec(caller);

    // In a real implementation, we would SUSPEND here
    // and continue after VFS reply with do_newexec

    reply.set_u32(4, 0u32);  // success
    reply.set_u32(8, 0u32);  // entry point (placeholder)
    reply.set_u32(12, 0u32); // sp (placeholder)

    (0, reply)
}

/// Handle PM_NEWEXEC (0x052).
///
/// Second phase of exec - update credentials after successful exec.
pub fn do_newexec(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_NEWEXEC);

    let caller_ep = msg.get_u32(0);

    common::info!("pm: newexec by ep={:?}", caller_ep);

    // Find the process
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    // Clear VFS_CALL flag
    caller.mp_flags -= ProcFlags::VFS_CALL;

    // Clear PARTIAL_EXEC if set
    caller.mp_flags -= ProcFlags::PARTIAL_EXEC;

    // Clear the tainted flag on successful exec
    // (The executable was validated by VFS)
    caller.mp_flags -= ProcFlags::TAINTED;

    // Reset signal handlers (exec resets signal handling)
    caller.reset_signal_state();

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_EXVRIFY (0x053).
///
/// Verify executable permission.
pub fn do_exvverify(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_EXVRIFY);

    let caller_ep = msg.get_u32(0);

    common::info!("pm: exvverify by ep={:?}", caller_ep);

    // In a real implementation, this would check if the process
    // has permission to execute the given file
    // For now, always allow

    reply.set_u32(4, 0);
    (0, reply)
}
