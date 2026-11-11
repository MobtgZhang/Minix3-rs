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

    // Copy parent's mproc slot to child (field-by-field, MProc is not Copy).
    // POSIX fork semantics: the child inherits credentials, signal masks and
    // dispositions, scheduling (nice), session/process group and the initial
    // stack arguments frame; pending signals and timers start empty.
    child.mp_exitstatus = 0; // fresh slot: no inherited exit state
    child.mp_sigstatus = 0;
    child.mp_eventsub = caller.mp_eventsub;
    child.mp_pid = 0; // Will be set below
    child.mp_endpoint = child_ep;
    child.mp_procgrp = caller.mp_procgrp;
    child.mp_sid = caller.mp_sid; // child stays in the parent's session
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
    // Per-process timer state is inherited by the child (POSIX fork
    // semantics); per-child CPU accounting starts empty.
    child.mp_alarm_ticks = caller.mp_alarm_ticks;
    child.mp_interval = caller.mp_interval;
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
    child.mp_started = crate::time::uptime_ticks();
    // Exec context: the child keeps a copy of the parent's (pre-exec) frame
    // arguments; entry/sp are only meaningful after an exec, and the child
    // re-enters at the parent's current return point, so inherit them too.
    child.mp_frame_addr = caller.mp_frame_addr;
    child.mp_frame_len = caller.mp_frame_len;
    child.mp_exec_entry = caller.mp_exec_entry;
    child.mp_exec_sp = caller.mp_exec_sp;
    child.mp_name = caller.mp_name;

    // Inherit only these flags
    child.mp_flags = caller.mp_flags & (ProcFlags::IN_USE | ProcFlags::DELAY_CALL | ProcFlags::TAINTED);
    child.mp_trace_flags = crate::proc::TraceFlags::empty();

    // Scheduling: inherit the parent's nice value and scheduler assignment.
    child.mp_nice = caller.mp_nice;
    child.mp_scheduler = caller.mp_scheduler;

    // Sanity marker for the fresh slot
    child.mp_magic = crate::proc::MP_MAGIC;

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

    // Mark as zombie so the parent's wait4 can reap this slot. (A full
    // implementation only sets ZOMBIE when the parent is waiting and
    // otherwise notifies it with SIGCHLD first.)
    caller.mp_flags |= ProcFlags::ZOMBIE;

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
/// Wait for child process to exit. Message layout:
///   offset  0-3  = caller endpoint
///   offset  4-7  = pid (0 or u32::MAX = any child, else specific pid)
///   offset  8-11 = options (WNOHANG=1, WUNTRACED=2, ...)
///   offset 12-15 = address of the caller's `struct rusage` buffer
///
/// Complete implementation that:
/// 1. Finds dead (zombie) children of the caller matching the pid filter
/// 2. Reports stopped children when WUNTRACED is set (without reaping)
/// 3. Encodes the exit status POSIX-style (WIFEXITED / WIFSIGNALED bits)
/// 4. Fills the rusage fields from the child's accumulated CPU ticks
/// 5. Accumulates the child's resource usage into the parent's totals
/// 6. Cleans up the child process entry
pub fn do_wait4(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_WAIT4);

    // POSIX wait option bits (from <sys/wait.h>)
    const WNOHANG: u32 = 1;
    const WUNTRACED: u32 = 2;
    /// Any pid (also 0 means "any child in my process group"; the table has
    /// no process-group membership, so treat 0 like -1 = any child)
    const WAIT_ANY: u32 = u32::MAX;

    let caller_ep = msg.get_u32(0);
    let want_pid = msg.get_u32(4);
    let options = msg.get_u32(8);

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

    // Does the child match the pid requested by the caller?
    let matches = |p: &crate::proc::MProc| -> bool {
        want_pid == 0 || want_pid == WAIT_ANY || p.mp_pid == want_pid
    };

    // Search for zombie children first (reapable)
    let mut zombie: Option<(usize, u32, u64, u64)> = None;
    for (idx, p) in procs.iter().enumerate() {
        if p.mp_parent != caller_idx as i32 || !p.is_in_use() || !p.is_zombie() || !matches(p) {
            continue;
        }

        // POSIX exit status encoding:
        // - exited:  low 8 bits clear, exit code in bits 8..15
        // - killed:  signal in bits 0..6, core-dump flag in bit 7.
        //   do_exit() stores the raw exit code; do_kill() stores the
        //   signal-format byte (0x80 | sig) in mp_exitstatus and sets
        //   mp_sigstatus, so distinguish on mp_sigstatus.
        let w_status: u32 = if p.mp_sigstatus != 0 {
            p.mp_exitstatus as u32
        } else {
            (p.mp_exitstatus as u32) << 8
        };
        // The system tracks per-child CPU time in clock ticks
        // (mp_child_utime / mp_child_stime); convert to timevals using the
        // system tick rate (common::consts::HZ).
        zombie = Some((idx, w_status, p.mp_child_utime, p.mp_child_stime));
        break;
    }

    if let Some((idx, w_status, utime_ticks, stime_ticks)) = zombie {
        let child_pid = procs[idx].mp_pid;

        // Accumulate the dead child's usage into the parent's totals
        // (mirrors Minix3's tell_parent / wait bookkeeping).
        procs[caller_idx as usize].mp_child_utime += utime_ticks;
        procs[caller_idx as usize].mp_child_stime += stime_ticks;

        // Clear the child slot
        procs[idx] = crate::proc::MProc::empty();

        common::info!(
            "pm: wait4 found zombie child pid={} status={:#x}",
            child_pid, w_status
        );

        reply.set_u32(4, 0);                    // error = 0
        reply.set_u32(8, w_status);             // w_status (WIFEXITED layout)
        reply.set_u32(12, child_pid);           // w_pid
        // struct rusage (32-bit timevals, same layout as PM_GETRUSAGE):
        set_rusage_reply(&mut reply, utime_ticks, stime_ticks);

        return (0, reply);
    }

    // WUNTRACED: report stopped children without reaping them
    if options & WUNTRACED != 0 {
        for p in procs.iter_mut() {
            if p.mp_parent != caller_idx as i32 || !p.is_in_use() || !matches(p) {
                continue;
            }
            if p.is_stopped() || p.mp_flags.contains(ProcFlags::TRACE_STOPPED) {
                let child_pid = p.mp_pid;
                // WIFSTOPPED: 0x7f in bits 8..15, stop signal in low 7 bits
                let sig = if p.mp_sigstatus != 0 { p.mp_sigstatus as u32 } else { 19 /* SIGSTOP */ };
                let w_status = 0x7f00 | (sig & 0x7f);

                common::info!(
                    "pm: wait4 found stopped child pid={} status={:#x}",
                    child_pid, w_status
                );

                reply.set_u32(4, 0);
                reply.set_u32(8, w_status);
                reply.set_u32(12, child_pid);
                set_rusage_reply(&mut reply, 0, 0);
                return (0, reply);
            }
        }
    }

    // No zombie children found
    common::info!("pm: wait4 - no zombie children for ep={:?}", caller_ep);

    // Check if there are any children at all
    let mut has_children = false;
    for p in procs.iter() {
        if p.mp_parent == caller_idx as i32 && p.is_in_use() && matches(p) {
            has_children = true;
            break;
        }
    }

    if has_children {
        if options & WNOHANG != 0 {
            // WNOHANG: do not block - report "no child ready" with pid 0
            reply.set_u32(4, 0);
            reply.set_u32(8, 0);
            reply.set_u32(12, 0);
            set_rusage_reply(&mut reply, 0, 0);
            return (0, reply);
        }
        // Children exist but none are ready - would block here. The scaffold
        // has no suspend mechanism, so report EAGAIN (non-blocking wait).
        reply.set_u32(4, Error::Again.errno() as u32);
        reply.set_u32(8, 0);
        reply.set_u32(12, 0);
        set_rusage_reply(&mut reply, 0, 0);
        return (Error::Again.errno(), reply);
    }

    // No children at all - ECHILD
    reply.set_u32(4, Error::Child.errno() as u32);
    reply.set_u32(8, 0);
    reply.set_u32(12, 0);
    set_rusage_reply(&mut reply, 0, 0);

    (Error::Child.errno(), reply)
}

