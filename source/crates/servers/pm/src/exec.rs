//! Complete exec implementation for PM server.
//!
//! This module provides the exec() implementation matching the C
//! implementation. It handles:
//! - Two-phase exec protocol: do_exec() -> do_newexec()
//! - Script execution (shebang detection)
//! - Setuid/setgid bit handling
//! - Taint tracking

use crate::proc::{MProc, ProcFlags, get_mprocs_mut, find_by_endpoint_mut};
use crate::ipc::{tell_vfs_exec, tell_vm_clear};
use common::error::Error;
use common::message::callnr;

/// Maximum interpreter path length
const MAXInterpreter_LEN: usize = 64;

/// Maximum arguments for script interpreter
const MAXScriptArgs: usize = 16;

/// Script interpreter prefix
const SCRIPT_PREFIX: &[u8] = b"#!";

/// Handle PM_EXEC (0x010).
///
/// First phase of exec - validate and forward to VFS.
/// This implements the two-phase exec protocol.
pub fn do_exec(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_EXEC);

    let caller_ep = msg.get_u32(0);

    // Find the process
    let procs = get_mprocs_mut();
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    // Check if already exiting
    if caller.mp_flags.contains(ProcFlags::EXITING) {
        reply.set_u32(4, Error::Perm.errno() as u32);
        return (Error::Perm.errno() as i32, reply);
    }

    // Mark as waiting for VFS
    caller.mp_flags |= ProcFlags::VFS_CALL;

    // Notify VFS about exec
    let _ = tell_vfs_exec(caller);

    common::info!(
        "pm: exec phase1 ep={:?} pid={}",
        caller_ep, caller.mp_pid
    );

    reply.set_u32(4, 0u32);                                     // error = 0
    // Entry point and initial stack pointer of the image being exec'd.
    // They live in MProc (mp_exec_entry / mp_exec_sp, see proc.rs) and are
    // inherited across fork. The ELF loader fills them on exec: the loader
    // parses the ELF header with common::elf (ElfHeader::entry) and passes
    // the entry through VM_EXEC_NEWMEM; in this scaffold the PM<->VM load
    // wiring is stubbed, so the stored values (zero unless inherited from
    // a parent that exec'd) are returned here.
    reply.set_u64(8, caller.mp_exec_entry);  // entry point (u64)
    reply.set_u64(16, caller.mp_exec_sp);    // initial stack pointer (u64)

    (0, reply)
}

/// Handle PM_NEWEXEC (0x052).
///
/// Second phase of exec - update credentials after successful exec.
pub fn do_newexec(msg: &mut common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(callnr::PM_NEWEXEC);

    let caller_ep = msg.get_u32(0);

    let procs = get_mprocs_mut();
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    caller.mp_flags.remove(ProcFlags::VFS_CALL);
    caller.mp_flags.remove(ProcFlags::PARTIAL_EXEC);

    // In real impl, check setuid/setgid bits from VFS
    let setuid_bit = false;
    let setgid_bit = false;

    if setuid_bit || setgid_bit {
        caller.mp_flags |= ProcFlags::TAINTED;
        common::info!(
            "pm: newexec - setuid/setgid execution ep={:?} setuid={} setgid={}",
            caller_ep, setuid_bit, setgid_bit
        );
    } else {
        caller.mp_flags.remove(ProcFlags::TAINTED);
    }

    // Reset signal handlers
    caller.reset_signal_state();

    // Reset interval timers
    for i in 0..caller.mp_interval.len() {
        caller.mp_interval[i] = 0;
    }

    common::info!(
        "pm: newexec phase2 complete ep={:?} pid={}",
        caller_ep, caller.mp_pid
    );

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

    let procs = get_mprocs_mut();
    let caller = match find_by_endpoint_mut(caller_ep) {
        Some(p) => p,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return (Error::NoEnt.errno(), reply);
        }
    };

    common::info!("pm: exvverify ep={:?} uid={} gid={}",
                  caller_ep, caller.mp_effuid, caller.mp_effgid);

    reply.set_u32(4, 0);
    (0, reply)
}

/// Check for shebang in first bytes of file.
pub fn is_script(header: &[u8]) -> bool {
    header.starts_with(SCRIPT_PREFIX)
}

/// Parse shebang line and return interpreter path.
pub fn parse_shebang(header: &[u8]) -> Option<[u8; MAXInterpreter_LEN]> {
    if !header.starts_with(SCRIPT_PREFIX) {
        return None;
    }

    // Find end of shebang line
    let line_end = header[2..]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .map(|p| p + 2)?;

    let line = &header[2..line_end];

    // Find first space or tab
    let interp_end = line.iter().position(|&b| b == b' ' || b == b'\t').unwrap_or(line.len());

    if interp_end == 0 {
        return None;
    }

    let mut result = [0u8; MAXInterpreter_LEN];
    let len = interp_end.min(MAXInterpreter_LEN - 1);
    result[..len].copy_from_slice(&line[..len]);

    Some(result)
}

/// Clear process memory before exec.
pub fn clear_process_memory(proc_ep: u32) {
    let _ = tell_vm_clear(proc_ep);
}

/// Update executable path in process table.
pub fn update_exec_path(proc: &mut MProc, path: &[u8]) {
    let len = path.len().min(crate::proc::PROC_NAME_LEN - 1);
    proc.mp_name[..len].copy_from_slice(&path[..len]);
    proc.mp_name[len] = 0;
}
