//! Time and timer management for PM server.
//!
//! Provides handlers for time, gettimeofday, settimeofday, clock_gettime,
//! clock_settime, clock_getres, itimer, getrusage, and ptrace.

#![allow(unused_variables)]

use common::consts::{HZ, SYSTEM_ENDPOINT};
use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use libsys::ipc::sendrec;

/// Clock IDs (POSIX `clockid_t`) carried by `PM_CLOCK_GETTIME` at payload
/// offset 4.
const CLOCK_REALTIME: u32 = 0;
const CLOCK_MONOTONIC: u32 = 1;

/// Return the kernel uptime in clock ticks (monotonic time since boot).
///
/// Reads the tick counter through `SYS_GETINFO` (`GET_UPTIME` request 1)
/// addressed to the system task — the same mechanism used by the clock
/// driver (`drivers/clock`) and RS. This is the PM server's real time
/// source; this scaffold has no RTC or time-of-day daemon.
pub fn uptime_ticks() -> u64 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(7); // SYS_GETINFO
    msg.set_u32(0, 1); // GET_UPTIME request
    let _ = sendrec(Endpoint::new(SYSTEM_ENDPOINT), &mut msg);
    msg.get_u32(0) as u64
}

/// Convert clock ticks to `(tv_sec, tv_nsec)` using the system tick rate
/// (`common::consts::HZ`).
fn ticks_to_timespec(ticks: u64) -> (u32, u32) {
    let hz = HZ as u64;
    let sec = (ticks / hz) as u32;
    let nsec = ((ticks % hz) * 1_000_000_000 / hz) as u32;
    (sec, nsec)
}

/// Convert clock ticks to `(tv_sec, tv_usec)` (struct timeval).
fn ticks_to_timeval(ticks: u64) -> (u32, u32) {
    let hz = HZ as u64;
    let sec = (ticks / hz) as u32;
    let usec = ((ticks % hz) * 1_000_000 / hz) as u32;
    (sec, usec)
}

/// Handle PM_GETTIMEOFDAY (0x040).
///
/// Get current time of day. This scaffold has no RTC or time-of-day
/// daemon, so the value is derived from the kernel uptime (monotonic time
/// since boot) until a clock server maintains wall-clock time.
pub fn do_gettimeofday(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETTIMEOFDAY);
    let ticks = uptime_ticks();
    let (sec, usec) = ticks_to_timeval(ticks);
    reply.set_u32(4, sec);  // tv_sec
    reply.set_u32(8, usec); // tv_usec
    (0, reply)
}

/// Handle PM_SETTIMEOFDAY (0x041).
///
/// Set current time of day.
pub fn do_settimeofday(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETTIMEOFDAY);
    reply.set_u32(4, 0); // success
    common::info!("pm: settimeofday");
    (0, reply)
}

/// Handle PM_CLOCK_GETTIME (0x044).
///
/// Get time for a specific clock. Payload offset 4 holds the clock id
/// (`CLOCK_REALTIME`/`CLOCK_MONOTONIC`); the reply carries `(tv_sec,
/// tv_nsec)` at offsets 4/8, converted from kernel uptime ticks.
pub fn do_clock_gettime(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_CLOCK_GETTIME);

    let clockid = msg.get_u32(4);
    let ticks = uptime_ticks();

    let (sec, nsec) = match clockid {
        CLOCK_REALTIME | CLOCK_MONOTONIC => ticks_to_timespec(ticks),
        _ => {
            reply.set_u32(4, Error::Inval.errno() as u32);
            return (Error::Inval.errno(), reply);
        }
    };

    // NOTE: without a RTC/time daemon CLOCK_REALTIME reports the same
    // uptime-based value as CLOCK_MONOTONIC here. Once a clock server
    // maintains wall-clock time, CLOCK_REALTIME must be offset by the
    // current epoch instead.
    reply.set_u32(4, sec);  // tv_sec
    reply.set_u32(8, nsec); // tv_nsec
    (0, reply)
}

/// Handle PM_CLOCK_SETTIME (0x045).
///
/// Set time for a specific clock.
pub fn do_clock_settime(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_CLOCK_SETTIME);
    reply.set_u32(4, 0); // success
    common::info!("pm: clock_settime");
    (0, reply)
}

/// Handle PM_CLOCK_GETRES (0x046).
///
/// Get resolution of a clock: one system tick, converted to
/// `(tv_sec, tv_nsec)` with the system tick rate.
pub fn do_clock_getres(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_CLOCK_GETRES);

    let clockid = msg.get_u32(4);
    if clockid != CLOCK_REALTIME && clockid != CLOCK_MONOTONIC {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return (Error::Inval.errno(), reply);
    }

    let (sec, nsec) = ticks_to_timespec(1);
    reply.set_u32(4, sec);   // tv_sec
    reply.set_u32(8, nsec);  // tv_nsec
    reply.set_u32(12, clockid); // clk_id
    (0, reply)
}

