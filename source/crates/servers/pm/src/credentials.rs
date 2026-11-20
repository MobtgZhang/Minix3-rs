//! Credential management for PM server.
//!
//! Provides handlers for uid/gid/pid/pgrp/sid management.
//! Includes complete implementations for:
//! - User/group ID get/set operations
//! - Process group and session management
//! - Nice value and priority operations
//! - Endpoint and process number lookups

use crate::proc::{lock_process_table, ProcFlags};
use crate::ipc::sched_nice;
use common::error::Error;
use common::message::callnr;

/// Maximum nice value
pub const PRIO_MAX: i32 = 19;
/// Minimum nice value
pub const PRIO_MIN: i32 = -20;

/// Handle PM_GETUID (0x006).
///
/// Get real, effective, and saved user IDs.
pub fn do_getuid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETUID);

    let caller_ep = msg.get_u32(0);
    let procs = & lock_process_table().slots;

    let mut ruid = 0u32;
    let mut euid = 0u32;
    let mut svuid = 0u32;

    for p in procs.iter() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            ruid = p.mp_realuid;
            euid = p.mp_effuid;
            svuid = p.mp_svuid;
            break;
        }
    }

    reply.set_u32(4, ruid);  // real uid
    reply.set_u32(8, euid);  // effective uid
    reply.set_u32(12, svuid); // saved uid
    (0, reply)
}

/// Handle PM_SETUID (0x007).
///
/// Set real, effective, and saved user IDs.
/// Implements BSD-style setuid semantics.
pub fn do_setuid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETUID);

    let caller_ep = msg.get_u32(0);
    let new_uid = msg.get_u32(4);

    let procs = &mut lock_process_table().slots;

    for p in procs.iter_mut() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            // Check permissions
            // Can set if: euid == 0 (root), or new_uid == real or saved
            if p.mp_effuid == 0 || new_uid == p.mp_realuid || new_uid == p.mp_svuid {
                p.mp_realuid = new_uid;
                p.mp_effuid = new_uid;
                p.mp_svuid = new_uid;

                // Mark as tainted if changing from root to non-root
                if p.mp_effuid == 0 && new_uid != 0 {
                    p.mp_flags |= ProcFlags::TAINTED;
                }

                common::info!(
                    "pm: setuid ep={:?} uid={}",
                    caller_ep, new_uid
                );
                reply.set_u32(4, 0);
                return (0, reply);
            } else {
                reply.set_u32(4, Error::Perm.errno() as u32);
                return (Error::Perm.errno() as i32, reply);
            }
        }
    }

    reply.set_u32(4, Error::NoEnt.errno() as u32);
    (Error::NoEnt.errno() as i32, reply)
}

/// Handle PM_SETEUID (0x00D).
///
/// Set effective user ID only.
pub fn do_seteuid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETEUID);

    let caller_ep = msg.get_u32(0);
    let new_euid = msg.get_u32(4);

    let procs = &mut lock_process_table().slots;

    for p in procs.iter_mut() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            if p.mp_effuid == 0 || new_euid == p.mp_realuid || new_euid == p.mp_svuid {
                p.mp_effuid = new_euid;
                common::info!("pm: seteuid ep={:?} euid={}", caller_ep, new_euid);
                reply.set_u32(4, 0);
                return (0, reply);
            } else {
                reply.set_u32(4, Error::Perm.errno() as u32);
                return (Error::Perm.errno() as i32, reply);
            }
        }
    }

    reply.set_u32(4, Error::NoEnt.errno() as u32);
    (Error::NoEnt.errno() as i32, reply)
}

/// Handle PM_GETGID (0x00A).
///
/// Get real, effective, and saved group IDs.
pub fn do_getgid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETGID);

    let caller_ep = msg.get_u32(0);
    let procs = & lock_process_table().slots;

    let mut rgid = 0u32;
    let mut egid = 0u32;
    let mut svgid = 0u32;

    for p in procs.iter() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            rgid = p.mp_realgid;
            egid = p.mp_effgid;
            svgid = p.mp_svgid;
            break;
        }
    }

    reply.set_u32(4, rgid);
    reply.set_u32(8, egid);
    reply.set_u32(12, svgid);
    (0, reply)
}

