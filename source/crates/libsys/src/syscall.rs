//! Low-level syscall invocations.
//!
//! The architecture-specific instruction sequence (SYSCALL on x86_64,
//! SVC on AArch64, ECALL on RISC-V, ...) is provided by the
//! `arch` crate. This file only defines the user-facing API; the
//! dispatch table lives in `arch::*::syscall`.

#![no_std]

use common::consts::MSG_SIZE;
use common::{Endpoint, RawMessage};

/// Kernel call number constants.
///
/// The numbering mirrors the kernel crate (`kernel::syscall::nr`). A
/// few entries are aliased so userland code can keep using historical
/// names such as `SYS_FORK` (= 2).
pub mod kc {
    pub const SYS_NOOP: u32 = 0;
    pub const SYS_EXIT: u32 = 1;
    pub const SYS_SEND: u32 = 2;
    pub const SYS_RECEIVE: u32 = 3;
    pub const SYS_SENDREC: u32 = 4;
    pub const SYS_NOTIFY: u32 = 5;
    pub const SYS_SENDNB: u32 = 6;
    pub const SYS_GETINFO: u32 = 7;
    pub const SYS_PRIVCTL: u32 = 8;
    pub const SYS_UMAP: u32 = 9;
    pub const SYS_VIRCOPY: u32 = 10;
    pub const SYS_SAFECOPY: u32 = 11;
    pub const SYS_VMCTL: u32 = 12;
    pub const SYS_IRQCTL: u32 = 13;
    pub const SYS_DEVIO: u32 = 14;
    pub const SYS_SDEVIO: u32 = 15;
    pub const SYS_RUNCTL: u32 = 16;
    pub const SYS_SCHEDCTL: u32 = 17;
    pub const SYS_TIMES: u32 = 18;
    pub const SYS_SETALARM: u32 = 19;
    pub const SYS_SIGSEND: u32 = 20;
    pub const SYS_SIGRETURN: u32 = 21;
    pub const SYS_TRACE: u32 = 22;
    pub const SYS_KILL: u32 = 23;
    pub const SYS_GETEPINFO: u32 = 24;
    pub const SYS_GETPROCNR: u32 = 25;
    pub const SYS_SETGRANT: u32 = 26;
    pub const SYS_MEMSET: u32 = 27;
    pub const SYS_PADCONF: u32 = 28;
    pub const SYS_DIAGCTL: u32 = 29;
    pub const SYS_STATECTL: u32 = 30;
    pub const SYS_SAFEMEMSET: u32 = 31;
    pub const SYS_UPDATE: u32 = 32;
    pub const SYS_VTIMER: u32 = 33;
    pub const SYS_GETMCONTEXT: u32 = 34;
    pub const SYS_SETMCONTEXT: u32 = 35;
    pub const SYS_PROFBUF: u32 = 37;
    pub const SYS_NICE: u32 = 38;
    pub const SYS_COPYVM: u32 = 39;
    pub const SYS_CHECKPERMS: u32 = 40;
    pub const SYS_GETSYSINFO: u32 = 41;
    pub const SYS_SETSYSINFO: u32 = 42;
    pub const SYS_CRASHSNAPSHOT: u32 = 43;
    pub const SYS_SETGROUPS: u32 = 44;
    pub const SYS_GETGROUPS: u32 = 45;
    pub const SYS_IDLE: u32 = 46;
    pub const SYS_SCHED_GET: u32 = 47;
    pub const SYS_SCHED_SET: u32 = 48;
    pub const SYS_BRK: u32 = 49;
    pub const SYS_MMAP: u32 = 50;
    pub const SYS_MUNMAP: u32 = 51;
    pub const SYS_MPROTECT: u32 = 52;
    pub const SYS_SELECT: u32 = 53;
    pub const SYS_FCNTL: u32 = 54;
    pub const SYS_PIPE: u32 = 55;
    pub const SYS_DUP2: u32 = 56;
    pub const SYS_EXECVE: u32 = 57;

    // Historical aliases kept so older userland code compiles.
    pub const SYS_FORK: u32 = SYS_SEND;
    pub const SYS_EXEC: u32 = SYS_SENDREC;
}

/// Invoke a kernel call with no arguments.
#[inline(always)]
pub fn sys_noop() -> i32 {
    #[cfg(target_os = "uefi")]
    { arch::current::userland::noop() }
    #[cfg(not(target_os = "uefi"))]
    { 0 }
}

/// Encode an IPC message into a fixed-size byte buffer.
pub fn encode_message(msg: &RawMessage, buf: &mut [u8; MSG_SIZE]) {
    buf.copy_from_slice(&msg.data);
}

/// Decode an IPC message from a byte buffer.
pub fn decode_message(buf: &[u8; MSG_SIZE]) -> RawMessage {
    let mut m = RawMessage::zeroed();
    m.data.copy_from_slice(buf);
    m
}

/// Construct a "do nothing" message for sanity checks.
pub fn null_message() -> RawMessage {
    RawMessage::zeroed()
}

/// Helper for emitting a typed message with `m_type` set.
pub fn message_with_type(m_type: u32) -> RawMessage {
    let mut m = RawMessage::zeroed();
    m.set_m_type(m_type);
    m
}

/// Process termination.
pub fn sys_exit(status: i32) -> ! {
    #[cfg(target_os = "uefi")]
    { arch::current::userland::exit(status) }
    #[cfg(not(target_os = "uefi"))]
    { let _ = status; loop {} }
}

/// Ask the kernel for the current ticks since boot.
pub fn sys_getticks() -> u64 {
    #[cfg(target_os = "uefi")]
    { arch::current::userland::getticks() }
    #[cfg(not(target_os = "uefi"))]
    { 0 }
}

/// Look up information about an endpoint (used heavily by servers).
pub fn sys_getepinfo(ep: Endpoint) -> Result<(u32, u32), i32> {
    let args = [
        ep.0 as u64,
        0,
        0,
        0,
        0,
        0,
    ];
    let r = unsafe { arch::current::userland::syscall(kc::SYS_GETEPINFO, args.as_ptr()) };
    if r < 0 {
        Err(r)
    } else {
        Ok((ep.0, 0))
    }
}

/// Return the kernel clock frequency.
pub fn sys_hz() -> usize {
    common::consts::HZ
}