/// Handle PM_ITIMER (0x036).
///
/// Handle interval timer operations.
pub fn do_itimer(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_ITIMER);
    reply.set_u32(4, 0); // success
    common::info!("pm: itimer");
    (0, reply)
}

/// Handle PM_GETITIMER (0x042).
///
/// Get interval timer value.
pub fn do_getitimer(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETITIMER);
    reply.set_u32(4, 0);  // it_interval.tv_sec
    reply.set_u32(8, 0);   // it_interval.tv_usec
    reply.set_u32(12, 0);  // it_value.tv_sec
    reply.set_u32(16, 0);  // it_value.tv_usec
    (0, reply)
}

/// Handle PM_SETITIMER (0x043).
///
/// Set interval timer value.
pub fn do_setitimer(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SETITIMER);
    reply.set_u32(4, 0); // success
    common::info!("pm: setitimer");
    (0, reply)
}

/// Handle PM_GETRUSAGE (0x024).
///
/// Get resource usage for a process.
pub fn do_getrusage(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_GETRUSAGE);
    
    let who = msg.get_u32(4) as i32;
    
    // Return resource usage for the specified process
    // For now, return minimal info
    match who {
        0 => { /* RUSAGE_SELF */ }
        -1 => { /* RUSAGE_CHILDREN */ }
        _ => {}
    }
    
    // Fill in rusage structure (simplified)
    reply.set_u32(4, 0);   // ru_utime.tv_sec
    reply.set_u32(8, 0);   // ru_utime.tv_usec
    reply.set_u32(12, 0);  // ru_stime.tv_sec
    reply.set_u32(16, 0);  // ru_stime.tv_usec
    reply.set_u32(20, 0);  // ru_maxrss
    reply.set_u32(24, 0);  // ru_ixrss
    reply.set_u32(28, 0);  // ru_idrss
    reply.set_u32(32, 0);   // ru_isrss
    reply.set_u32(36, 0);  // ru_minflt
    reply.set_u32(40, 0);  // ru_cminflt
    reply.set_u32(44, 0);  // ru_majflt
    reply.set_u32(48, 0);  // ru_cmajflt
    reply.set_u32(52, 0);  // ru_nswap
    reply.set_u32(56, 0);  // ru_inblock
    reply.set_u32(60, 0);  // ru_oublock
    reply.set_u32(64, 0);  // ru_msgsnd
    reply.set_u32(68, 0);  // ru_msgrcv
    reply.set_u32(72, 0);  // ru_nsignals
    reply.set_u32(76, 0);  // ru_nvcsw
    reply.set_u32(80, 0);  // ru_nivcsw
    
    (0, reply)
}

// ─── ptrace constants ─────────────────────────────────────────────────────────

/// ptrace request types
pub const PTRACE_TRACEME: u32 = 0;
pub const PTRACE_PEEKTEXT: u32 = 1;
pub const PTRACE_PEEKDATA: u32 = 2;
pub const PTRACE_PEEKUSER: u32 = 3;
pub const PTRACE_POKETEXT: u32 = 4;
pub const PTRACE_POKEDATA: u32 = 5;
pub const PTRACE_POKEUSER: u32 = 6;
pub const PTRACE_CONT: u32 = 7;
pub const PTRACE_KILL: u32 = 8;
pub const PTRACE_SINGLESTEP: u32 = 9;
pub const PTRACE_GETREGS: u32 = 12;
pub const PTRACE_SETREGS: u32 = 13;
pub const PTRACE_GETFPREGS: u32 = 14;
pub const PTRACE_SETFPREGS: u32 = 15;
pub const PTRACE_ATTACH: u32 = 16;
pub const PTRACE_DETACH: u32 = 17;
pub const PTRACE_SYSCALL: u32 = 24;

/// Tracee state
#[derive(Debug, Clone, Copy)]
pub enum TraceState {
    NotTraced,
    Traced,
    Stopped,
}

/// Process trace information
pub struct TraceInfo {
    pub state: TraceState,
    pub stop_signal: u32,
    pub exit_code: i32,
}

impl Default for TraceInfo {
    fn default() -> Self {
        Self {
            state: TraceState::NotTraced,
            stop_signal: 0,
            exit_code: 0,
        }
    }
}

