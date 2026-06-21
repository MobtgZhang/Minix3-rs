//! ptrace Debug Support - Simplified Implementation for no_std
//!
//! This module provides basic ptrace debugging support.

#![allow(dead_code)]

use common::info;
use crate::time::{
    PTRACE_TRACEME, PTRACE_PEEKTEXT, PTRACE_PEEKDATA, PTRACE_PEEKUSER,
    PTRACE_POKETEXT, PTRACE_POKEDATA, PTRACE_POKEUSER,
    PTRACE_CONT, PTRACE_KILL, PTRACE_SINGLESTEP,
    PTRACE_GETREGS, PTRACE_SETREGS, PTRACE_GETFPREGS, PTRACE_SETFPREGS,
    PTRACE_ATTACH, PTRACE_DETACH, PTRACE_SYSCALL,
    TraceState, TraceInfo,
};
use crate::proc::{MProc, get_mprocs_mut};

/// Extended ptrace request types
pub const PTRACE_TRACESYSGOOD: u32 = 0x100;
pub const PTRACE_SETOPTIONS: u32 = 0x4200;
pub const PTRACE_GETEVENTMSG: u32 = 0x4201;
pub const PTRACE_GETSIGINFO: u32 = 0x4202;
pub const PTRACE_SETSIGINFO: u32 = 0x4203;

/// ptrace options
pub const PTRACE_O_TRACESYSGOOD: u32 = 0x00000001;
pub const PTRACE_O_TRACEFORK: u32 = 0x00000002;
pub const PTRACE_O_TRACEEXEC: u32 = 0x00000010;
pub const PTRACE_O_EXITKILL: u32 = 0x00100000;

/// Maximum number of traced processes
const MAX_TRACED: usize = 16;

/// Traced process info
#[derive(Debug, Clone, Copy)]
struct TracedProc {
    pid: u32,
    tracer_pid: u32,
    state: TraceState,
    options: u32,
}

impl TracedProc {
    const fn empty() -> Self {
        Self {
            pid: 0,
            tracer_pid: 0,
            state: TraceState::NotTraced,
            options: 0,
        }
    }
}

/// Traced processes table
static mut TRACED_PROCS: [TracedProc; MAX_TRACED] = [TracedProc::empty(); MAX_TRACED];

/// Find traced process by PID
fn find_traced(pid: u32) -> Option<usize> {
    unsafe {
        for (i, p) in TRACED_PROCS.iter().enumerate() {
            if p.pid == pid && matches!(p.state, TraceState::Traced | TraceState::Stopped) {
                return Some(i);
            }
        }
    }
    None
}

/// Add traced process
fn add_traced(pid: u32, tracer_pid: u32, state: TraceState) -> bool {
    unsafe {
        for p in TRACED_PROCS.iter_mut() {
            if matches!(p.state, TraceState::NotTraced) {
                p.pid = pid;
                p.tracer_pid = tracer_pid;
                p.state = state;
                return true;
            }
        }
    }
    false
}

/// Remove traced process
fn remove_traced(pid: u32) {
    if let Some(idx) = find_traced(pid) {
        unsafe {
            TRACED_PROCS[idx] = TracedProc::empty();
        }
    }
}

/// Handle PM_PTRACE (0x035).
///
/// Process trace. Provides debugging control over another process.
pub fn do_ptrace(msg: &common::RawMessage) -> (i32, common::RawMessage) {
    let mut reply = common::RawMessage::zeroed();
    reply.set_m_type(crate::time::PTRACE_TRACEME);

    let request = msg.get_u32(4);
    let pid = msg.get_u32(8) as i32;
    let addr = msg.get_u32(12);
    let data = msg.get_u32(16);

    common::info!(
        "pm: ptrace request={} pid={} addr={:#x} data={:#x}",
        request, pid, addr, data
    );

    let result = match request {
        PTRACE_TRACEME => {
            // Child requests to be traced
            common::info!("pm: ptrace traceme");
            0
        }

        PTRACE_PEEKTEXT | PTRACE_PEEKDATA => {
            // Read word from child's memory
            common::info!("pm: ptrace peek pid={} addr={:#x}", pid, addr);
            0
        }

        PTRACE_PEEKUSER => {
            // Read word from child's user structure
            common::info!("pm: ptrace peekuser pid={} addr={:#x}", pid, addr);
            0
        }

        PTRACE_POKETEXT | PTRACE_POKEDATA => {
            // Write word to child's memory
            common::info!("pm: ptrace poke pid={} addr={:#x} data={:#x}", pid, addr, data);
            0
        }

        PTRACE_POKEUSER => {
            // Write word to child's user structure
            common::info!("pm: ptrace pokeuser pid={} addr={:#x} data={:#x}", pid, addr, data);
            0
        }

        PTRACE_CONT => {
            // Continue the stopped child process
            common::info!("pm: ptrace continue pid={} signal={}", pid, data);
            if let Some(idx) = find_traced(pid as u32) {
                unsafe { TRACED_PROCS[idx].state = TraceState::Traced; }
            }
            0
        }

        PTRACE_KILL => {
            // Send SIGKILL to the traced child
            common::info!("pm: ptrace kill pid={}", pid);
            remove_traced(pid as u32);
            0
        }

        PTRACE_SINGLESTEP => {
            // Single-step the child
            common::info!("pm: ptrace singlestep pid={}", pid);
            0
        }

        PTRACE_GETREGS => {
            // Get child general-purpose registers
            common::info!("pm: ptrace getregs pid={}", pid);
            0
        }

        PTRACE_SETREGS => {
            // Set child general-purpose registers
            common::info!("pm: ptrace setregs pid={}", pid);
            0
        }

        PTRACE_GETFPREGS => {
            // Get child floating-point registers
            common::info!("pm: ptrace getfpregs pid={}", pid);
            0
        }

        PTRACE_SETFPREGS => {
            // Set child floating-point registers
            common::info!("pm: ptrace setfpregs pid={}", pid);
            0
        }

        PTRACE_ATTACH => {
            // Attach to a running process
            common::info!("pm: ptrace attach pid={}", pid);
            let caller_ep = msg.get_u32(0);
            // In a real impl, find caller's PID
            let caller_pid = 0u32;
            if add_traced(pid as u32, caller_pid, TraceState::Traced) {
                0
            } else {
                -1 // EAGAIN
            }
        }

        PTRACE_DETACH => {
            // Detach from traced process
            common::info!("pm: ptrace detach pid={} signal={}", pid, data);
            remove_traced(pid as u32);
            0
        }

        PTRACE_SYSCALL => {
            // Continue with syscall tracing
            common::info!("pm: ptrace syscall pid={}", pid);
            0
        }

        PTRACE_TRACESYSGOOD => {
            // Syscall tracing with SIGTRAP | 0x80
            common::info!("pm: ptrace tracesysgood pid={}", pid);
            0
        }

        PTRACE_SETOPTIONS => {
            // Set trace options
            common::info!("pm: ptrace setoptions pid={} options={:#x}", pid, data);
            if let Some(idx) = find_traced(pid as u32) {
                unsafe { TRACED_PROCS[idx].options = data; }
            }
            0
        }

        _ => {
            common::info!("pm: ptrace unknown request={}", request);
            -1 // EINVAL
        }
    };

    reply.set_u32(4, result as u32);
    (result, reply)
}