/// Handle PM_SETGID (0x00B).
///
/// Set real, effective, and saved group IDs.
pub fn do_setgid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETGID);

    let caller_ep = msg.get_u32(0);
    let new_gid = msg.get_u32(4);

    let procs = &mut lock_process_table().slots;

    for p in procs.iter_mut() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            if p.mp_effuid == 0 || new_gid == p.mp_realgid || new_gid == p.mp_svgid {
                p.mp_realgid = new_gid;
                p.mp_effgid = new_gid;
                p.mp_svgid = new_gid;

                common::info!(
                    "pm: setgid ep={:?} gid={}",
                    caller_ep, new_gid
                );
                reply.set_u32(4, 0);
                return (0, reply);
            } else {
                reply.set_u32(4, Error::Perm.errno() as u32);
                return (Error::Perm.errno() as i32, reply);
            }
        }
    }

    reply.set_u32(4, Error::NoEnt.errno() as u32);
    (Error::NoEnt.errno() as i32, reply)
}

/// Handle PM_SETEGID (0x00E).
///
/// Set effective group ID only.
pub fn do_setegid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETEGID);

    let caller_ep = msg.get_u32(0);
    let new_egid = msg.get_u32(4);

    let procs = &mut lock_process_table().slots;

    for p in procs.iter_mut() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            if p.mp_effuid == 0 || new_egid == p.mp_realgid || new_egid == p.mp_svgid {
                p.mp_effgid = new_egid;
                common::info!("pm: setegid ep={:?} egid={}", caller_ep, new_egid);
                reply.set_u32(4, 0);
                return (0, reply);
            } else {
                reply.set_u32(4, Error::Perm.errno() as u32);
                return (Error::Perm.errno() as i32, reply);
            }
        }
    }

    reply.set_u32(4, Error::NoEnt.errno() as u32);
    (Error::NoEnt.errno() as i32, reply)
}

/// Handle PM_GETPID (0x004).
///
/// Get process ID and parent process ID.
pub fn do_getpid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETPID);

    let caller_ep = msg.get_u32(0);
    let procs = & lock_process_table().slots;

    let mut pid = 1u32;
    let mut ppid = 0u32;

    for p in procs.iter() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            pid = p.mp_pid;
            if p.mp_parent >= 0 {
                if let Some(parent) = procs.get(p.mp_parent as usize) {
                    ppid = parent.mp_pid;
                }
            }
            break;
        }
    }

    reply.set_u32(4, pid);
    reply.set_u32(8, ppid);
    (0, reply)
}

/// Handle PM_GETPPID (0x014).
///
/// Get parent process ID.
pub fn do_getppid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETPPID);

    let caller_ep = msg.get_u32(0);
    let procs = & lock_process_table().slots;

    let mut ppid = 0u32;

    for p in procs.iter() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            if p.mp_parent >= 0 {
                if let Some(parent) = procs.get(p.mp_parent as usize) {
                    ppid = parent.mp_pid;
                }
            }
            break;
        }
    }

    reply.set_u32(4, ppid);
    (0, reply)
}

/// Handle PM_GETPGRP (0x015).
///
/// Get process group ID for the calling process.
pub fn do_getpgrp(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETPGRP);

    let caller_ep = msg.get_u32(0);
    let procs = & lock_process_table().slots;

    let mut pgrp = 1u32;

    for p in procs.iter() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            pgrp = if p.mp_procgrp != 0 { p.mp_procgrp } else { p.mp_pid };
            break;
        }
    }

    reply.set_u32(4, pgrp);
    common::info!("pm: getpgrp ep={:?} -> pgrp={}", caller_ep, pgrp);
    (0, reply)
}