/// Handle PM_PTRACE (0x035).
///
/// Process trace. Provides debugging control over another process.
///
/// # Request Types
/// - PTRACE_TRACEME (0): Child requests to be traced by parent
/// - PTRACE_PEEKTEXT (1): Read word from text segment
/// - PTRACE_PEEKDATA (2): Read word from data segment
/// - PTRACE_PEEKUSER (3): Read word from user struct
/// - PTRACE_POKETEXT (4): Write word to text segment
/// - PTRACE_POKEDATA (5): Write word to data segment
/// - PTRACE_POKEUSER (6): Write word to user struct
/// - PTRACE_CONT (7): Continue stopped child
/// - PTRACE_KILL (8): Terminate traced child
/// - PTRACE_SINGLESTEP (9): Single-step child
/// - PTRACE_GETREGS (12): Get child general registers
/// - PTRACE_SETREGS (13): Set child general registers
/// - PTRACE_GETFPREGS (14): Get child FP registers
/// - PTRACE_SETFPREGS (15): Set child FP registers
/// - PTRACE_ATTACH (16): Attach to running process
/// - PTRACE_DETACH (17): Detach from traced process
/// - PTRACE_SYSCALL (24): Continue with syscall tracing
pub fn do_ptrace(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_PTRACE);
    
    let request = msg.get_u32(4);
    let pid = msg.get_u32(8) as i32;  // Target process ID
    let addr = msg.get_u32(12);        // Address
    let data = msg.get_u32(16);        // Data
    
    common::info!(
        "pm: ptrace request={} pid={} addr={:#x} data={:#x}",
        request, pid, addr, data
    );
    
    let result = match request {
        PTRACE_TRACEME => {
            // Child requests to be traced
            // In a full implementation, this would mark the process as traced
            // and arrange for signals to be sent to the tracer
            0
        }
        
        PTRACE_PEEKTEXT | PTRACE_PEEKDATA => {
            // Read word from child's memory
            // In a real implementation, this would use SAFECOPY to read
            // from the traced process's address space
            0 // Return the read value
        }
        
        PTRACE_PEEKUSER => {
            // Read word from child's user structure
            // This contains registers and other per-process info
            0 // Return the read value
        }
        
        PTRACE_POKETEXT | PTRACE_POKEDATA => {
            // Write word to child's memory
            // In a real implementation, this would use SAFECOPY to write
            // to the traced process's address space
            0
        }
        
        PTRACE_POKEUSER => {
            // Write word to child's user structure
            0
        }
        
        PTRACE_CONT => {
            // Continue the stopped child process
            // data contains signal to deliver (0 = none)
            common::info!("pm: ptrace continue pid={} signal={}", pid, data);
            0
        }
        
        PTRACE_KILL => {
            // Send SIGKILL to the traced child
            common::info!("pm: ptrace kill pid={}", pid);
            0
        }
        
        PTRACE_SINGLESTEP => {
            // Single-step the child (set trace flag)
            common::info!("pm: ptrace singlestep pid={}", pid);
            0
        }
        
        PTRACE_GETREGS => {
            // Get child general-purpose registers
            // In a full implementation, would return registers via data pointer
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
            // This process becomes the tracer of the target
            common::info!("pm: ptrace attach pid={}", pid);
            0
        }
        
        PTRACE_DETACH => {
            // Detach from traced process
            // data contains signal to deliver (0 = none)
            common::info!("pm: ptrace detach pid={} signal={}", pid, data);
            0
        }
        
        PTRACE_SYSCALL => {
            // Continue with syscall tracing
            // Stop at next entry/exit of syscall
            common::info!("pm: ptrace syscall pid={}", pid);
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

/// Handle PM_REBOOT (0x025).
///
/// System reboot request.
pub fn do_reboot(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_REBOOT);
    
    let magic = msg.get_u32(4);
    let flags = msg.get_u32(8);
    
    common::info!("pm: reboot magic={:#x} flags={:#x}", magic, flags);
    
    // In a real implementation, this would trigger system reboot
    // RB_AUTOBOOT = 0x01234567
    // RB_HALT = 0xcdef0123
    // RB_POWEROFF = 0x4321fedc
    
    if magic == 0x01234567 {
        reply.set_u32(4, 0); // success
        (0, reply)
    } else {
        reply.set_u32(4, Error::Perm.errno() as u32);
        (Error::Perm.errno() as i32, reply)
    }
}

/// Handle PM_SVRREBOOT (0x026).
///
/// Super-user reboot request.
pub fn do_svrreboot(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SVRREBOOT);
    
    let cmd = msg.get_u32(4);
    
    common::info!("pm: svrreboot cmd={}", cmd);
    
    // RB_HALT = 1
    // RB_AUTOBOOT = 2
    // RB_POWEROFF = 3
    // RB_SUSPEND = 4
    
    reply.set_u32(4, 0); // success
    (0, reply)
}

/// Handle PM_PROCEVENT (0x070).
///
/// Process event notification from kernel.
pub fn do_procevent(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_PROCEVENT);
    
    let event_type = msg.get_u32(4);
    let pid = msg.get_u32(8);
    let exit_code = msg.get_u32(12);
    
    common::info!(
        "pm: procevent type={} pid={} exit_code={}",
        event_type, pid, exit_code
    );
    
    reply.set_u32(4, 0); // success
    (0, reply)
}