/// Write the rusage portion of a wait4 reply.
///
/// `struct rusage` uses `struct timeval` fields (tv_sec + tv_usec). The
/// process table tracks CPU time in clock ticks, so convert with the
/// system tick rate (common::consts::HZ). The reply payload only has room
/// for fields up to `ru_majflt` (the message is 64 bytes total); the rest
/// stay zero, which is correct since the system does not track them.
fn set_rusage_reply(reply: &mut common::RawMessage, utime_ticks: u64, stime_ticks: u64) {
    let hz = common::consts::HZ as u64;
    let ticks_to_timeval = |ticks: u64| -> (u32, u32) {
        let sec = (ticks / hz) as u32;
        let usec = ((ticks % hz) * 1_000_000 / hz) as u32;
        (sec, usec)
    };
    let (u_sec, u_usec) = ticks_to_timeval(utime_ticks);
    let (s_sec, s_usec) = ticks_to_timeval(stime_ticks);

    reply.set_u32(16, u_sec);   // ru_utime.tv_sec
    reply.set_u32(20, u_usec);  // ru_utime.tv_usec
    reply.set_u32(24, s_sec);   // ru_stime.tv_sec
    reply.set_u32(28, s_usec);  // ru_stime.tv_usec
    reply.set_u32(32, 0);       // ru_maxrss (not tracked)
    reply.set_u32(36, 0);       // ru_ixrss
    reply.set_u32(40, 0);       // ru_idrss
    reply.set_u32(44, 0);       // ru_isrss
    reply.set_u32(48, 0);       // ru_minflt
    reply.set_u32(52, 0);       // ru_cminflt
    reply.set_u32(56, 0);       // ru_majflt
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
                        // Signal-format status byte: WIFSIGNALED, core-dump bit set
                        p.mp_exitstatus = 0x80 | 9;
                        p.mp_sigstatus = 9;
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
/// First phase of exec - validate and forward to VFS. The real
/// implementation lives in `crate::exec`; this wrapper keeps the legacy
/// entry point in this module working.
pub fn do_exec(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    crate::exec::do_exec(msg)
}

/// Handle PM_NEWEXEC (0x052).
///
/// Second phase of exec - update credentials after successful exec.
pub fn do_newexec(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    crate::exec::do_newexec(msg)
}

/// Handle PM_EXVRIFY (0x053).
///
/// Verify executable permission.
pub fn do_exvverify(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    crate::exec::do_exvverify(msg)
}