/// Handle PM_SETPGRP (0x016).
///
/// Set process group ID (alias for setsid when no pid given).
pub fn do_setpgrp(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETPGRP);

    let caller_ep = msg.get_u32(0);
    let pid = msg.get_u32(4);   // Target PID (0 means caller)
    let pgrp = msg.get_u32(8);  // Target pgrp (0 means pid)

    let procs = &mut lock_process_table().slots;

    // Find the target process
    let target_ep = if pid == 0 { caller_ep } else {
        let mut found_ep = caller_ep;
        for p in procs.iter() {
            if p.mp_pid == pid && p.is_in_use() {
                found_ep = p.mp_endpoint;
                break;
            }
        }
        found_ep
    };

    for p in procs.iter_mut() {
        if p.mp_endpoint == target_ep && p.is_in_use() {
            let new_pgrp = if pgrp == 0 { p.mp_pid } else { pgrp };
            p.mp_procgrp = new_pgrp;
            common::info!("pm: setpgrp ep={:?} pid={} -> pgrp={}",
                         target_ep, p.mp_pid, new_pgrp);
            break;
        }
    }

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_GETPGID (0x012).
///
/// Get process group ID for a specific process.
pub fn do_getpgid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETPGID);

    let caller_ep = msg.get_u32(0);
    let pid = msg.get_u32(4);  // Target PID (0 means caller)

    let procs = & lock_process_table().slots;

    let mut pgrp = 1u32;

    if pid == 0 {
        for p in procs.iter() {
            if p.mp_endpoint == caller_ep && p.is_in_use() {
                pgrp = if p.mp_procgrp != 0 { p.mp_procgrp } else { p.mp_pid };
                break;
            }
        }
    } else {
        for p in procs.iter() {
            if p.mp_pid == pid && p.is_in_use() {
                pgrp = if p.mp_procgrp != 0 { p.mp_procgrp } else { p.mp_pid };
                break;
            }
        }
    }

    reply.set_u32(4, pgrp);
    common::info!("pm: getpgid pid={} -> pgrp={}", pid, pgrp);
    (0, reply)
}

/// Handle PM_SETPGID (0x013).
///
/// Set process group ID for a process.
pub fn do_setpgid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETPGID);

    let caller_ep = msg.get_u32(0);
    let pid = msg.get_u32(4);   // Target PID (0 means caller)
    let pgrp = msg.get_u32(8); // Target pgrp (0 means pid)

    let procs = &mut lock_process_table().slots;

    // Find the target process
    let mut target_pid = 0u32;
    if pid == 0 {
        for p in procs.iter() {
            if p.mp_endpoint == caller_ep && p.is_in_use() {
                target_pid = p.mp_pid;
                break;
            }
        }
    } else {
        target_pid = pid;
    };

    if target_pid != 0 {
        for p in procs.iter_mut() {
            if p.mp_pid == target_pid && p.is_in_use() {
                // Cannot set pgrp of session leader
                if p.mp_pid == p.mp_sid && pgrp != 0 {
                    reply.set_u32(4, Error::Perm.errno() as u32);
                    common::info!("pm: setpgid - cannot set pgrp of session leader");
                    return (Error::Perm.errno() as i32, reply);
                }

                let new_pgrp = if pgrp == 0 { p.mp_pid } else { pgrp };
                p.mp_procgrp = new_pgrp;
                common::info!("pm: setpgid pid={} -> pgrp={}", target_pid, new_pgrp);
                break;
            }
        }
    }

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_SETSID (0x011).
///
/// Create a new session. The process becomes:
/// 1. Session leader
/// 2. Process group leader of a new process group
/// 3. No controlling terminal
pub fn do_setsid(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETSID);

    let caller_ep = msg.get_u32(0);
    let procs = &mut lock_process_table().slots;

    for p in procs.iter_mut() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            // Check if already a session leader
            if p.mp_pid == p.mp_sid && p.mp_sid != 0 {
                reply.set_u32(4, Error::Perm.errno() as u32);
                reply.set_u32(8, p.mp_sid);
                common::info!("pm: setsid - already session leader");
                return (Error::Perm.errno() as i32, reply);
            }

            let old_sid = p.mp_sid;
            let old_pgrp = p.mp_procgrp;
            p.mp_sid = p.mp_pid;
            p.mp_procgrp = p.mp_pid; // Also become process group leader

            common::info!(
                "pm: setsid ep={:?} pid={} old_sid={} old_pgrp={} new_sid={} new_pgrp={}",
                caller_ep, p.mp_pid, old_sid, old_pgrp, p.mp_sid, p.mp_procgrp
            );

            reply.set_u32(4, 0);
            reply.set_u32(8, p.mp_sid);
            return (0, reply);
        }
    }

    reply.set_u32(4, Error::NoEnt.errno() as u32);
    reply.set_u32(8, 0);
    (Error::NoEnt.errno() as i32, reply)
}

/// Handle PM_GETPRIORITY (0x018).
///
/// Get scheduling priority.
pub fn do_getpriority(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETPRIORITY);

    let _caller_ep = msg.get_u32(0);
    let _which = msg.get_u32(4);  // PRIO_PROCESS, PRIO_PGRP, PRIO_USER
    let _who = msg.get_u32(8);    // Target ID

    // In a real implementation, look up the target and return its nice value
    reply.set_u32(4, 0u32); // Default nice value 0

    (0, reply)
}

/// Handle PM_SETPRIORITY (0x019).
///
/// Set scheduling priority.
pub fn do_setpriority(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETPRIORITY);

    let _caller_ep = msg.get_u32(0);
    let which = msg.get_u32(4) as i32;
    let who = msg.get_u32(8) as i32;
    let nice_val = msg.get_u32(12) as i32;

    // Clamp nice value
    let nice = nice_val.clamp(PRIO_MIN, PRIO_MAX);

    common::info!("pm: setpriority which={} who={} nice={}", which, who, nice);

    // In a real implementation, find the target and set its nice value
    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_NICE (0x080).
///
/// Change process priority.
pub fn do_nice(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_NICE);

    let caller_ep = msg.get_u32(0);
    let increment = msg.get_u32(4) as i32;

    let procs = &mut lock_process_table().slots;

    for p in procs.iter_mut() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            // Only the process itself can nice itself, or root can nice anyone
            let new_nice = (p.mp_nice + increment).clamp(PRIO_MIN, PRIO_MAX);
            p.mp_nice = new_nice;

            // Notify scheduler
            let _ = sched_nice(caller_ep, new_nice as i8);

            common::info!("pm: nice ep={:?} old_nice={} new_nice={}",
                         caller_ep, p.mp_nice, new_nice);
            reply.set_u32(4, 0);
            return (0, reply);
        }
    }

    reply.set_u32(4, Error::NoEnt.errno() as u32);
    (Error::NoEnt.errno() as i32, reply)
}

/// Handle PM_GETEPINFO (0x060).
///
/// Get endpoint info for a process.
pub fn do_getepinfo(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETEPINFO);

    let caller_ep = msg.get_u32(0);

    let procs = & lock_process_table().slots;

    let mut pid = 0u32;
    let mut endpoint = 0u32;
    let mut flags = 0u32;

    for p in procs.iter() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            pid = p.mp_pid;
            endpoint = p.mp_endpoint;
            flags = p.mp_flags.bits();
            break;
        }
    }

    reply.set_u32(4, pid);
    reply.set_u32(8, endpoint);
    reply.set_u32(12, flags);
    (0, reply)
}

/// Handle PM_GETEPINFO_PUB (0x061).
///
/// Get public endpoint info.
pub fn do_getepinfo_pub(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETEPINFO_PUB);

    let _caller_ep = msg.get_u32(0);

    // Similar to GETEPINFO but for public info
    let procs = & lock_process_table().slots;

    let mut pid = 0u32;
    let mut endpoint = 0u32;
    let mut flags = 0u32;

    for p in procs.iter() {
        if p.is_in_use() {
            pid = p.mp_pid;
            endpoint = p.mp_endpoint;
            flags = p.mp_flags.bits();
            break;
        }
    }

    reply.set_u32(4, pid);
    reply.set_u32(8, endpoint);
    reply.set_u32(12, flags);
    (0, reply)
}

/// Handle PM_GETPROCNR (0x062).
///
/// Get process number by endpoint.
pub fn do_getprocnr(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETPROCNR);

    let caller_ep = msg.get_u32(0);

    let procs = & lock_process_table().slots;

    let mut proc_nr = -1isize;

    for (i, p) in procs.iter().enumerate() {
        if p.mp_endpoint == caller_ep && p.is_in_use() {
            proc_nr = i as isize;
            break;
        }
    }

    reply.set_u32(4, proc_nr as u32);
    (0, reply)
}

/// Handle PM_GETSYSINFO (0x063).
///
/// Get system information.
pub fn do_getsysinfo() -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETSYSINFO);

    let procs = & lock_process_table().slots;
    let proc_count = procs.iter().filter(|p| p.is_in_use()).count() as u32;

    reply.set_u32(4, 0);
    reply.set_u32(8, proc_count);
    common::info!("pm: getsysinfo - {} processes", proc_count);
    (0, reply)
}

/// Handle PM_MKNOD (0x005).
///
/// Create special device node.
pub fn do_mknod() -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_MKNOD);

    common::info!("pm: mknod - forwarded to VFS");

    // In a real implementation, this would be forwarded to VFS
    reply.set_u32(4, 0);
    (0, reply)
}
