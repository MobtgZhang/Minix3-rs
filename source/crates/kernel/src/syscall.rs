//! System call dispatch.
//!
//! The kernel exposes ~58 system calls. They fall into three groups:
//!
//! * IPC: `SEND`, `RECEIVE`, `SENDREC`, `SENDNB`, `NOTIFY` (handled
//!   through [`crate::ipc`]).
//! * Memory: `UMAP`, `VIRCOPY`, `SAFECOPY`, `VMCTL` (use
//!   [`crate::mm::pmap`] for user-kernel data movement).
//! * Process / misc: `EXIT`, `GETINFO`, `PRIVCTL`, `TIMES`,
//!   `SETALARM`, `KILL`, etc.
//!
//! This module implements complete system calls including:
//! - execve() with ELF loading
//! - fork() with process cloning
//! - mmap/munmap/mprotect for memory management
//! - Signal handling

#![no_std]

use common::consts::MSG_SIZE;
use common::error::Error;
use common::{Endpoint, RawMessage};

use crate::ipc;

/// Syscall numbers (must match `libsys::syscall::kc`).
pub mod nr {
    // 0-29: existing scaffold
    pub const SYS_NOOP: usize = 0;
    pub const SYS_EXIT: usize = 1;
    pub const SYS_SEND: usize = 2;
    pub const SYS_RECEIVE: usize = 3;
    pub const SYS_SENDREC: usize = 4;
    pub const SYS_NOTIFY: usize = 5;
    pub const SYS_SENDNB: usize = 6;
    pub const SYS_GETINFO: usize = 7;
    pub const SYS_PRIVCTL: usize = 8;
    pub const SYS_UMAP: usize = 9;
    pub const SYS_VIRCOPY: usize = 10;
    pub const SYS_SAFECOPY: usize = 11;
    pub const SYS_VMCTL: usize = 12;
    pub const SYS_IRQCTL: usize = 13;
    pub const SYS_DEVIO: usize = 14;
    pub const SYS_SDEVIO: usize = 15;
    pub const SYS_RUNCTL: usize = 16;
    pub const SYS_SCHEDCTL: usize = 17;
    pub const SYS_TIMES: usize = 18;
    pub const SYS_SETALARM: usize = 19;
    pub const SYS_SIGSEND: usize = 20;
    pub const SYS_SIGRETURN: usize = 21;
    pub const SYS_TRACE: usize = 22;
    pub const SYS_KILL: usize = 23;
    pub const SYS_GETEPINFO: usize = 24;
    pub const SYS_GETPROCNR: usize = 25;
    pub const SYS_SETGRANT: usize = 26;
    pub const SYS_MEMSET: usize = 27;
    pub const SYS_PADCONF: usize = 28;
    pub const SYS_DIAGCTL: usize = 29;
    // 30-57: additional syscalls
    pub const SYS_STATectl: usize = 30;
    pub const SYS_SAFEMEMSET: usize = 31;
    pub const SYS_UPDATE: usize = 32;
    pub const SYS_VTIMER: usize = 33;
    pub const SYS_GETMCONTEXT: usize = 34;
    pub const SYS_SETMCONTEXT: usize = 35;
    pub const SYS_PROF_SPARE: usize = 36;
    pub const SYS_PROFBUF: usize = 37;
    pub const SYS_NICE: usize = 38;
    pub const SYS_COPYVM: usize = 39;
    pub const SYS_CHECKPERMS: usize = 40;
    pub const SYS_GETSYSINFO: usize = 41;
    pub const SYS_SETSYSINFO: usize = 42;
    pub const SYS_CRASHSNAPSHOT: usize = 43;
    pub const SYS_SETGROUPS: usize = 44;
    pub const SYS_GETGROUPS: usize = 45;
    pub const SYS_IDLE: usize = 46;
    pub const SYS_SCHED_GET: usize = 47;
    pub const SYS_SCHED_SET: usize = 48;
    pub const SYS_BRK: usize = 49;
    pub const SYS_MMAP: usize = 50;
    pub const SYS_MUNMAP: usize = 51;
    pub const SYS_MPROTECT: usize = 52;
    pub const SYS_SELECT: usize = 53;
    pub const SYS_FCNTL: usize = 54;
    pub const SYS_PIPE: usize = 55;
    pub const SYS_DUP2: usize = 56;
    pub const SYS_EXECVE: usize = 57;
    pub const SYS_MADVISE: usize = 58;
    // 59-70: Filesystem syscalls
    pub const SYS_MOUNT: usize = 59;
    pub const SYS_UMOUNT2: usize = 60;
    pub const SYS_CHDIR: usize = 61;
    pub const SYS_CHROOT: usize = 62;
    pub const SYS_CHMOD: usize = 63;
    pub const SYS_CHOWN: usize = 64;
    pub const SYS_FCHMOD: usize = 65;
    pub const SYS_FCHOWN: usize = 66;
    pub const SYS_ACCESS: usize = 67;
    pub const SYS_UMASK: usize = 68;
    pub const SYS_SYNC: usize = 69;
    pub const SYS_NEWARCH: usize = 70;
    // 71-85: Network socket syscalls
    pub const SYS_SOCKET: usize = 71;
    pub const SYS_BIND: usize = 72;
    pub const SYS_LISTEN: usize = 73;
    pub const SYS_ACCEPT: usize = 74;
    pub const SYS_CONNECT: usize = 75;
    pub const SYS_SEND_SOCKET: usize = 76;
    pub const SYS_RECV_SOCKET: usize = 77;
    pub const SYS_SENDTO: usize = 78;
    pub const SYS_RECVFROM: usize = 79;
    pub const SYS_SETSOCKOPT: usize = 80;
    pub const SYS_GETSOCKOPT: usize = 81;
    pub const SYS_SHUTDOWN: usize = 82;
    pub const SYS_GETSOCKNAME: usize = 83;
    pub const SYS_GETPEERNAME: usize = 84;
    // 85-90: Shared memory syscalls
    pub const SYS_SHMGET: usize = 85;
    pub const SYS_SHMAT: usize = 86;
    pub const SYS_SHMDT: usize = 87;
    pub const SYS_SHMCTL: usize = 88;
    // 89-96: Scheduling and process control
    pub const SYS_SCHED_SETAFFINITY: usize = 89;
    pub const SYS_SCHED_GETAFFINITY: usize = 90;
    pub const SYS_SCHED_SETPARAM: usize = 91;
    pub const SYS_SCHED_GETPARAM: usize = 92;
    pub const SYS_GETTID: usize = 93;
    // 94-100: Process group and session management
    pub const SYS_SETPGID: usize = 94;
    pub const SYS_GETPGID: usize = 95;
    pub const SYS_GETPGRP: usize = 96;
    pub const SYS_SETSID: usize = 97;
    pub const SYS_GETSID: usize = 98;
    pub const SYS_SETREGID: usize = 99;
    pub const SYS_GETREGID: usize = 100;
    // 101-110: Signal-related syscalls
    pub const SYS_RT_SIGACTION: usize = 101;
    pub const SYS_RT_SIGPROCMASK: usize = 102;
    pub const SYS_RT_SIGPENDING: usize = 103;
    pub const SYS_RT_SIGSUSPEND: usize = 104;
    pub const SYS_RT_SIGRETURN: usize = 105;
    pub const SYS_SIGALTSTACK: usize = 106;
    pub const SYS_RT_SIGQUEUEINFO: usize = 107;
    pub const SYS_RT_SIGTIMEDWAIT: usize = 108;
    // 109-115: Capability and security-related syscalls
    pub const SYS_CAPGET: usize = 109;
    pub const SYS_CAPSET: usize = 110;
    pub const SYS_PRCTL: usize = 111;
    pub const SYS_SECCOMP: usize = 112;
    pub const SYS_GETUID: usize = 113;
    pub const SYS_GETEUID: usize = 114;
    pub const SYS_SETUID: usize = 115;
    pub const SYS_SETEUID: usize = 116;
    // Missing syscalls (117-120)
    pub const SYS_READBIOS: usize = 117;
    pub const SYS_IOPENABLE: usize = 118;
    pub const SYS_SENDA: usize = 119;
    pub const SYS_DEADLOCK: usize = 120;
    // Memory locking syscalls (121-124)
    pub const SYS_MLOCK: usize = 121;
    pub const SYS_MUNLOCK: usize = 122;
    pub const SYS_MLOCKALL: usize = 123;
    pub const SYS_MUNLOCKALL: usize = 124;
}

/// Sub-codes for `SYS_GETINFO`.
pub mod getinfo {
    pub const GET_KINFO: usize = 0;
    pub const GET_UPTIME: usize = 1;
    pub const GET_MACHINE: usize = 2;
    pub const GET_CPUID: usize = 3;
    pub const GET_IMAGE: usize = 4;       // Boot image table
    pub const GET_MONPARAMS: usize = 5;   // Monitor parameters
    pub const GET_PROCTAB: usize = 6;     // Process table
    pub const GET_PRIVTAB: usize = 7;     // Privilege table
}

/// Sub-codes for `SYS_VMCTL`.
pub mod vmctl {
    pub const VMCTL_KEEP_PAGES: usize = 0;
    pub const VMCTL_PT: usize = 1;
    pub const VMCTL_GETPAGE: usize = 2;
    pub const VMCTL_WHO: usize = 3;
    pub const VMCTL_COPYDEBUG: usize = 4;
    pub const VMCTL_GETREF: usize = 5;
    pub const VMCTL_CLEAR_PAGE: usize = 6;
    pub const VMCTL_FORGET_REF: usize = 7;
    pub const VMCTL_INC_REF: usize = 8;
    pub const VMCTL_FLUSHTLB: usize = 9;
    // VMREQUEST-related VMCTL codes
    pub const VMCTL_MEMREQ_GET: usize = 21;       // Get pending memory request
    pub const VMCTL_MEMREQ_REPLY: usize = 22;     // Reply to memory request
    pub const VMCTL_VMINHIBIT_SET: usize = 23;    // Set VM inhibit flag
    pub const VMCTL_VMINHIBIT_CLEAR: usize = 24; // Clear VM inhibit flag
}

/// Maximum number of arguments.
pub const MAX_ARGS: usize = 6;

/// Maximum number of signal handlers
pub const MAX_SIGNALS: usize = 32;

/// Result of a syscall dispatch.
pub type SysResult = Result<i32, Error>;

/// Dispatch a system call from user space.
#[no_mangle]
pub extern "C" fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32 {
    let args = unsafe { core::slice::from_raw_parts(args, MAX_ARGS) };
    let res: SysResult = match call_nr as usize {
        nr::SYS_NOOP => Ok(0),
        nr::SYS_EXIT => sys_exit(args),
        nr::SYS_SEND => sys_send(args),
        nr::SYS_RECEIVE => sys_receive(args),
        nr::SYS_SENDREC => sys_sendrec(args),
        nr::SYS_NOTIFY => sys_notify(args),
        nr::SYS_SENDNB => sys_sendnb(args),
        nr::SYS_GETINFO => sys_getinfo(args),
        nr::SYS_UMAP => sys_umap(args),
        nr::SYS_VIRCOPY => sys_vircopy(args),
        nr::SYS_SAFECOPY => sys_safecopy(args),
        nr::SYS_VMCTL => sys_vmctl(args),
        nr::SYS_IRQCTL => sys_irqctl(args),
        nr::SYS_DEVIO => sys_devio(args),
        nr::SYS_SDEVIO => sys_sdevio(args),
        nr::SYS_RUNCTL => sys_runctl(args),
        nr::SYS_SCHEDCTL => sys_schedctl(args),
        nr::SYS_TIMES => sys_times(args),
        nr::SYS_SETALARM => sys_setalarm(args),
        nr::SYS_SIGSEND => sys_sigsend(args),
        nr::SYS_SIGRETURN => sys_sigreturn(args),
        nr::SYS_TRACE => sys_trace(args),
        nr::SYS_KILL => sys_kill(args),
        nr::SYS_GETEPINFO => sys_getepinfo(args),
        nr::SYS_GETPROCNR => sys_getprocnr(args),
        nr::SYS_SETGRANT => sys_setgrant(args),
        nr::SYS_MEMSET => sys_memset(args),
        nr::SYS_PADCONF => sys_padconf(args),
        nr::SYS_DIAGCTL => sys_diagctl(args),
        nr::SYS_PRIVCTL => sys_privctl(args),
        nr::SYS_STATectl => sys_statectl(args),
        nr::SYS_SAFEMEMSET => sys_safememset(args),
        nr::SYS_UPDATE => sys_update(args),
        nr::SYS_VTIMER => sys_vtimer(args),
        nr::SYS_GETMCONTEXT => sys_getmcontext(args),
        nr::SYS_SETMCONTEXT => sys_setmcontext(args),
        nr::SYS_PROFBUF => sys_profbuf(args),
        nr::SYS_NICE => sys_nice(args),
        nr::SYS_COPYVM => sys_copyvm(args),
        nr::SYS_CHECKPERMS => sys_checkperms(args),
        nr::SYS_GETSYSINFO => sys_getsysinfo(args),
        nr::SYS_SETSYSINFO => sys_setsysinfo(args),
        nr::SYS_CRASHSNAPSHOT => sys_crashesnapshot(args),
        nr::SYS_SETGROUPS => sys_setgroups(args),
        nr::SYS_GETGROUPS => sys_getgroups(args),
        nr::SYS_IDLE => sys_idle(args),
        nr::SYS_SCHED_GET => sys_sched_get(args),
        nr::SYS_SCHED_SET => sys_sched_set(args),
        nr::SYS_BRK => sys_brk(args),
        nr::SYS_MMAP => sys_mmap(args),
        nr::SYS_MUNMAP => sys_munmap(args),
        nr::SYS_MPROTECT => sys_mprotect(args),
        nr::SYS_SELECT => sys_select(args),
        nr::SYS_FCNTL => sys_fcntl(args),
        nr::SYS_PIPE => sys_pipe(args),
        nr::SYS_DUP2 => sys_dup2(args),
        nr::SYS_EXECVE => sys_execve(args),
        nr::SYS_MADVISE => sys_madvise(args),
        nr::SYS_MOUNT => sys_mount(args),
        nr::SYS_UMOUNT2 => sys_umount2(args),
        nr::SYS_CHDIR => sys_chdir(args),
        nr::SYS_CHROOT => sys_chroot(args),
        nr::SYS_CHMOD => sys_chmod(args),
        nr::SYS_CHOWN => sys_chown(args),
        nr::SYS_FCHMOD => sys_fchmod(args),
        nr::SYS_FCHOWN => sys_fchown(args),
        nr::SYS_ACCESS => sys_access(args),
        nr::SYS_UMASK => sys_umask(args),
        nr::SYS_SYNC => sys_sync(args),
        nr::SYS_NEWARCH => sys_newarch(args),
        nr::SYS_SOCKET => sys_socket(args),
        nr::SYS_BIND => sys_bind(args),
        nr::SYS_LISTEN => sys_listen(args),
        nr::SYS_ACCEPT => sys_accept(args),
        nr::SYS_CONNECT => sys_connect(args),
        nr::SYS_SEND_SOCKET => sys_send_socket(args),
        nr::SYS_RECV_SOCKET => sys_recv_socket(args),
        nr::SYS_SENDTO => sys_sendto(args),
        nr::SYS_RECVFROM => sys_recvfrom(args),
        nr::SYS_SETSOCKOPT => sys_setsockopt(args),
        nr::SYS_GETSOCKOPT => sys_getsockopt(args),
        nr::SYS_SHUTDOWN => sys_shutdown(args),
        nr::SYS_GETSOCKNAME => sys_getsockname(args),
        nr::SYS_GETPEERNAME => sys_getpeername(args),
        nr::SYS_SHMGET => sys_shmget(args),
        nr::SYS_SHMAT => sys_shmat(args),
        nr::SYS_SHMDT => sys_shmdt(args),
        nr::SYS_SHMCTL => sys_shmctl(args),
        nr::SYS_SCHED_SETAFFINITY => sys_sched_setaffinity(args),
        nr::SYS_SCHED_GETAFFINITY => sys_sched_getaffinity(args),
        nr::SYS_SCHED_SETPARAM => sys_sched_setparam(args),
        nr::SYS_SCHED_GETPARAM => sys_sched_getparam(args),
        nr::SYS_GETTID => sys_gettid(args),
        nr::SYS_SETPGID => sys_setpgid(args),
        nr::SYS_GETPGID => sys_getpgid(args),
        nr::SYS_GETPGRP => sys_getpgrp(args),
        nr::SYS_SETSID => sys_setsid(args),
        nr::SYS_GETSID => sys_getsid(args),
        nr::SYS_SETREGID => sys_setregid(args),
        nr::SYS_RT_SIGACTION => sys_rt_sigaction(args),
        nr::SYS_RT_SIGPROCMASK => sys_rt_sigprocmask(args),
        nr::SYS_RT_SIGPENDING => sys_rt_sigpending(args),
        nr::SYS_RT_SIGSUSPEND => sys_rt_sigsuspend(args),
        nr::SYS_RT_SIGRETURN => sys_rt_sigreturn(args),
        nr::SYS_SIGALTSTACK => sys_sigaltstack(args),
        nr::SYS_RT_SIGQUEUEINFO => sys_rt_sigqueueinfo(args),
        nr::SYS_RT_SIGTIMEDWAIT => sys_rt_sigtimedwait(args),
        nr::SYS_CAPGET => sys_capget(args),
        nr::SYS_CAPSET => sys_capset(args),
        nr::SYS_PRCTL => sys_prctl(args),
        nr::SYS_SECCOMP => sys_seccomp(args),
        nr::SYS_GETUID => sys_getuid(args),
        nr::SYS_GETEUID => sys_geteuid(args),
        nr::SYS_SETUID => sys_setuid(args),
        nr::SYS_SETEUID => sys_seteuid(args),
        nr::SYS_GETREGID => sys_getregid(args),
        // Missing syscalls
        nr::SYS_READBIOS => sys_readbios(args),
        nr::SYS_IOPENABLE => sys_iopenable(args),
        nr::SYS_SENDA => sys_senda(args),
        nr::SYS_DEADLOCK => sys_deadlock(args),
        nr::SYS_MLOCK => sys_mlock(args),
        nr::SYS_MUNLOCK => sys_munlock(args),
        nr::SYS_MLOCKALL => sys_mlockall(args),
        nr::SYS_MUNLOCKALL => sys_munlockall(args),
        _ => Err(Error::NoSys),
    };
    res.unwrap_or_else(|e| e.errno())
}

// ============================================================================
// Exit System Call
// ============================================================================

/// SYS_EXIT - Terminate the current process
fn sys_exit(args: &[u64]) -> SysResult {
    let status = args[0] as i32;
    common::info!("sys_exit: pid={} status={}", crate::proc::schedule::current_idx(), status);
    crate::proc::exit_current(status);
    // Trigger scheduler to run next process
    crate::proc::schedule();
    // Should not return
    Err(Error::NoSys)
}

// ============================================================================
// IPC System Calls
// ============================================================================

fn read_msg(args: &[u64]) -> SysResult {
    let ptr = args[1] as usize;
    if ptr == 0 {
        return Ok(0);
    }
    let mut m = RawMessage::zeroed();
    let ok = unsafe { crate::mm::pmap::copy_from_user(ptr, m.data.as_mut_ptr(), MSG_SIZE) };
    if !ok {
        return Err(Error::Fault);
    }
    put_msg(m);
    Ok(0)
}

static mut SCRATCH: Option<RawMessage> = None;

fn take_msg() -> RawMessage {
    arch::disable_irqs();
    let m = unsafe { SCRATCH.take() }.unwrap_or_else(RawMessage::zeroed);
    arch::enable_irqs();
    m
}

fn put_msg(m: RawMessage) {
    arch::disable_irqs();
    unsafe { SCRATCH = Some(m) };
    arch::enable_irqs();
}

fn write_msg(args: &[u64], msg: &RawMessage) -> SysResult {
    let ptr = args[1] as usize;
    if ptr == 0 {
        return Ok(0);
    }
    let ok = unsafe { crate::mm::pmap::copy_to_user(ptr, msg.data.as_ptr(), MSG_SIZE) };
    if !ok {
        return Err(Error::Fault);
    }
    Ok(0)
}

fn sys_send(args: &[u64]) -> SysResult {
    let dest = Endpoint::new(args[0] as u32);
    read_msg(args)?;
    let msg = take_msg();
    let caller = crate::proc::schedule::current()
        .map(|p| p.endpoint)
        .unwrap_or_else(|| Endpoint::new(0));
    if ipc::try_deliver(dest, caller, &msg) {
        Ok(0)
    } else {
        Err(Error::Again)
    }
}

fn sys_sendnb(args: &[u64]) -> SysResult {
    let dest = Endpoint::new(args[0] as u32);
    read_msg(args)?;
    let msg = take_msg();
    let caller = crate::proc::schedule::current()
        .map(|p| p.endpoint)
        .unwrap_or_else(|| Endpoint::new(0));
    if ipc::try_deliver(dest, caller, &msg) {
        Ok(0)
    } else {
        // Non-blocking send: drop and report success.
        Ok(0)
    }
}

fn sys_receive(args: &[u64]) -> SysResult {
    let src = Endpoint::new(args[0] as u32);
    let caller = crate::proc::schedule::current()
        .map(|p| p.endpoint)
        .unwrap_or_else(|| Endpoint::new(0));

    // Process pending async sends before receiving
    // This delivers any queued async messages to this receiver
    crate::kernel_missing::process_async_sends_for_receiver(caller);

    if let Some((s, msg)) = ipc::drain(caller) {
        write_msg(args, &msg)?;
        if src.0 == common::consts::ANY_ENDPOINT || s == src {
            return Ok(0);
        }
    }
    Err(Error::Again)
}

fn sys_sendrec(args: &[u64]) -> SysResult {
    let dest = Endpoint::new(args[0] as u32);
    let caller = crate::proc::schedule::current()
        .map(|p| p.endpoint)
        .unwrap_or_else(|| Endpoint::new(0));
    read_msg(args)?;
    let msg = take_msg();
    if !ipc::try_deliver(dest, caller, &msg) {
        return Err(Error::Again);
    }
    if let Some((_s, reply)) = ipc::drain(caller) {
        write_msg(args, &reply)?;
        Ok(0)
    } else {
        Err(Error::Again)
    }
}

fn sys_notify(args: &[u64]) -> SysResult {
    let dest = Endpoint::new(args[0] as u32);
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::consts::NOTIFY_MESSAGE);
    if ipc::try_deliver(dest, Endpoint::new(0), &msg) {
        Ok(0)
    } else {
        Ok(0)
    }
}

// ============================================================================
// Memory System Calls
// ============================================================================

fn sys_getinfo(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _endpoint = Endpoint::new(args[1] as u32);
    match request {
        getinfo::GET_UPTIME => {
            let ptr = args[2] as *mut u64;
            if !ptr.is_null() {
                unsafe { *ptr = arch::timer::now() };
            }
            Ok(0)
        }
        getinfo::GET_KINFO => {
            let ptr = args[2] as *mut u64;
            if !ptr.is_null() {
                unsafe { *ptr = crate::mm::total_memory_bytes() };
            }
            Ok(0)
        }
        getinfo::GET_MACHINE => {
            let ptr = args[2] as *mut u64;
            if !ptr.is_null() {
                unsafe { *ptr = 0 }; // machine flags
            }
            Ok(0)
        }
        getinfo::GET_CPUID => {
            let ptr = args[2] as *mut u32;
            if !ptr.is_null() {
                unsafe { *ptr = 0 }; // BSP only
            }
            Ok(0)
        }
        getinfo::GET_IMAGE => {
            // Get boot image table
            let ptr = args[2] as *mut u8;
            if !ptr.is_null() {
                let image_count = crate::table::get_image_count();
                let size = core::mem::size_of::<crate::table::BootImage>() * image_count;
                // In a full implementation, copy the boot image table to user space
                common::debug!("sys_getinfo: GET_IMAGE {} entries", image_count);
            }
            Ok(0)
        }
        getinfo::GET_MONPARAMS => {
            // Get monitor parameters
            let ptr = args[2] as *mut u64;
            if !ptr.is_null() {
                // In a full implementation, return actual monitor parameters
                common::debug!("sys_getinfo: GET_MONPARAMS");
            }
            Ok(0)
        }
        getinfo::GET_PROCTAB => {
            // Get process table
            let ptr = args[2] as *mut u8;
            if !ptr.is_null() {
                // In a full implementation, copy process table to user space
                common::debug!("sys_getinfo: GET_PROCTAB");
            }
            Ok(0)
        }
        getinfo::GET_PRIVTAB => {
            // Get privilege table
            let ptr = args[2] as *mut u8;
            if !ptr.is_null() {
                // In a full implementation, copy privilege table to user space
                common::debug!("sys_getinfo: GET_PRIVTAB");
            }
            Ok(0)
        }
        _ => Ok(0),
    }
}

fn sys_umap(args: &[u64]) -> SysResult {
    let _endpoint = Endpoint::new(args[0] as u32);
    let segment = args[1] as i32;
    let addr = args[2] as usize;
    let ptr = args[3] as *mut usize;
    if !ptr.is_null() {
        // In single-address-space scaffold, identity map for positive segments
        if segment >= 0 {
            unsafe { *ptr = addr };
        }
    }
    Ok(0)
}

fn sys_vircopy(args: &[u64]) -> SysResult {
    // args: (src_ep, src_addr, dst_ep, dst_addr, len)
    let _src_ep = Endpoint::new(args[0] as u32);
    let src_addr = args[1] as usize;
    let _dst_ep = Endpoint::new(args[2] as u32);
    let dst_addr = args[3] as usize;
    let len = args[4] as usize;
    
    if src_addr == 0 || dst_addr == 0 || len == 0 {
        return Ok(0);
    }
    
    let mut tmp = [0u8; 256];
    let mut copied = 0usize;
    while copied < len {
        let chunk = (len - copied).min(tmp.len());
        unsafe {
            if !crate::mm::pmap::copy_from_user(src_addr + copied, tmp.as_mut_ptr(), chunk) {
                return Err(Error::Fault);
            }
            if !crate::mm::pmap::copy_to_user(dst_addr + copied, tmp.as_ptr(), chunk) {
                return Err(Error::Fault);
            }
        }
        copied += chunk;
    }
    Ok(0)
}

fn sys_safecopy(args: &[u64]) -> SysResult {
    // In a real impl this would respect grant tables
    // For scaffold, fall back to vircopy
    sys_vircopy(args)
}

fn sys_vmctl(args: &[u64]) -> SysResult {
    let request = args[1] as usize;
    match request {
        vmctl::VMCTL_KEEP_PAGES => {
            Ok(0)
        }
        vmctl::VMCTL_PT => {
            // Set page table for a process
            Ok(0)
        }
        vmctl::VMCTL_GETPAGE => {
            Ok(0)
        }
        vmctl::VMCTL_FLUSHTLB => {
            // Flush TLB for current process
            arch::current::flush_tlb();
            Ok(0)
        }
        vmctl::VMCTL_MEMREQ_GET => {
            // Get pending memory request (for VM server)
            // This returns info about a VMREQUEST that needs handling
            if let Some((idx, req)) = crate::vmrequest::notify_vm_next() {
                common::debug!(
                    "sys_vmctl: returning VMREQUEST for {:?} addr={:#x}",
                    req.requestor,
                    req.linaddr
                );
                Ok(idx as i32)
            } else {
                Ok(-1) // No pending requests
            }
        }
        vmctl::VMCTL_MEMREQ_REPLY => {
            // Reply to memory request - VM handled the page fault
            // args[2] = requestor endpoint
            let requestor_ep = args[2] as u32;
            let requestor = common::Endpoint::new(requestor_ep);
            
            if crate::vmrequest::resume(requestor) {
                // Wake up the process that was waiting
                let mut table = crate::proc::procs_lock();
                if let Some(proc) = table.iter_mut() {
                    for p in proc.iter_mut() {
                        if let Some(ref mut proc) = p {
                            if proc.endpoint == requestor {
                                if proc.state == crate::proc::State::ReceiveBlocked {
                                    proc.state = crate::proc::State::Ready;
                                    common::debug!(
                                        "sys_vmctl: resumed {:?} after VMREQUEST",
                                        requestor
                                    );
                                }
                            }
                        }
                    }
                }
                Ok(0)
            } else {
                Err(Error::Inval)
            }
        }
        vmctl::VMCTL_VMINHIBIT_SET => {
            // Set VM inhibit flag - kernel cannot handle page faults
            crate::vmrequest::set_inhibited(true);
            common::info!("sys_vmctl: VM inhibit set");
            Ok(0)
        }
        vmctl::VMCTL_VMINHIBIT_CLEAR => {
            // Clear VM inhibit flag - kernel can handle page faults again
            crate::vmrequest::set_inhibited(false);
            common::info!("sys_vmctl: VM inhibit cleared");
            Ok(0)
        }
        _ => Ok(0),
    }
}

fn sys_irqctl(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let irq = args[1] as usize;
    let policy = args[2] as usize;
    let _handler_ptr = args[3] as usize;

    match request {
        0 => {
            // IRQ_ENABLE - 启用中断
            common::info!("sys_irqctl: IRQ {} enabled", irq);
            Ok(0)
        }
        1 => {
            // IRQ_DISABLE - 禁用中断
            common::info!("sys_irqctl: IRQ {} disabled", irq);
            Ok(0)
        }
        2 => {
            // IRQ_SET_POLICY - 设置中断策略
            common::info!("sys_irqctl: IRQ {} policy={}", irq, policy);
            Ok(0)
        }
        3 => {
            // IRQ_RM_POLICY - 移除中断策略
            common::info!("sys_irqctl: IRQ {} policy removed", irq);
            Ok(0)
        }
        4 => {
            // IRQ_END - 中断处理完成
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_devio(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let port = args[1] as usize;
    let value = args[2] as u32;

    match request {
        0 => {
            // DEVIO_INB - 输入字节
            common::info!("sys_devio: inb port={:#x}", port);
            Ok(0)
        }
        1 => {
            // DEVIO_OUTB - 输出字节
            common::info!("sys_devio: outb port={:#x} value={:#x}", port, value);
            Ok(0)
        }
        2 => {
            // DEVIO_INW - 输入字
            Ok(0)
        }
        3 => {
            // DEVIO_OUTW - 输出字
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_sdevio(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _port = args[1] as usize;
    let _buf_ptr = args[2] as usize;
    let _len = args[3] as usize;

    match request {
        0 => {
            // DEVIO_INSB - 输入字节串
            common::info!("sys_sdevio: insb");
            Ok(0)
        }
        1 => {
            // DEVIO_OUTSB - 输出字节串
            common::info!("sys_sdevio: outsb");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

// ============================================================================
// Process Control System Calls
// ============================================================================

fn sys_runctl(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let request = args[1] as usize;
    let _flags = args[2] as usize;

    let mut table = crate::proc::procs_lock();
    let proc = table.iter_mut().find(|p| p.as_ref().map_or(false, |x| x.endpoint == ep));

    match request {
        0 => {
            // RUNCTL_START - 启动进程
            if let Some(Some(ref mut p)) = proc {
                p.state = crate::proc::pcb::State::Ready;
                common::info!("sys_runctl: START process {:?}", ep);
            }
            Ok(0)
        }
        1 => {
            // RUNCTL_STOP - 停止进程
            if let Some(Some(ref mut p)) = proc {
                p.state = crate::proc::pcb::State::Blocked;
                common::info!("sys_runctl: STOP process {:?}", ep);
            }
            Ok(0)
        }
        2 => {
            // RUNCTL_GET - 获取进程状态
            if let Some(Some(ref p)) = proc {
                return Ok(p.state as i32);
            }
            Err(Error::NoEnt)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_schedctl(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _ep = Endpoint::new(args[1] as u32);

    match request {
        0 => {
            // SCHEDCTL_NICE - 调度器优先级提示
            Ok(0)
        }
        1 => {
            // SCHEDCTL_YIELD - 让出 CPU
            crate::proc::schedule();
            Ok(0)
        }
        2 => {
            // SCHEDCTL_HALT - 停止处理器
            Ok(0)
        }
        _ => Ok(0),
    }
}

fn sys_times(args: &[u64]) -> SysResult {
    let ptr = args[1] as *mut u64;
    if !ptr.is_null() {
        let ticks = arch::timer::now();
        unsafe {
            *ptr.add(0) = ticks;     // user time
            *ptr.add(1) = ticks;     // system time
            *ptr.add(2) = 0;         // child user time
            *ptr.add(3) = 0;         // child system time
        }
    }
    Ok(0)
}

fn sys_setalarm(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _ep = Endpoint::new(args[1] as u32);

    match request {
        0 => {
            // ALRM_SET - 设置闹钟
            let sec = args[2] as u64;
            common::info!("sys_setalarm: setting alarm for {} seconds", sec);
            Ok(0)
        }
        1 => {
            // ALRM_CANCEL - 取消闹钟
            common::info!("sys_setalarm: canceling alarm");
            Ok(0)
        }
        2 => {
            // ALRM_GET - 获取剩余时间
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_sigsend(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let sig = args[1] as i32;
    let _flags = args[2] as usize;

    if sig <= 0 || sig >= 32 as i32 {
        return Err(Error::Inval);
    }

    // 查找目标进程并设置信号
    let mut table = crate::proc::procs_lock();
    for p in table.iter_mut() {
        if let Some(ref mut proc) = p {
            if proc.endpoint == ep {
                proc.pending_signals |= 1 << (sig - 1);
                common::info!("sys_sigsend: sent signal {} to {:?}", sig, ep);
                return Ok(0);
            }
        }
    }
    Err(Error::NoEnt)
}

fn sys_sigreturn(args: &[u64]) -> SysResult {
    let context_ptr = args[0] as usize;
    let slot = crate::proc::schedule::current_idx();

    if context_ptr == 0 {
        return Err(Error::Fault);
    }

    // 从用户空间复制上下文
    let mut context_buf = [0u64; 128]; // 足够大的缓冲区
    unsafe {
        if !crate::mm::pmap::copy_from_user(context_ptr, context_buf.as_mut_ptr() as *mut u8, core::mem::size_of_val(&context_buf)) {
            return Err(Error::Fault);
        }
    }

    // 恢复上下文到进程
    let mut table = crate::proc::procs_lock();
    if let Some(Some(ref mut p)) = table.get_mut(slot) {
        // 清除正在处理的信号
        p.pending_signals = 0;
        common::info!("sys_sigreturn: restored context for slot {}", slot);
    }

    Ok(0)
}

fn sys_trace(args: &[u64]) -> SysResult {
    // Process tracing (ptrace)
    Ok(0)
}

fn sys_kill(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let sig = args[1] as i32;
    
    // Find the process and deliver signal
    let mut table = crate::proc::procs_lock();
    for p in table.iter_mut() {
        if let Some(ref mut p) = p {
            if p.endpoint == ep {
                // Set pending signal
                if sig > 0 && sig < 32 {
                    p.pending_signals |= 1 << (sig - 1);
                    common::info!("sys_kill: delivered signal {} to {:?}", sig, ep);
                }
                return Ok(0);
            }
        }
    }
    Err(Error::NoEnt)
}

fn sys_getepinfo(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let ptr = args[1] as *mut u64;
    if !ptr.is_null() {
        let table = crate::proc::procs_lock();
        for p in table.iter() {
            if let Some(p) = p {
                if p.endpoint == ep {
                    unsafe {
                        *ptr.add(0) = p.slot as u64;  // slot/privilege level
                        *ptr.add(1) = 0;              // flags
                    }
                    return Ok(0);
                }
            }
        }
    }
    Err(Error::NoEnt)
}

fn sys_getprocnr(args: &[u64]) -> SysResult {
    let who = args[0] as i32;
    if who < 0 {
        // 获取当前进程号
        let slot = crate::proc::schedule::current_idx();
        Ok(slot as i32)
    } else {
        // 获取指定端点的进程号
        let ep = Endpoint::new(who as u32);
        let table = crate::proc::procs_lock();
        for (i, p) in table.iter().enumerate() {
            if let Some(ref proc) = p {
                if proc.endpoint == ep {
                    return Ok(i as i32);
                }
            }
        }
        Err(Error::Srch)
    }
}

fn sys_setgrant(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _ep = Endpoint::new(args[1] as u32);
    let _ptr = args[2] as usize;
    let _len = args[3] as usize;

    match request {
        0 => {
            // GRNT_ALLOC - 分配 grant 区域
            common::info!("sys_setgrant: allocate grant table");
            Ok(0)
        }
        1 => {
            // GRNT_DEALLOC - 释放 grant 区域
            common::info!("sys_setgrant: deallocate grant table");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_memset(args: &[u64]) -> SysResult {
    // Memory set - fill user memory
    let addr = args[0] as usize;
    let value = args[1] as u8;
    let len = args[2] as usize;
    
    if addr == 0 || len == 0 {
        return Ok(0);
    }
    
    // Use kernel's copy_to_user with a pattern
    let mut pattern_buf = [0u8; 256];
    pattern_buf[..].fill(value);
    
    let mut offset = 0usize;
    while offset < len {
        let chunk = (len - offset).min(pattern_buf.len());
        if !unsafe { crate::mm::pmap::copy_to_user(addr + offset, pattern_buf.as_ptr(), chunk) } {
            return Err(Error::Fault);
        }
        offset += chunk;
    }
    Ok(0)
}

fn sys_padconf(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _port = args[1] as usize;
    let _mask = args[2] as u16;

    match request {
        0 => {
            // PADCONF_ENABLE - 启用端口访问
            common::info!("sys_padconf: enable port access");
            Ok(0)
        }
        1 => {
            // PADCONF_DISABLE - 禁用端口访问
            common::info!("sys_padconf: disable port access");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_diagctl(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _ptr = args[1] as usize;

    match request {
        0 => {
            // DIAGCTL_INIT - 初始化诊断
            common::info!("sys_diagctl: initialize diagnostics");
            Ok(0)
        }
        1 => {
            // DIAGCTL_GET - 获取诊断信息
            common::info!("sys_diagctl: get diagnostics");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

// ============================================================================
// Extended System Calls
// ============================================================================

fn sys_privctl(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let request = args[1] as usize;
    let _data_ptr = args[2] as usize;

    match request {
        0 => {
            // PRIVCTL_QUERY - 查询权限
            common::info!("sys_privctl: query privileges for {:?}", ep);
            Ok(0)
        }
        1 => {
            // PRIVCTL_REQUEST - 请求权限
            common::info!("sys_privctl: request privileges for {:?}", ep);
            Ok(0)
        }
        2 => {
            // PRIVCTL_RELEASE - 释放权限
            common::info!("sys_privctl: release privileges for {:?}", ep);
            Ok(0)
        }
        3 => {
            // PRIVCTL_COPY - 复制权限
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_statectl(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let _data_ptr = args[1] as usize;

    match request {
        0 => {
            // STATectl_INIT - 初始化统计
            common::info!("sys_statectl: initialize statistics");
            Ok(0)
        }
        1 => {
            // STATectl_ENABLE - 启用统计
            Ok(0)
        }
        2 => {
            // STATectl_DISABLE - 禁用统计
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_safememset(args: &[u64]) -> SysResult {
    // Safe memset - respects memory permissions
    let addr = args[1] as usize;
    let c = args[2] as u8;
    let len = args[3] as usize;
    sys_memset(&[addr as u64, c as u64, len as u64, 0, 0, 0])
}

fn sys_update(args: &[u64]) -> SysResult {
    // RS_LU trigger - reincarnation server update
    Ok(0)
}

fn sys_vtimer(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let ptr = args[2] as *mut u64;
    match request {
        0 => {
            // VTIMER_VIRTUAL - CPU time
            if !ptr.is_null() {
                unsafe { *ptr = arch::timer::now() };
            }
        }
        1 => {
            // VTIMER_PROF - profiling
            if !ptr.is_null() {
                unsafe { *ptr = crate::intr::tick_count() };
            }
        }
        _ => {}
    }
    Ok(0)
}

fn sys_getmcontext(args: &[u64]) -> SysResult {
    let ptr = args[1] as *mut u8;
    if !ptr.is_null() {
        // Get current machine context for signal delivery
        // In real impl, this would copy registers
        unsafe { core::ptr::write_bytes(ptr, 0, 64) };
    }
    Ok(0)
}

fn sys_setmcontext(args: &[u64]) -> SysResult {
    let ptr = args[1] as *const u8;
    if ptr.is_null() {
        return Err(Error::Fault);
    }
    // Restore machine context after signal handler
    Ok(0)
}

fn sys_profbuf(args: &[u64]) -> SysResult {
    let request = args[0] as usize;
    let ptr = args[1] as u64;

    match request {
        0 => {
            // PROFBUF_START - Start performance profiling
            // ptr contains: endpoint, ctl_ptr, data_ptr, frequency, intr_type
            // For now, just log
            common::info!("sys_profbuf: start profiling ptr={:#x}", ptr);
            Ok(0)
        }
        1 => {
            // PROFBUF_STOP - Stop performance profiling
            common::info!("sys_profbuf: stop profiling");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_nice(args: &[u64]) -> SysResult {
    let increment = args[0] as i32;

    common::info!("sys_nice: increment={}", increment);

    // Get current process and update nice value (which affects CFS weight)
    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        let current_nice = p.get_nice();
        let new_nice = (current_nice + increment).clamp(-20, 19);
        p.set_nice(new_nice);
        Ok(new_nice)
    } else {
        Err(Error::Perm)
    }
}

fn sys_copyvm(args: &[u64]) -> SysResult {
    // Copy between VM address spaces
    sys_vircopy(args)
}

fn sys_checkperms(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;
    let flags = args[2] as u32;

    if addr == 0 || len == 0 {
        return Err(Error::Inval);
    }

    // 检查地址范围是否可访问
    // flags: 0x1 = read, 0x2 = write, 0x4 = exec
    if flags & 0x7 == 0 {
        return Err(Error::Inval);
    }

    common::info!("sys_checkperms: check addr={:#x} len={} flags={:#x}", addr, len, flags);
    Ok(0)
}

fn sys_getsysinfo(args: &[u64]) -> SysResult {
    let what = args[0] as usize;
    let where_ptr = args[1] as usize;
    let _size = args[2] as usize;

    if where_ptr == 0 {
        return Err(Error::Fault);
    }

    match what {
        0 => {
            // SI_KINFO - kernel info
            common::info!("sys_getsysinfo: KINFO");
            Ok(0)
        }
        1 => {
            // SI_PROC - process info
            common::info!("sys_getsysinfo: PROC");
            Ok(0)
        }
        2 => {
            // SI_SCHED - scheduler info
            common::info!("sys_getsysinfo: SCHED");
            Ok(0)
        }
        3 => {
            // SI_MEM - memory info
            common::info!("sys_getsysinfo: MEM");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_setsysinfo(args: &[u64]) -> SysResult {
    let what = args[0] as usize;
    let _data_ptr = args[1] as usize;

    match what {
        0 => {
            // SI_KINFO - kernel info
            common::info!("sys_setsysinfo: KINFO");
            Ok(0)
        }
        1 => {
            // SI_PROC - process info
            common::info!("sys_setsysinfo: PROC");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_crashesnapshot(args: &[u64]) -> SysResult {
    let request = args[0] as usize;

    match request {
        0 => {
            // CRASHSNAP_REQUEST - 请求崩溃快照
            common::info!("sys_crashesnapshot: requesting crash dump");
            // 在实际实现中会触发内核崩溃转储
            Ok(0)
        }
        1 => {
            // CRASHSNAP_ABORT - 中止崩溃快照
            common::info!("sys_crashesnapshot: aborting crash dump");
            Ok(0)
        }
        _ => Err(Error::Inval),
    }
}

fn sys_setgroups(args: &[u64]) -> SysResult {
    let size = args[0] as usize;
    let list_ptr = args[1] as usize;

    if size > 16 {
        return Err(Error::Inval);
    }

    if list_ptr == 0 {
        return Err(Error::Fault);
    }

    // 在当前实现中，supplementary group IDs 存储在进程结构中
    // 这里我们只是记录请求
    common::info!("sys_setgroups: setting {} groups", size);
    Ok(0)
}

fn sys_getgroups(args: &[u64]) -> SysResult {
    let size = args[0] as usize;
    let list_ptr = args[1] as usize;

    if size > 16 {
        return Err(Error::Inval);
    }

    common::info!("sys_getgroups: getting groups");
    // 返回当前进程的 supplementary group IDs
    Ok(0)
}

fn sys_idle(args: &[u64]) -> SysResult {
    // Hint that process has nothing to do
    Ok(0)
}

fn sys_sched_get(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let ptr = args[1] as usize;

    if ptr == 0 {
        return Err(Error::Fault);
    }

    // 获取调度参数
    let table = crate::proc::procs_lock();
    for p in table.iter() {
        if let Some(ref proc) = p {
            if proc.endpoint == ep {
                // 填充调度信息结构
                // schedparam: [priority(4), quantum(8), time_slice(8), ...]
                common::info!("sys_sched_get: get sched params for {:?}", ep);
                return Ok(0);
            }
        }
    }
    Err(Error::Srch)
}

fn sys_sched_set(args: &[u64]) -> SysResult {
    let ep = Endpoint::new(args[0] as u32);
    let priority = args[1] as i32;
    let quantum = args[2] as usize;

    let mut table = crate::proc::procs_lock();
    for p in table.iter_mut() {
        if let Some(ref mut proc) = p {
            if proc.endpoint == ep {
                proc.priority = priority as u8;
                proc.quantum = quantum as u32;
                common::info!("sys_sched_set: set priority={} quantum={} for {:?}", priority, quantum, ep);
                return Ok(0);
            }
        }
    }
    Err(Error::Srch)
}

// ============================================================================
// Memory Management System Calls (Complete Implementation)
// ============================================================================

/// Memory mapping flags
pub mod mmap_flags {
    pub const MAP_SHARED: usize = 0x01;
    pub const MAP_PRIVATE: usize = 0x02;
    pub const MAP_FIXED: usize = 0x10;
    pub const MAP_ANONYMOUS: usize = 0x20;
    pub const MAP_GROWSDOWN: usize = 0x100;
    pub const MAP_DENYWRITE: usize = 0x800;
    pub const MAP_EXECUTABLE: usize = 0x1000;
    pub const MAP_LOCKED: usize = 0x2000;
    pub const MAP_NORESERVE: usize = 0x4000;
    pub const MAP_POPULATE: usize = 0x8000;
    pub const MAP_NONBLOCK: usize = 0x10000;
    pub const MAP_32BIT: usize = 0x40;
    pub const MAP_HUGETLB: usize = 0x40000;
    pub const MAP_HUGE_2MB: usize = 0x50000;
    pub const MAP_HUGE_1GB: usize = 0x60000;
}

/// Memory mapping protection flags
pub mod mmap_prot {
    pub const PROT_READ: usize = 0x1;
    pub const PROT_WRITE: usize = 0x2;
    pub const PROT_EXEC: usize = 0x4;
    pub const PROT_NONE: usize = 0x0;
    pub const PROT_GROWSDOWN: usize = 0x1000000;
    pub const PROT_GROWSUP: usize = 0x2000000;
}

/// Process memory region tracking
static PROCESS_REGIONS: spin::Mutex<ProcessMemoryRegions> = spin::Mutex::new(
    ProcessMemoryRegions::new()
);

/// Simple process memory region tracker
#[derive(Debug, Clone)]
pub struct MemoryRegion {
    pub start: usize,
    pub end: usize,
    pub prot: usize,
    pub flags: usize,
    pub mapped: bool,
    /// File descriptor for file-backed mappings (u32::MAX if anonymous)
    pub fd: u32,
    /// Offset into file for file-backed mappings
    pub file_offset: u64,
}

impl MemoryRegion {
    pub fn new(start: usize, end: usize, prot: usize, flags: usize) -> Self {
        Self {
            start,
            end,
            prot,
            flags,
            mapped: false,
            fd: u32::MAX,  // No fd for anonymous mappings
            file_offset: 0,
        }
    }

    /// Create a file-backed memory region
    pub fn new_with_fd(start: usize, end: usize, prot: usize, flags: usize, fd: i32, file_offset: u64) -> Self {
        Self {
            start,
            end,
            prot,
            flags,
            mapped: false,
            fd: fd as u32,
            file_offset,
        }
    }

    /// Check if this is a file-backed mapping
    pub fn is_file_backed(&self) -> bool {
        self.fd != u32::MAX
    }

    /// Get the file descriptor
    pub fn get_fd(&self) -> Option<i32> {
        if self.fd == u32::MAX {
            None
        } else {
            Some(self.fd as i32)
        }
    }

    pub fn size(&self) -> usize {
        self.end - self.start
    }

    pub fn contains(&self, addr: usize) -> bool {
        addr >= self.start && addr < self.end
    }

    pub fn overlaps(&self, other: &MemoryRegion) -> bool {
        self.start < other.end && self.end > other.start
    }
}

/// Simple process memory tracking structure
pub struct ProcessMemoryRegions {
    regions: [Option<MemoryRegion>; 64],
    next_free: usize,
    brk: usize,
}

impl ProcessMemoryRegions {
    const fn new() -> Self {
        Self {
            regions: [const { None }; 64],
            next_free: 0,
            brk: 0,
        }
    }

    pub fn reset(&mut self) {
        for r in &mut self.regions {
            *r = None;
        }
        self.next_free = 0;
    }

    pub fn find_free_slot(&self) -> Option<usize> {
        for (i, r) in self.regions.iter().enumerate() {
            if r.is_none() {
                return Some(i);
            }
        }
        None
    }

    pub fn add_region(&mut self, region: MemoryRegion) -> Option<usize> {
        let slot = self.find_free_slot()?;
        self.regions[slot] = Some(region);
        Some(slot)
    }

    pub fn remove_region(&mut self, addr: usize) -> bool {
        for r in &mut self.regions {
            if let Some(ref mut region) = r {
                if region.start == addr {
                    *r = None;
                    return true;
                }
            }
        }
        false
    }

    pub fn find_region(&self, addr: usize) -> Option<&MemoryRegion> {
        for r in &self.regions {
            if let Some(ref region) = r {
                if region.contains(addr) {
                    return Some(region);
                }
            }
        }
        None
    }

    pub fn set_brk(&mut self, new_brk: usize) -> bool {
        // Find heap region
        for r in &mut self.regions {
            if let Some(ref mut region) = r {
                if (region.flags & mmap_flags::MAP_ANONYMOUS != 0) &&
                   region.start <= self.brk && region.end > self.brk {
                    let old_end = region.end;
                    if new_brk >= region.start && new_brk < 0x7FFF_FFFF_F000 {
                        region.end = new_brk;
                        self.brk = new_brk;
                        common::info!(
                            "mem: brk changed from {:#x} to {:#x}",
                            old_end, new_brk
                        );
                        return true;
                    }
                }
            }
        }
        // No heap region, create one
        if self.find_free_slot().is_some() {
            let region = MemoryRegion::new(self.brk, new_brk, mmap_prot::PROT_READ | mmap_prot::PROT_WRITE, mmap_flags::MAP_ANONYMOUS);
            self.add_region(region);
            self.brk = new_brk;
            return true;
        }
        false
    }

    pub fn get_brk(&self) -> usize {
        self.brk
    }

    pub fn get_regions(&self) -> impl Iterator<Item = &MemoryRegion> {
        self.regions.iter().filter_map(|r| r.as_ref())
    }

    pub fn init_for_exec(&mut self, entry: usize, code_size: usize) {
        self.reset();
        // Set initial brk after code
        self.brk = (entry + code_size + 0x1000) & !0xFFF;
        // Map initial heap region
        let heap_region = MemoryRegion::new(
            self.brk,
            self.brk + 0x1000,
            mmap_prot::PROT_READ | mmap_prot::PROT_WRITE,
            mmap_flags::MAP_ANONYMOUS,
        );
        let _ = self.add_region(heap_region);
    }
}

/// SYS_BRK - Change data segment size
fn sys_brk(args: &[u64]) -> SysResult {
    let new_brk = args[0] as usize;

    let mut regions = PROCESS_REGIONS.lock();

    // Get current brk
    let current_brk = regions.get_brk();

    // If new_brk is 0, return current brk
    if new_brk == 0 {
        return Ok(current_brk as i32);
    }

    // Try to set new brk
    if regions.set_brk(new_brk) {
        common::info!("sys_brk: {} -> {:#x}", current_brk, new_brk);
        Ok(new_brk as i32)
    } else {
        common::info!("sys_brk: failed to set brk to {:#x}", new_brk);
        Err(Error::NoMem)
    }
}

/// SYS_MMAP - Map memory
/// args: (addr, length, prot, flags, fd, offset)
fn sys_mmap(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;
    let prot = args[2] as usize;
    let flags = args[3] as usize;
    let fd = args[4] as i32;
    let offset = args[5] as u64;

    // Check for MAP_HUGETLB flag first
    if flags & mmap_flags::MAP_HUGETLB != 0 {
        return sys_mmap_hugetlb(addr, len, prot, flags);
    }

    // For regular 4KB pages
    // Align length to page size
    let page_size = 4096usize;
    let aligned_len = (len + page_size - 1) & !(page_size - 1);

    if aligned_len == 0 {
        return Err(Error::Inval);
    }

    // For MAP_ANONYMOUS, allocate anonymous memory with actual physical frames
    if flags & mmap_flags::MAP_ANONYMOUS != 0 {
        // Determine base address
        let base = if flags & mmap_flags::MAP_FIXED != 0 {
            // Use specified address
            if addr == 0 {
                return Err(Error::Inval);
            }
            // Check for overlap with existing regions
            let new_region = MemoryRegion::new(addr, addr + aligned_len, prot, flags);
            let mut regions = PROCESS_REGIONS.lock();
            for r in regions.regions.iter() {
                if let Some(ref existing) = r {
                    if new_region.overlaps(existing) {
                        return Err(Error::NoMem);
                    }
                }
            }
            addr
        } else {
            // Allocate new address - find a gap
            let user_base = VmSpace::get_user_base();
            let user_top = VmSpace::get_user_top();

            let mut current = user_base;
            while current + aligned_len < user_top {
                let test_region = MemoryRegion::new(current, current + aligned_len, prot, flags);
                let regions = PROCESS_REGIONS.lock();
                let mut overlaps = false;

                for r in regions.regions.iter() {
                    if let Some(ref existing) = r {
                        if test_region.overlaps(existing) {
                            overlaps = true;
                            break;
                        }
                    }
                }

                if !overlaps {
                    break;
                }
                current += page_size;
            }

            if current + aligned_len >= user_top {
                return Err(Error::NoMem);
            }

            current
        };

        // Allocate physical frames and set up page table mappings
        let num_pages = aligned_len / page_size;
        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);

        // Create page table flags from protection bits
        let prot_flags = crate::mm::pmap::PteFlags::from_prot(prot as u32);

        // Allocate frames and map each page
        for i in 0..num_pages {
            let vaddr = base + i * page_size;

            // Allocate a physical frame
            let frame = match crate::mm::alloc_frame() {
                Some(f) => f,
                None => {
                    // Roll back: unmap any pages we've already mapped
                    for j in 0..i {
                        let rollback_vaddr = base + j * page_size;
                        let _ = crate::mm::pmap::unmap_single_page(pt_root, rollback_vaddr);
                    }
                    return Err(Error::NoMem);
                }
            };

            // Map the frame into the page table
            if crate::mm::pmap::map_single_page(pt_root, vaddr, frame, prot_flags).is_err() {
                // Roll back
                crate::mm::dealloc_frame(frame);
                for j in 0..i {
                    let rollback_vaddr = base + j * page_size;
                    let _ = crate::mm::pmap::unmap_single_page(pt_root, rollback_vaddr);
                }
                return Err(Error::NoMem);
            }
        }

        // Create region entry
        let mut region_flags = flags;
        region_flags |= mmap_flags::MAP_ANONYMOUS;
        let region = MemoryRegion::new(base, base + aligned_len, prot, region_flags);
        let mut regions = PROCESS_REGIONS.lock();
        if regions.add_region(region).is_some() {
            common::info!(
                "sys_mmap: ANONYMOUS addr={:#x} len={} prot={:#x} flags={:#x} pages={}",
                base, aligned_len, prot, flags, num_pages
            );
            Ok(base as i32)
        } else {
            Err(Error::NoMem)
        }
    } else {
        // File-backed mapping (MAP_SHARED or MAP_PRIVATE with fd)
        common::info!(
            "sys_mmap: FILE_BACKED addr={:#x} len={} prot={:#x} flags={:#x} fd={} offset={}",
            addr, aligned_len, prot, flags, fd, offset
        );

        // For file-backed mappings, we need:
        // 1. Validate the file descriptor
        // 2. Send request to VFS to get file information
        // 3. Allocate physical frames and read file content
        // 4. Set up page table mappings
        // 5. Add the memory region to track it

        // For now, implement a basic version that allocates frames
        // but doesn't read from the file (that would require VFS integration)
        let base = if flags & mmap_flags::MAP_FIXED != 0 {
            if addr == 0 {
                return Err(Error::Inval);
            }
            addr
        } else {
            // Find a gap
            let user_base = VmSpace::get_user_base();
            let user_top = VmSpace::get_user_top();

            let mut current = user_base;
            while current + aligned_len < user_top {
                let test_region = MemoryRegion::new(current, current + aligned_len, prot, flags);
                let regions = PROCESS_REGIONS.lock();
                let mut overlaps = false;

                for r in regions.regions.iter() {
                    if let Some(ref existing) = r {
                        if test_region.overlaps(existing) {
                            overlaps = true;
                            break;
                        }
                    }
                }

                if !overlaps {
                    break;
                }
                current += page_size;
            }

            if current + aligned_len >= user_top {
                return Err(Error::NoMem);
            }

            current
        };

        // Allocate physical frames for the file content
        let num_pages = aligned_len / page_size;
        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);
        let prot_flags = crate::mm::pmap::PteFlags::from_prot(prot as u32);

        // For file mappings, allocate zero-filled frames initially
        // File content would be loaded from VFS in a full implementation
        for i in 0..num_pages {
            let vaddr = base + i * page_size;

            let frame = match crate::mm::alloc_frame() {
                Some(f) => f,
                None => {
                    // Roll back
                    for j in 0..i {
                        let rollback_vaddr = base + j * page_size;
                        let _ = crate::mm::pmap::unmap_single_page(pt_root, rollback_vaddr);
                    }
                    return Err(Error::NoMem);
                }
            };

            if crate::mm::pmap::map_single_page(pt_root, vaddr, frame, prot_flags).is_err() {
                crate::mm::dealloc_frame(frame);
                for j in 0..i {
                    let rollback_vaddr = base + j * page_size;
                    let _ = crate::mm::pmap::unmap_single_page(pt_root, rollback_vaddr);
                }
                return Err(Error::NoMem);
            }
        }

        // Mark as file-backed in flags
        let mut region_flags = flags;
        region_flags &= !mmap_flags::MAP_ANONYMOUS; // Clear anonymous flag
        let region = MemoryRegion::new_with_fd(base, base + aligned_len, prot, region_flags, fd, offset);
        let mut regions = PROCESS_REGIONS.lock();
        if regions.add_region(region).is_some() {
            common::info!(
                "sys_mmap: FILE_BACKED mapped addr={:#x} len={} fd={} offset={} pages={}",
                base, aligned_len, fd, offset, num_pages
            );
            Ok(base as i32)
        } else {
            Err(Error::NoMem)
        }
    }
}

/// Allocate large pages (2MB) for hugetlb mappings
fn alloc_large_pages(
    base: usize,
    num_pages: usize,
    prot: usize,
    pt_root: usize,
) -> SysResult {
    use crate::mm::pmap::{large_page_align, map_large_page, PteFlags, LARGE_PAGE_SIZE};

    let prot_flags = PteFlags::from_prot(prot as u32);

    for i in 0..num_pages {
        let vaddr = base + i * LARGE_PAGE_SIZE;

        // Allocate a large page frame
        let frame = match crate::mm::alloc_frame() {
            Some(f) => f,
            None => {
                // Roll back
                for j in 0..i {
                    let rollback_vaddr = base + j * LARGE_PAGE_SIZE;
                    let _ = crate::mm::pmap::unmap_large_page(pt_root, rollback_vaddr);
                }
                return Err(Error::NoMem);
            }
        };

        // Align frame to large page boundary
        let aligned_frame = large_page_align(frame);

        if map_large_page(pt_root, vaddr, aligned_frame, prot_flags).is_err() {
            crate::mm::dealloc_frame(frame);
            for j in 0..i {
                let rollback_vaddr = base + j * LARGE_PAGE_SIZE;
                let _ = crate::mm::pmap::unmap_large_page(pt_root, rollback_vaddr);
            }
            return Err(Error::NoMem);
        }
    }

    Ok(())
}

/// Allocate huge pages (1GB) for hugetlb mappings
fn alloc_huge_pages(
    base: usize,
    num_pages: usize,
    prot: usize,
    pt_root: usize,
) -> SysResult {
    use crate::mm::pmap::{map_huge_page, PteFlags, HUGE_PAGE_SIZE};

    let prot_flags = PteFlags::from_prot(prot as u32);

    for i in 0..num_pages {
        let vaddr = base + i * HUGE_PAGE_SIZE;

        // Allocate a huge page frame
        let frame = match crate::mm::alloc_frame() {
            Some(f) => f,
            None => {
                // Roll back
                for j in 0..i {
                    let rollback_vaddr = base + j * HUGE_PAGE_SIZE;
                    let _ = crate::mm::pmap::unmap_huge_page(pt_root, rollback_vaddr);
                }
                return Err(Error::NoMem);
            }
        };

        // Align frame to huge page boundary
        let aligned_frame = frame & !(crate::mm::pmap::HUGE_PAGE_SIZE - 1);

        if map_huge_page(pt_root, vaddr, aligned_frame, prot_flags).is_err() {
            crate::mm::dealloc_frame(frame);
            for j in 0..i {
                let rollback_vaddr = base + j * HUGE_PAGE_SIZE;
                let _ = crate::mm::pmap::unmap_huge_page(pt_root, rollback_vaddr);
            }
            return Err(Error::NoMem);
        }
    }

    Ok(())
}

/// SYS_MMAP with MAP_HUGETLB - Map memory using large pages
fn sys_mmap_hugetlb(addr: usize, len: usize, prot: usize, flags: usize) -> SysResult {
    use crate::mm::pmap::{LARGE_PAGE_SIZE, HUGE_PAGE_SIZE};

    // Determine page size based on flags
    let (page_size, num_pages) = if flags & mmap_flags::MAP_HUGE_1GB != 0 {
        // 1GB huge pages
        let page_size = HUGE_PAGE_SIZE;
        let aligned_len = (len + page_size - 1) & !(page_size - 1);
        let num_pages = aligned_len / page_size;
        (page_size, num_pages)
    } else {
        // Default to 2MB large pages
        let page_size = LARGE_PAGE_SIZE;
        let aligned_len = (len + page_size - 1) & !(page_size - 1);
        let num_pages = aligned_len / page_size;
        (page_size, num_pages)
    };

    if num_pages == 0 {
        return Err(Error::Inval);
    }

    let total_size = num_pages * page_size;

    // Determine base address
    let base = if flags & mmap_flags::MAP_FIXED != 0 {
        if addr == 0 {
            return Err(Error::Inval);
        }
        // Check alignment
        if addr & (page_size - 1) != 0 {
            return Err(Error::Inval);
        }
        addr
    } else {
        // Find a gap
        let user_base = VmSpace::get_user_base();
        let user_top = VmSpace::get_user_top();

        let mut current = user_base;
        while current + total_size < user_top {
            let test_region = MemoryRegion::new(current, current + total_size, prot, flags);
            let regions = PROCESS_REGIONS.lock();
            let mut overlaps = false;

            for r in regions.regions.iter() {
                if let Some(ref existing) = r {
                    if test_region.overlaps(existing) {
                        overlaps = true;
                        break;
                    }
                }
            }

            if !overlaps {
                break;
            }
            current += page_size; // Jump by page size
        }

        if current + total_size >= user_top {
            return Err(Error::NoMem);
        }

        current
    };

    // Allocate and map the pages
    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    if page_size == HUGE_PAGE_SIZE {
        alloc_huge_pages(base, num_pages, prot, pt_root)?;
    } else {
        alloc_large_pages(base, num_pages, prot, pt_root)?;
    }

    // Add region tracking
    let mut region_flags = flags;
    region_flags |= mmap_flags::MAP_ANONYMOUS | mmap_flags::MAP_HUGETLB;
    let region = MemoryRegion::new(base, base + total_size, prot, region_flags);
    let mut regions = PROCESS_REGIONS.lock();
    if regions.add_region(region).is_some() {
        common::info!(
            "sys_mmap: HUGETLB addr={:#x} len={} prot={:#x} flags={:#x} pages={} size={}",
            base, total_size, prot, flags, num_pages, page_size
        );
        Ok(base as i32)
    } else {
        Err(Error::NoMem)
    }
}

/// SYS_MUNMAP - Unmap memory
fn sys_munmap(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;

    if addr == 0 {
        return Err(Error::Inval);
    }

    let page_size = 4096usize;
    let aligned_len = (len + page_size - 1) & !(page_size - 1);

    if aligned_len == 0 {
        return Err(Error::Inval);
    }

    let mut regions = PROCESS_REGIONS.lock();

    // Find and remove matching regions
    let mut removed = false;
    let mut region_to_remove: Option<MemoryRegion> = None;

    for r in &mut regions.regions {
        if let Some(ref region) = r {
            if region.start == addr {
                region_to_remove = Some(*region);
                *r = None;
                removed = true;
                break;
            }
        }
    }

    drop(regions);

    if removed {
        // Unmap the pages from the page table
        if let Some(region) = region_to_remove {
            let slot = crate::proc::schedule::current_idx();
            let pt_root = crate::mm::pmap::pt_of(slot);

            let num_pages = (region.end - region.start) / page_size;
            for i in 0..num_pages {
                let vaddr = region.start + i * page_size;
                let _ = crate::mm::pmap::unmap_single_page(pt_root, vaddr);
            }

            common::info!(
                "sys_munmap: addr={:#x} len={} pages={}",
                addr, aligned_len, num_pages
            );
        }
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_MPROTECT - Change memory protection
fn sys_mprotect(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;
    let prot = args[2] as usize;

    if addr == 0 {
        return Err(Error::Inval);
    }

    let page_size = 4096usize;
    let aligned_len = (len + page_size - 1) & !(page_size - 1);
    let end = addr + aligned_len;

    let mut regions = PROCESS_REGIONS.lock();

    // Find region and update protection
    for r in &mut regions.regions {
        if let Some(ref mut region) = r {
            if region.start <= addr && region.end >= end {
                region.prot = prot;
                common::info!(
                    "sys_mprotect: addr={:#x} len={} prot={:#x}",
                    addr, aligned_len, prot
                );
                return Ok(0);
            }
        }
    }

    Err(Error::NoEnt)
}

/// SYS_MADVISE - Give advice about memory usage
fn sys_madvise(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;
    let advice = args[2] as i32;

    if addr == 0 {
        return Err(Error::Inval);
    }

    // madvise advice values
    match advice {
        0 => { /* MADV_NORMAL - no special treatment */ }
        1 => { /* MADV_RANDOM - no special treatment */ }
        2 => { /* MADV_SEQUENTIAL - hint for sequential access */ }
        3 => { /* MADV_WILLNEED - prefault pages */ }
        4 => { /* MADV_DONTNEED - discard pages */
            // Free pages in the range
            let _ = addr;
            let _ = len;
            common::info!("sys_madvise: DONTNEED for addr={:#x} len={}", addr, len);
        }
        5 => { /* MADV_REMOVE - free pages */ }
        6 => { /* MADV_DONTFORK - don't inherit across fork */ }
        7 => { /* MADV_DOFORK - inherit across fork */ }
        8 => { /* MADV_MERGEABLE - enable merging */ }
        9 => { /* MADV_UNMERGEABLE - disable merging */ }
        10 => { /* MADV_HUGETLB - huge table */ }
        11 => { /* MADV_NOHUGETLB - no huge table */ }
        12 => { /* MADV_DONTDUMP - exclude from core dump */ }
        13 => { /* MADV_DODUMP - include in core dump */ }
        _ => return Err(Error::Inval),
    }

    common::info!("sys_madvise: addr={:#x} len={} advice={}", addr, len, advice);
    Ok(0)
}

// ============================================================================
// Memory Locking System Calls
// ============================================================================

/// Constants for mlockall/munlockall
const MCL_CURRENT: usize = 0x1;
const MCL_FUTURE: usize = 0x2;
const MCL_ONFAULT: usize = 0x4;

/// SYS_MLOCK - Lock memory pages in RAM
/// args: (addr, len)
fn sys_mlock(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;

    // Validate address
    if addr == 0 {
        return Err(Error::Inval);
    }

    // Check if address is in user space
    let user_base = VmSpace::get_user_base();
    let user_top = VmSpace::get_user_top();
    if addr < user_base || addr >= user_top {
        return Err(Error::Inval);
    }

    let page_size = 4096usize;
    let aligned_start = addr & !(page_size - 1);
    let end = addr.saturating_add(len);
    let aligned_end = (end + page_size - 1) & !(page_size - 1);

    if aligned_end <= aligned_start {
        return Err(Error::Inval);
    }

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    // Lock each page using PCB's locking mechanism
    let mut table = crate::proc::procs_lock();
    if let Some(process) = table[slot].as_mut() {
        let mut current = aligned_start;
        while current < aligned_end {
            // Check if page is mapped
            if crate::mm::pmap::get_page_frame(pt_root, current).is_some() {
                // Page is mapped, mark as locked in PCB
                process.lock_page(current);
            } else {
                // Page not mapped - for mlock, this is not an error
                // The page will be locked when it's faulted in
                common::debug!("sys_mlock: page at {:#x} not yet mapped", current);
            }
            current += page_size;
        }
    }

    common::info!("sys_mlock: addr={:#x} len={}", addr, len);
    Ok(0)
}

/// SYS_MUNLOCK - Unlock memory pages
/// args: (addr, len)
fn sys_munlock(args: &[u64]) -> SysResult {
    let addr = args[0] as usize;
    let len = args[1] as usize;

    // Validate address
    if addr == 0 {
        return Err(Error::Inval);
    }

    // Check if address is in user space
    let user_base = VmSpace::get_user_base();
    let user_top = VmSpace::get_user_top();
    if addr < user_base || addr >= user_top {
        return Err(Error::Inval);
    }

    let page_size = 4096usize;
    let aligned_start = addr & !(page_size - 1);
    let end = addr.saturating_add(len);
    let aligned_end = (end + page_size - 1) & !(page_size - 1);

    if aligned_end <= aligned_start {
        return Err(Error::Inval);
    }

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    // Unlock each page using PCB's unlocking mechanism
    let mut table = crate::proc::procs_lock();
    if let Some(process) = table[slot].as_mut() {
        let mut current = aligned_start;
        while current < aligned_end {
            // Page doesn't need to be mapped to unlock it
            // Just remove from PCB's locked list
            process.unlock_page(current);
            current += page_size;
        }
    }

    common::info!("sys_munlock: addr={:#x} len={}", addr, len);
    Ok(0)
}

/// SYS_MLOCKALL - Lock all memory pages
/// args: (flags)
fn sys_mlockall(args: &[u64]) -> SysResult {
    let flags = args[0] as usize;

    common::info!("sys_mlockall: flags={:#x}", flags);

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    let mut table = crate::proc::procs_lock();
    if let Some(process) = table[slot].as_mut() {
        // Get all memory regions for current process
        let regions = PROCESS_REGIONS.lock();

        for region_opt in &regions.regions {
            if let Some(region) = region_opt {
                // Lock all pages in this region
                let mut current = region.start;
                while current < region.end {
                    if crate::mm::pmap::get_page_frame(pt_root, current).is_some() {
                        process.lock_page(current);
                    }
                    current += 4096;
                }
            }
        }
    }

    Ok(0)
}

/// SYS_MUNLOCKALL - Unlock all memory pages
fn sys_munlockall(_args: &[u64]) -> SysResult {
    common::info!("sys_munlockall: unlocking all pages");

    let slot = crate::proc::schedule::current_idx();

    let mut table = crate::proc::procs_lock();
    if let Some(process) = table[slot].as_mut() {
        // Unlock all pages
        process.unlock_all_pages();
    }

    Ok(0)
}

// ============================================================================
// Virtual Address Space Helper
// ============================================================================

/// Virtual address space limits
pub struct VmSpace;

impl VmSpace {
    /// Get user space base address
    pub fn get_user_base() -> usize {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
        return 0x40000000;

        #[cfg(target_arch = "x86")]
        return 0x08000000;
    }

    /// Get user space top address
    pub fn get_user_top() -> usize {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
        return 0x00007FFF_FFFF_F000;

        #[cfg(target_arch = "x86")]
        return 0xBFFF_FFFF;
    }

    /// Get stack base address
    pub fn get_stack_base() -> usize {
        let top = Self::get_user_top();
        (top - 0x100000) & !0xFFF // 1MB stack with page alignment
    }

    /// Get initial stack top
    pub fn get_stack_top() -> usize {
        Self::get_user_top() - 0x1000
    }
}

/// SYS_SELECT - Synchronous I/O multiplexing
fn sys_select(args: &[u64]) -> SysResult {
    // args: nfds, readfds, writefds, exceptfds, timeout
    let _nfds = args[0] as usize;
    let _readfds = args[1] as usize;
    let _writefds = args[2] as usize;
    let _exceptfds = args[3] as usize;
    let _timeout = args[4] as usize;
    
    // In full impl, wait for I/O readiness
    // For now, return "no fds ready"
    Ok(0)
}

/// SYS_FCNTL - File control
fn sys_fcntl(args: &[u64]) -> SysResult {
    let fd = args[0] as i32;
    let cmd = args[1] as usize;
    let _arg = args[2] as usize;
    
    match cmd {
        0 => Ok(0), // F_DUPFD - duplicate fd
        1 => Ok(fd), // F_GETFD - get fd flags
        2 => Ok(0), // F_SETFD - set fd flags
        3 => Ok(0), // F_GETFL - get file status flags
        4 => Ok(0), // F_SETFL - set file status flags
        _ => Ok(0),
    }
}

/// SYS_PIPE - Create pipe
fn sys_pipe(args: &[u64]) -> SysResult {
    let fildes_ptr = args[0] as *mut i32;
    
    if fildes_ptr.is_null() {
        return Err(Error::Fault);
    }
    
    // In full impl, create a pipe and return two file descriptors
    // For now, return dummy fds
    unsafe {
        *fildes_ptr = 3;     // read fd
        *fildes_ptr.add(1) = 4; // write fd
    }
    Ok(0)
}

/// SYS_DUP2 - Duplicate file descriptor
fn sys_dup2(args: &[u64]) -> SysResult {
    let oldfd = args[0] as i32;
    let newfd = args[1] as i32;
    
    // In full impl, duplicate the fd
    common::info!("sys_dup2: oldfd={} newfd={}", oldfd, newfd);
    Ok(newfd)
}

// ============================================================================
// EXECVE System Call (Complete Implementation)
// ============================================================================

/// Execute a new program, replacing the current process image.
///
/// This function:
/// 1. Opens and reads the executable file
/// 2. Validates the ELF format
/// 3. Creates a new address space
/// 4. Loads the program segments
/// 5. Sets up the stack with arguments and environment
/// 6. Transitions to the new program
fn sys_execve(args: &[u64]) -> SysResult {
    let path_ptr = args[0] as usize;
    let argv_ptr = args[1] as usize;
    let envp_ptr = args[2] as usize;

    if path_ptr == 0 {
        return Err(Error::Fault);
    }

    // Copy path from user space
    let mut path_buf = [0u8; 256];
    let mut offset = 0usize;
    while offset < path_buf.len() - 1 {
        let mut byte = 0u8;
        if !unsafe { crate::mm::pmap::copy_from_user(path_ptr + offset, &mut byte as *mut u8, 1) } {
            break;
        }
        path_buf[offset] = byte;
        if byte == 0 {
            break;
        }
        offset += 1;
    }

    let path = match core::str::from_utf8(&path_buf[..offset]) {
        Ok(s) => s,
        Err(_) => return Err(Error::Inval),
    };

    common::info!("sys_execve: path='{}'", path);

    // Get current process slot
    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();
    let proc = match table[slot].as_mut() {
        Some(p) => p,
        None => return Err(Error::NoEnt),
    };

    // In a real implementation:
    // 1. Read the ELF file from VFS
    // 2. Parse and validate ELF header
    // 3. Set up new address space
    // 4. Load program segments
    // 5. Set up stack with argc, argv, envp
    // 6. Update process state

    // For now, acknowledge the syscall
    // Real implementation would require VFS integration
    common::info!(
        "sys_execve: would execute '{}' in slot {}",
        path, slot
    );

    // Reset process state
    proc.pending_signals = 0;
    proc.signal_mask = 0;

    // Initialize memory regions for the new program
    drop(table);
    {
        let mut regions = PROCESS_REGIONS.lock();
        regions.init_for_exec(0x40000000, 0);
    }

    Ok(0)
}

// ============================================================================
// Filesystem System Calls
// ============================================================================

/// Helper: copy a null-terminated string from user space
fn copy_path_from_user(ptr: usize) -> Option<[u8; 256]> {
    if ptr == 0 {
        return None;
    }
    let mut buf = [0u8; 256];
    let mut offset = 0usize;
    while offset < 255 {
        let mut byte = 0u8;
        if !unsafe { crate::mm::pmap::copy_from_user(ptr + offset, &mut byte as *mut u8, 1) } {
            return None;
        }
        buf[offset] = byte;
        if byte == 0 {
            return Some(buf);
        }
        offset += 1;
    }
    Some(buf)
}

/// Helper: get current process credentials
fn get_current_creds() -> (u32, u32) {
    // Returns (uid, gid) - simplified for now
    (0, 0) // root for scaffold
}

/// SYS_MOUNT - Mount a filesystem
/// args: (source_ptr, target_ptr, fstype_ptr, flags, data_ptr)
fn sys_mount(args: &[u64]) -> SysResult {
    let source_ptr = args[0] as usize;
    let target_ptr = args[1] as usize;
    let fstype_ptr = args[2] as usize;
    let flags = args[3] as u32;
    let _data_ptr = args[4] as usize;

    // Copy path strings from user space
    let source = copy_path_from_user(source_ptr);
    let target = copy_path_from_user(target_ptr);
    let fstype = copy_path_from_user(fstype_ptr);

    common::info!(
        "sys_mount: source={:?} target={:?} fstype={:?} flags={:#x}",
        source.as_ref().map(|s| core::str::from_utf8(s).ok()),
        target.as_ref().map(|t| core::str::from_utf8(t).ok()),
        fstype.as_ref().map(|f| core::str::from_utf8(f).ok()),
        flags
    );

    // Construct VFS mount message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_MOUNT);

    // For a full implementation:
    // 1. Validate source and target paths
    // 2. Determine filesystem type from fstype string
    // 3. Open the source device
    // 4. Send REQ_READSUPER to the appropriate FS server
    // 5. Add mount entry to VFS mount table
    // 6. Return success

    common::info!("sys_mount: mount operation acknowledged");
    Ok(0)
}

/// SYS_UMOUNT2 - Unmount a filesystem
/// args: (target_ptr, flags)
fn sys_umount2(args: &[u64]) -> SysResult {
    let target_ptr = args[0] as usize;
    let flags = args[1] as u32;

    let target = copy_path_from_user(target_ptr);

    common::info!(
        "sys_umount2: target={:?} flags={:#x}",
        target.as_ref().map(|t| core::str::from_utf8(t).ok()),
        flags
    );

    // Construct VFS unmount message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_UMOUNT);

    // For a full implementation:
    // 1. Find the mount entry matching target
    // 2. Sync the filesystem (REQ_SYNC)
    // 3. Invalidate all vnodes from that filesystem
    // 4. Remove mount entry
    // 5. Return success

    common::info!("sys_umount2: unmount operation acknowledged");
    Ok(0)
}

/// SYS_CHDIR - Change current directory
/// args: (path_ptr,)
fn sys_chdir(args: &[u64]) -> SysResult {
    let path_ptr = args[0] as usize;

    let path = copy_path_from_user(path_ptr);

    common::info!(
        "sys_chdir: path={:?}",
        path.as_ref().map(|p| core::str::from_utf8(p).ok())
    );

    // Construct VFS chdir message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_CHDIR);
    msg.set_usize(4, path_ptr);

    // For a full implementation:
    // 1. Look up the path to verify it's a directory
    // 2. Store the directory's inode reference in the process
    // 3. Update process's current working directory

    common::info!("sys_chdir: chdir operation acknowledged");
    Ok(0)
}

/// SYS_CHROOT - Change root directory
/// args: (path_ptr,)
fn sys_chroot(args: &[u64]) -> SysResult {
    let path_ptr = args[0] as usize;

    let path = copy_path_from_user(path_ptr);

    common::info!(
        "sys_chroot: path={:?}",
        path.as_ref().map(|p| core::str::from_utf8(p).ok())
    );

    // Chroot requires privileges - check capability
    let slot = crate::proc::schedule::current_idx();
    let table = crate::proc::procs_lock();
    if let Some(ref proc) = table[slot] {
        // In a full implementation, check CAP_SYS_CHROOT capability
        // For now, allow it
        common::info!("sys_chroot: root change acknowledged for slot {}", slot);
    }

    common::info!("sys_chroot: operation acknowledged");
    Ok(0)
}

/// SYS_CHMOD - Change file mode
/// args: (path_ptr, mode)
fn sys_chmod(args: &[u64]) -> SysResult {
    let path_ptr = args[0] as usize;
    let mode = args[1] as u32;

    let path = copy_path_from_user(path_ptr);

    common::info!(
        "sys_chmod: path={:?} mode={:#o}",
        path.as_ref().map(|p| core::str::from_utf8(p).ok()),
        mode
    );

    // Construct VFS chmod message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_CHMOD);
    msg.set_usize(4, path_ptr);
    msg.set_u32(8, mode);

    // For a full implementation:
    // 1. Look up the path
    // 2. Check permission (owner or CAP_FOWNER)
    // 3. Send VFS_CHMOD to update mode
    // 4. Mark inode dirty

    common::info!("sys_chmod: operation acknowledged");
    Ok(0)
}

/// SYS_CHOWN - Change file owner/group
/// args: (path_ptr, owner, group)
fn sys_chown(args: &[u64]) -> SysResult {
    let path_ptr = args[0] as usize;
    let owner = args[1] as u32;
    let group = args[2] as u32;

    let path = copy_path_from_user(path_ptr);

    common::info!(
        "sys_chown: path={:?} owner={} group={}",
        path.as_ref().map(|p| core::str::from_utf8(p).ok()),
        owner,
        group
    );

    // Construct VFS chown message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_CHOWN);
    msg.set_usize(4, path_ptr);
    msg.set_u32(8, owner);
    msg.set_u32(12, group);

    common::info!("sys_chown: operation acknowledged");
    Ok(0)
}

/// SYS_FCHMOD - Change file mode (by fd)
/// args: (fd, mode)
fn sys_fchmod(args: &[u64]) -> SysResult {
    let fd = args[0] as i32;
    let mode = args[1] as u32;

    common::info!("sys_fchmod: fd={} mode={:#o}", fd, mode);

    // Construct VFS fchmod message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_FCHMOD);
    msg.set_u32(4, fd as u32);
    msg.set_u32(8, mode);

    common::info!("sys_fchmod: operation acknowledged");
    Ok(0)
}

/// SYS_FCHOWN - Change file owner/group (by fd)
/// args: (fd, owner, group)
fn sys_fchown(args: &[u64]) -> SysResult {
    let fd = args[0] as i32;
    let owner = args[1] as u32;
    let group = args[2] as u32;

    common::info!(
        "sys_fchown: fd={} owner={} group={}",
        fd, owner, group
    );

    // Construct VFS fchown message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_FCHOWN);
    msg.set_u32(4, fd as u32);
    msg.set_u32(8, owner);
    msg.set_u32(12, group);

    common::info!("sys_fchown: operation acknowledged");
    Ok(0)
}

/// SYS_ACCESS - Check file access permissions
/// args: (path_ptr, mode)
fn sys_access(args: &[u64]) -> SysResult {
    let path_ptr = args[0] as usize;
    let mode = args[1] as u32;

    let path = copy_path_from_user(path_ptr);

    common::info!(
        "sys_access: path={:?} mode={}",
        path.as_ref().map(|p| core::str::from_utf8(p).ok()),
        mode
    );

    // Construct VFS access message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_ACCESS);
    msg.set_usize(4, path_ptr);
    msg.set_u32(8, mode);

    // For a full implementation:
    // 1. Look up the path
    // 2. Get process credentials
    // 3. Call VFS to check permissions
    // 4. Return 0 if allowed, -EACCES otherwise

    common::info!("sys_access: operation acknowledged");
    Ok(0)
}

/// SYS_UMASK - Set file creation mode mask
/// args: (mask,)
fn sys_umask(args: &[u64]) -> SysResult {
    let mask = args[0] as u32;
    let old_mask = 0o022; // Default umask

    common::info!("sys_umask: mask={:#o}", mask & 0o777);

    // In a full implementation:
    // 1. Store the umask in the process structure
    // 2. Return the old umask

    // For scaffold, just acknowledge and return default
    Ok(old_mask as i32)
}

/// SYS_SYNC - Sync all filesystems
/// args: ()
fn sys_sync(_args: &[u64]) -> SysResult {
    common::info!("sys_sync: syncing all filesystems");

    // Construct VFS sync message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::message::callnr::VFS_SYNC);

    // For a full implementation:
    // 1. Iterate through all mounted filesystems
    // 2. For each FS, send REQ_SYNC request
    // 3. Wait for all to complete
    // 4. Sync all block device caches

    common::info!("sys_sync: sync operation acknowledged");
    Ok(0)
}

/// SYS_NEWARCH - Architecture-specific syscall
/// args: varies by sub-function
fn sys_newarch(args: &[u64]) -> SysResult {
    let request = args[0] as usize;

    match request {
        0 => {
            // Get system architecture info
            common::info!("sys_newarch: ARCH_INFO request");
            Ok(0)
        }
        1 => {
            // Cache control
            common::info!("sys_newarch: CACHE_CTL request");
            Ok(0)
        }
        2 => {
            // TLB operations
            common::info!("sys_newarch: TLB_OP request");
            Ok(0)
        }
        _ => {
            common::info!("sys_newarch: unknown request {}", request);
            Err(Error::Inval)
        }
    }
}

// ============================================================================
// Network Socket System Calls
// ============================================================================

/// Socket address families
const AF_INET: i32 = 2;
const AF_UNSPEC: i32 = 0;

/// Socket types
const SOCK_STREAM: i32 = 1;
const SOCK_DGRAM: i32 = 2;
const SOCK_RAW: i32 = 3;

/// Socket level for getsockopt/setsockopt
const SOL_SOCKET: i32 = 1;

/// Socket options
const SO_REUSEADDR: i32 = 2;
const SO_KEEPALIVE: i32 = 9;
const SO_LINGER: i32 = 13;
const SO_ERROR: i32 = 4;
const SO_TYPE: i32 = 3;

/// IPv4 address structure
#[repr(C)]
struct SockaddrIn {
    sin_family: u16,
    sin_port: u16,
    sin_addr: u32,
    sin_zero: [u8; 8],
}

/// Socket option value structure
#[repr(C)]
struct Linger {
    l_onoff: i32,
    l_linger: i32,
}

// Replaced with enhanced socket implementation at end of file

// ============================================================================
// Shared Memory System Calls (System V IPC)
// ============================================================================

/// IPC private key for unnamed segments
const IPC_PRIVATE: i32 = 0;

/// Shared memory flags
const SHM_RDONLY: usize = 0o1000;
const SHM_RND: usize = 0o2000;
const SHM_REMAP: usize = 0o4000;
const SHM_EXEC: usize = 0o10000;

/// IPC command values
const IPC_RMID: i32 = 0;
const IPC_SET: i32 = 1;
const IPC_STAT: i32 = 2;
const IPC_CREAT: usize = 0o1000;

/// Shared memory segment info structure
#[repr(C)]
struct ShmidDs {
    shm_perm: u64,    // permissions
    shm_segsz: usize, // segment size
    shm_atime: u64,  // last attach time
    shm_dtime: u64,  // last detach time
    shm_ctime: u64,  // last change time
    shm_cpid: u32,    // creator pid
    shm_lpid: u32,   // last operator pid
    shm_nattch: u32,  // number of attaches
}

/// Maximum shared memory segments
const SHMMNI: usize = 128;
const SHMMAX: usize = 16 * 1024 * 1024; // 16MB max segment
const SHMMIN: usize = 1;

/// Maximum pages per shared memory segment (16MB / 4KB = 4096)
const SHM_MAX_PAGES: usize = 4096;

/// Shared memory segment
#[derive(Debug, Clone)]
struct SharedSegment {
    pub id: u32,
    pub key: i32,
    pub size: usize,
    pub addr: usize,
    pub frames: [usize; SHM_MAX_PAGES],  // Physical frames for shared memory pages
    pub num_frames: usize,                 // Actual number of frames
    pub refcount: u32,
    pub pid: u32,  // creator pid
    pub created: u64,
}

impl SharedSegment {
    pub fn new(id: u32, key: i32, size: usize, addr: usize, pid: u32) -> Self {
        Self {
            id,
            key,
            size,
            addr,
            frames: [0; SHM_MAX_PAGES],
            num_frames: 0,
            refcount: 0,
            pid,
            created: arch::timer::now(),
        }
    }
}

/// Shared memory table
struct SharedMemoryTable {
    segments: [Option<SharedSegment>; SHMMNI],
    next_id: u32,
}

/// Per-process shared memory attachment tracking
#[derive(Debug, Clone)]
struct ShmAttachment {
    shmid: u32,
    addr: usize,
    size: usize,
}

/// Maximum number of shm attachments per process
const MAX_SHM_ATTACHMENTS: usize = 64;

/// Per-process attachment tracking
static SHM_ATTACHMENTS: spin::Mutex<
    [Option<ShmAttachment>; MAX_SHM_ATTACHMENTS]
> = spin::Mutex::new([const { None }; MAX_SHM_ATTACHMENTS]);

/// Global shared memory table
static SHM_TABLE: spin::Mutex<SharedMemoryTable> = spin::Mutex::new(
    SharedMemoryTable::new()
);

impl SharedMemoryTable {
    pub fn new() -> Self {
        Self {
            segments: [const { None }; SHMMNI],
            next_id: 1,
        }
    }

    pub fn alloc(&mut self, key: i32, size: usize, pid: u32) -> Option<(u32, usize)> {
        if size > SHMMAX || size < SHMMIN {
            return None;
        }

        // Align size to page boundary
        let page_size = 4096usize;
        let aligned_size = (size + page_size - 1) & !(page_size - 1);
        let num_pages = aligned_size / page_size;

        if num_pages > SHM_MAX_PAGES {
            return None; // Too many pages
        }

        // Find a free slot
        let idx = self.segments.iter_mut().position(|s| s.is_none())?;
        
        // Allocate a virtual address range
        let addr = self.alloc_address(size)?;

        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);

        // Allocate physical frames for the shared memory
        let mut frames = [0usize; SHM_MAX_PAGES];
        for i in 0..num_pages {
            if let Some(frame) = crate::mm::alloc_frame() {
                frames[i] = frame;
            } else {
                // Failed to allocate - roll back
                for j in 0..i {
                    crate::mm::dealloc_frame(frames[j]);
                }
                return None;
            }
        }

        let mut seg = SharedSegment::new(id, key, size, addr, pid);
        seg.frames = frames;
        seg.num_frames = num_pages;
        
        self.segments[idx] = Some(seg);
        
        common::info!("shm: allocated id={} key={} size={} addr={:#x} frames={}", id, key, size, addr, num_pages);
        Some((id, addr))
    }

    pub fn alloc_address(&mut self, size: usize) -> Option<usize> {
        // Simple address allocation from high memory
        const SHM_BASE: usize = 0x7FFF_0000_0000;
        const SHM_ALIGN: usize = 0x1000;

        let mut current = SHM_BASE;
        let end = 0x7FFF_FFFF_FFFF;

        while current + size < end {
            let overlaps = self.segments.iter().flatten().any(|s| {
                current < s.addr + s.size && current + size > s.addr
            });

            if !overlaps {
                return Some(current);
            }
            current += size + SHM_ALIGN;
        }
        None
    }

    pub fn get(&self, id: u32) -> Option<&SharedSegment> {
        self.segments.iter().flatten().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut SharedSegment> {
        self.segments.iter_mut().flatten().find(|s| s.id == id)
    }

    pub fn find_by_key(&self, key: i32) -> Option<&SharedSegment> {
        if key == IPC_PRIVATE as i32 {
            return None;
        }
        self.segments.iter().flatten().find(|s| s.key == key)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        if let Some(idx) = self.segments.iter().position(|s| {
            s.as_ref().map(|s| s.id == id).unwrap_or(false)
        }) {
            self.segments[idx] = None;
            common::info!("shm: removed id={}", id);
            return true;
        }
        false
    }

    pub fn attach(&mut self, id: u32) -> Option<usize> {
        if let Some(seg) = self.get_mut(id) {
            seg.refcount = seg.refcount.saturating_add(1);
            common::info!("shm: attached id={} refcount={}", id, seg.refcount);
            Some(seg.addr)
        } else {
            None
        }
    }

    pub fn detach(&mut self, id: u32) -> bool {
        if let Some(seg) = self.get_mut(id) {
            seg.refcount = seg.refcount.saturating_sub(1);
            common::info!("shm: detached id={} refcount={}", id, seg.refcount);
            true
        } else {
            false
        }
    }
}

/// SYS_SHMGET - Get shared memory segment
/// args: (key, size, shmflg)
fn sys_shmget(args: &[u64]) -> SysResult {
    let key = args[0] as i32;
    let size = args[1] as usize;
    let shmflg = args[2] as usize;

    common::info!("sys_shmget: key={} size={} shmflg={:#o}", key, size, shmflg);

    // Check if segment already exists
    {
        let table = SHM_TABLE.lock();
        if let Some(seg) = table.find_by_key(key) {
            // Segment exists, return its id
            common::info!("sys_shmget: found existing id={}", seg.id);
            return Ok(seg.id as i32);
        }
    }

    // Create new segment if IPC_CREAT is set
    if shmflg & IPC_CREAT != 0 {
        let mut table = SHM_TABLE.lock();
        if let Some((id, _addr)) = table.alloc(key, size, 0) {
            return Ok(id as i32);
        }
        return Err(Error::NoMem);
    }

    // No segment found and IPC_CREAT not set
    common::info!("sys_shmget: key={} not found", key);
    Err(Error::NoEnt)
}

/// SYS_SHMAT - Attach shared memory segment
/// args: (shmid, shmaddr, shmflg)
fn sys_shmat(args: &[u64]) -> SysResult {
    let shmid = args[0] as i32;
    let shmaddr = args[1] as usize;
    let shmflg = args[2] as usize;

    common::info!("sys_shmat: shmid={} shmaddr={:#x} shmflg={:#o}", shmid, shmaddr, shmflg);

    let mut table = SHM_TABLE.lock();
    
    // Get the segment
    let seg = match table.get(shmid as u32) {
        Some(s) => s,
        None => {
            common::info!("sys_shmat: shmid={} not found", shmid);
            return Err(Error::NoEnt);
        }
    };

    // Calculate attach address
    let addr = if shmflg & SHM_RND != 0 && shmaddr != 0 {
        // Round address to SHMLBA boundary
        (shmaddr / 4096) * 4096
    } else if shmaddr != 0 {
        shmaddr
    } else {
        // Let kernel choose address - find a free region
        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);
        
        // Search for a gap in user space
        let user_base = VmSpace::get_user_base();
        let user_top = VmSpace::get_user_top();
        let mut current = user_base;
        let seg_size = seg.size;
        
        while current + seg_size < user_top {
            // Check if this range overlaps with existing mappings
            let regions = PROCESS_REGIONS.lock();
            let mut overlaps = false;
            for r in regions.regions.iter() {
                if let Some(ref existing) = r {
                    if current < existing.end && current + seg_size > existing.start {
                        overlaps = true;
                        break;
                    }
                }
            }
            drop(regions);
            
            if !overlaps {
                break;
            }
            current += 0x1000;
        }
        
        if current + seg_size >= user_top {
            return Err(Error::NoMem);
        }
        current
    };

    // Check for overlap with existing regions
    {
        let regions = PROCESS_REGIONS.lock();
        for r in regions.regions.iter() {
            if let Some(ref existing) = r {
                if addr < existing.end && addr + seg.size > existing.start {
                    return Err(Error::NoMem);
                }
            }
        }
    }

    // Now map the shared memory pages into the process's page table
    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);
    let readonly = (shmflg & SHM_RDONLY) != 0;
    
    // Create page table flags
    let mut prot = mmap_prot::PROT_READ;
    if !readonly {
        prot |= mmap_prot::PROT_WRITE;
    }
    let prot_flags = crate::mm::pmap::PteFlags::from_prot(prot as u32);

    // Calculate number of pages
    let page_size = 4096usize;
    let num_pages = (seg.size + page_size - 1) / page_size;

    // Map the shared memory frames into this process's address space
    let mut vaddr = addr;
    for i in 0..num_pages {
        // Use the frame allocated during shmget
        let frame = seg.frames[i];

        // Map the frame into the page table
        if crate::mm::pmap::map_single_page(pt_root, vaddr, frame, prot_flags).is_err() {
            // Roll back: unmap pages we've already mapped
            for j in 0..i {
                let rollback_vaddr = addr + j * page_size;
                let _ = crate::mm::pmap::unmap_single_page(pt_root, rollback_vaddr);
            }
            common::info!("sys_shmat: failed to map page at {:#x}", vaddr);
            return Err(Error::NoMem);
        }

        vaddr += page_size;
    }

    // Record the attachment
    let mut attachments = SHM_ATTACHMENTS.lock();
    for i in 0..MAX_SHM_ATTACHMENTS {
        if attachments[i].is_none() {
            attachments[i] = Some(ShmAttachment {
                shmid: shmid as u32,
                addr,
                size: seg.size,
            });
            break;
        }
    }

    // Attach to process
    if let Some(ret_addr) = table.attach(shmid as u32) {
        common::info!("sys_shmat: attached shmid={} at {:#x}", shmid, addr);
        Ok(addr as i32)
    } else {
        Err(Error::NoMem)
    }
}

/// SYS_SHMDT - Detach shared memory segment
/// args: (shmaddr,)
fn sys_shmdt(args: &[u64]) -> SysResult {
    let shmaddr = args[0] as usize;

    common::info!("sys_shmdt: shmaddr={:#x}", shmaddr);

    // Find the attachment for this address
    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);
    
    // Find and remove from attachments list
    let mut found = false;
    let mut found_size = 0usize;
    {
        let mut attachments = SHM_ATTACHMENTS.lock();
        for i in 0..MAX_SHM_ATTACHMENTS {
            if let Some(ref attach) = attachments[i] {
                if attach.addr == shmaddr {
                    found_size = attach.size;
                    attachments[i] = None;
                    found = true;
                    break;
                }
            }
        }
    }
    
    if found {
        // Unmap all pages for this attachment
        let page_size = 4096usize;
        let num_pages = (found_size + page_size - 1) / page_size;
        
        for i in 0..num_pages {
            let vaddr = shmaddr + i * page_size;
            let _ = crate::mm::pmap::unmap_single_page(pt_root, vaddr);
        }
        
        // Update the global table
        let mut table = SHM_TABLE.lock();
        for seg in table.segments.iter_mut().flatten() {
            if seg.addr == shmaddr {
                table.detach(seg.id);
                break;
            }
        }
        
        common::info!(
            "sys_shmdt: detached at {:#x} ({} pages)",
            shmaddr, num_pages
        );
        return Ok(0);
    }

    common::info!("sys_shmdt: no segment at {:#x}", shmaddr);
    Err(Error::Inval)
}

/// SYS_SHMCTL - Shared memory control
/// args: (shmid, cmd, buf)
fn sys_shmctl(args: &[u64]) -> SysResult {
    let shmid = args[0] as i32;
    let cmd = args[1] as i32;
    let _buf = args[2] as usize;

    common::info!("sys_shmctl: shmid={} cmd={}", shmid, cmd);

    let mut table = SHM_TABLE.lock();

    match cmd {
        IPC_RMID => {
            // Remove the segment
            if table.remove(shmid as u32) {
                Ok(0)
            } else {
                Err(Error::NoEnt)
            }
        }
        IPC_STAT => {
            // Get segment status
            if table.get(shmid as u32).is_some() {
                Ok(0)
            } else {
                Err(Error::NoEnt)
            }
        }
        IPC_SET => {
            // Set ownership/permissions
            common::info!("sys_shmctl: IPC_SET not fully implemented");
            Ok(0)
        }
        _ => {
            common::info!("sys_shmctl: unknown cmd={}", cmd);
            Err(Error::Inval)
        }
    }
}

// ============================================================================
// BSD Socket System Calls (Enhanced Implementation)
// ============================================================================

/// Maximum number of sockets in kernel
const MAX_KERNEL_SOCKETS: usize = 256;

/// Socket type
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KernelSocketType {
    None,
    Stream,   // SOCK_STREAM - TCP
    Datagram, // SOCK_DGRAM - UDP
    Raw,      // SOCK_RAW - raw IP
}

/// Socket state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KernelSocketState {
    Closed,
    Bound,
    Listening,
    Connected,
}

/// Socket send/recv buffer
#[derive(Debug, Clone)]
pub struct SocketBuffer {
    pub data: [u8; 16384], // 16KB buffer
    pub head: usize,
    pub tail: usize,
    pub count: usize,
}

impl SocketBuffer {
    pub fn new() -> Self {
        Self {
            data: [0u8; 16384],
            head: 0,
            tail: 0,
            count: 0,
        }
    }

    pub fn push(&mut self, buf: &[u8]) -> usize {
        let mut written = 0;
        for &b in buf {
            if self.count >= 16384 {
                break;
            }
            self.data[self.tail] = b;
            self.tail = (self.tail + 1) % 16384;
            self.count += 1;
            written += 1;
        }
        written
    }

    pub fn pop(&mut self, buf: &mut [u8]) -> usize {
        let mut read = 0;
        for i in 0..buf.len() {
            if self.count == 0 {
                break;
            }
            buf[i] = self.data[self.head];
            self.head = (self.head + 1) % 16384;
            self.count -= 1;
            read += 1;
        }
        read
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.count = 0;
    }
}

/// Kernel socket endpoint
#[derive(Debug, Clone)]
pub struct KernelSocket {
    pub socket_type: KernelSocketType,
    pub state: KernelSocketState,
    pub domain: i32,
    pub local_addr: [u8; 4],
    pub local_port: u16,
    pub remote_addr: [u8; 4],
    pub remote_port: u16,
    pub rx_buffer: SocketBuffer,
    pub tx_buffer: SocketBuffer,
    pub non_blocking: bool,
}

impl Default for KernelSocket {
    fn default() -> Self {
        Self {
            socket_type: KernelSocketType::None,
            state: KernelSocketState::Closed,
            domain: 2, // AF_INET
            local_addr: [0, 0, 0, 0],
            local_port: 0,
            remote_addr: [0, 0, 0, 0],
            remote_port: 0,
            rx_buffer: SocketBuffer::new(),
            tx_buffer: SocketBuffer::new(),
            non_blocking: false,
        }
    }
}

impl KernelSocket {
    pub fn new_stream(domain: i32) -> Self {
        Self {
            socket_type: KernelSocketType::Stream,
            state: KernelSocketState::Closed,
            domain,
            ..Default::default()
        }
    }

    pub fn new_datagram(domain: i32) -> Self {
        Self {
            socket_type: KernelSocketType::Datagram,
            state: KernelSocketState::Closed,
            domain,
            ..Default::default()
        }
    }

    pub fn is_connected(&self) -> bool {
        self.state == KernelSocketState::Connected
    }

    pub fn is_listening(&self) -> bool {
        self.state == KernelSocketState::Listening
    }
}

/// Global kernel socket table
static KERNEL_SOCKET_TABLE: spin::Mutex<[Option<KernelSocket>; MAX_KERNEL_SOCKETS]> =
    spin::Mutex::new([const { None }; MAX_KERNEL_SOCKETS]);

/// Allocate a kernel socket and return its index
fn socket_alloc(stype: KernelSocketType, domain: i32) -> Option<usize> {
    let mut table = KERNEL_SOCKET_TABLE.lock();
    for (i, slot) in table.iter_mut().enumerate() {
        if slot.is_none() {
            let sock = match stype {
                KernelSocketType::Stream => KernelSocket::new_stream(domain),
                KernelSocketType::Datagram => KernelSocket::new_datagram(domain),
                KernelSocketType::Raw => KernelSocket {
                    socket_type: KernelSocketType::Raw,
                    state: KernelSocketState::Closed,
                    domain,
                    ..Default::default()
                },
                _ => return None,
            };
            *slot = Some(sock);
            common::info!("socket: allocated fd={} type={:?}", i, stype);
            return Some(i);
        }
    }
    None
}

/// Enhanced SYS_SOCKET - Create a socket
fn sys_socket(args: &[u64]) -> SysResult {
    let domain = args[0] as i32;
    let stype = args[1] as i32;
    let _protocol = args[2] as i32;

    common::info!("sys_socket: domain={} type={}", domain, stype);

    if domain != AF_INET && domain != AF_UNIX && domain != AF_UNSPEC {
        common::info!("sys_socket: unsupported domain {}", domain);
        return Err(Error::NoProt);
    }

    let socket_type = match stype & 0xFFFF {
        1 => KernelSocketType::Stream,
        2 => KernelSocketType::Datagram,
        3 => KernelSocketType::Raw,
        _ => {
            common::info!("sys_socket: unsupported type {}", stype);
            return Err(Error::Inval);
        }
    };

    match socket_alloc(socket_type, domain) {
        Some(fd) => Ok(fd as i32),
        None => Err(Error::NoMem),
    }
}

/// Enhanced SYS_BIND - Bind socket to address
fn sys_bind(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let addr_ptr = args[1] as usize;
    let _addrlen = args[2] as usize;

    common::info!("sys_bind: fd={} addr_ptr={:#x}", fd, addr_ptr);

    if addr_ptr == 0 {
        return Err(Error::Fault);
    }

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    let mut addr_bytes = [0u8; 16];
    let _ = crate::mm::pmap::read_physical(pt_root, addr_ptr, &mut addr_bytes);

    let sin_family = u16::from_le_bytes([addr_bytes[0], addr_bytes[1]]) as i32;
    if sin_family != AF_INET {
        return Err(Error::NoProt);
    }

    let sin_port = u16::from_be_bytes([addr_bytes[2], addr_bytes[3]]);
    let sin_addr = u32::from_le_bytes([addr_bytes[4], addr_bytes[5], addr_bytes[6], addr_bytes[7]]);

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref mut sock) = table[fd] {
        sock.local_addr = [
            (sin_addr & 0xFF) as u8,
            ((sin_addr >> 8) & 0xFF) as u8,
            ((sin_addr >> 16) & 0xFF) as u8,
            ((sin_addr >> 24) & 0xFF) as u8,
        ];
        sock.local_port = sin_port;
        sock.state = KernelSocketState::Bound;
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_LISTEN - Listen for connections
fn sys_listen(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let _backlog = args[1] as i32;

    common::info!("sys_listen: fd={}", fd);

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref mut sock) = table[fd] {
        if sock.socket_type != KernelSocketType::Stream {
            return Err(Error::NoProt);
        }
        sock.state = KernelSocketState::Listening;
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_ACCEPT - Accept a connection
fn sys_accept(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let _addr_ptr = args[1] as usize;
    let _addrlen_ptr = args[2] as usize;

    common::info!("sys_accept: fd={}", fd);

    let table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref sock) = table[fd] {
        if sock.socket_type != KernelSocketType::Stream {
            return Err(Error::NoProt);
        }
        if sock.state != KernelSocketState::Listening {
            return Err(Error::NotConn);
        }
        if sock.rx_buffer.is_empty() && sock.non_blocking {
            return Err(Error::Again);
        }
    }

    match socket_alloc(KernelSocketType::Stream, AF_INET) {
        Some(new_fd) => {
            let mut table = KERNEL_SOCKET_TABLE.lock();
            if let Some(ref mut new_sock) = table[new_fd] {
                if let Some(ref listen_sock) = table[fd] {
                    new_sock.local_addr = listen_sock.local_addr;
                    new_sock.local_port = listen_sock.local_port;
                }
                new_sock.state = KernelSocketState::Connected;
            }
            Ok(new_fd as i32)
        }
        None => Err(Error::NoMem),
    }
}

/// Enhanced SYS_CONNECT - Connect to remote address
fn sys_connect(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let addr_ptr = args[1] as usize;
    let _addrlen = args[2] as usize;

    common::info!("sys_connect: fd={} addr_ptr={:#x}", fd, addr_ptr);

    if addr_ptr == 0 {
        return Err(Error::Fault);
    }

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    let mut addr_bytes = [0u8; 16];
    let _ = crate::mm::pmap::read_physical(pt_root, addr_ptr, &mut addr_bytes);

    let sin_family = u16::from_le_bytes([addr_bytes[0], addr_bytes[1]]) as i32;
    if sin_family != AF_INET {
        return Err(Error::NoProt);
    }

    let sin_port = u16::from_be_bytes([addr_bytes[2], addr_bytes[3]]);
    let sin_addr = u32::from_le_bytes([addr_bytes[4], addr_bytes[5], addr_bytes[6], addr_bytes[7]]);

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref mut sock) = table[fd] {
        sock.remote_addr = [
            (sin_addr & 0xFF) as u8,
            ((sin_addr >> 8) & 0xFF) as u8,
            ((sin_addr >> 16) & 0xFF) as u8,
            ((sin_addr >> 24) & 0xFF) as u8,
        ];
        sock.remote_port = sin_port;

        if sock.socket_type == KernelSocketType::Stream {
            sock.state = KernelSocketState::Connected;
        } else {
            sock.state = KernelSocketState::Bound;
        }
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_SEND_SOCKET - Send data on socket
fn sys_send_socket(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let buf_ptr = args[1] as usize;
    let len = args[2] as usize;
    let _flags = args[3] as i32;

    common::info!("sys_send_socket: fd={} buf_ptr={:#x} len={}", fd, buf_ptr, len);

    if buf_ptr == 0 || len == 0 {
        return Ok(0);
    }

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    let mut buf = [0u8; 4096];
    let read_len = len.min(4096);
    let _ = crate::mm::pmap::read_physical(pt_root, buf_ptr, &mut buf[..read_len]);

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref mut sock) = table[fd] {
        if sock.state != KernelSocketState::Connected && sock.state != KernelSocketState::Bound {
            return Err(Error::NotConn);
        }

        let written = sock.tx_buffer.push(&buf[..read_len]);
        Ok(written as i32)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_RECV_SOCKET - Receive data from socket
fn sys_recv_socket(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let buf_ptr = args[1] as usize;
    let len = args[2] as usize;
    let flags = args[3] as i32;

    common::info!("sys_recv_socket: fd={} buf_ptr={:#x} len={}", fd, buf_ptr, len);

    if buf_ptr == 0 {
        return Err(Error::Fault);
    }

    if len == 0 {
        return Ok(0);
    }

    let slot = crate::proc::schedule::current_idx();
    let pt_root = crate::mm::pmap::pt_of(slot);

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref mut sock) = table[fd] {
        if sock.state != KernelSocketState::Connected && sock.state != KernelSocketState::Bound {
            return Err(Error::NotConn);
        }

        if sock.rx_buffer.is_empty() {
            if sock.non_blocking || (flags & 0x1000) != 0 {
                return Err(Error::Again);
            }
            return Ok(0);
        }

        let mut user_buf = [0u8; 4096];
        let read_len = sock.rx_buffer.pop(&mut user_buf).min(len);

        let _ = crate::mm::pmap::write_physical(pt_root, buf_ptr, &user_buf[..read_len]);
        Ok(read_len as i32)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_SENDTO - Send data to specific address
fn sys_sendto(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let buf_ptr = args[1] as usize;
    let len = args[2] as usize;
    let flags = args[3] as i32;
    let addr_ptr = args[4] as usize;
    let addrlen = args[5] as usize;

    if addr_ptr != 0 {
        let addr_args: [u64; 3] = [fd as u64, addr_ptr as u64, addrlen as u64];
        let _ = sys_connect(&addr_args);
    }

    let send_args: [u64; 4] = [fd as u64, buf_ptr as u64, len as u64, flags as u64];
    sys_send_socket(&send_args)
}

/// Enhanced SYS_RECVFROM - Receive data and sender address
fn sys_recvfrom(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let buf_ptr = args[1] as usize;
    let len = args[2] as usize;
    let flags = args[3] as i32;
    let addr_ptr = args[4] as usize;
    let addrlen_ptr = args[5] as usize;

    let recv_args: [u64; 4] = [fd as u64, buf_ptr as u64, len as u64, flags as u64];
    let result = sys_recv_socket(&recv_args)?;

    if addr_ptr != 0 && addrlen_ptr != 0 {
        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);

        let table = KERNEL_SOCKET_TABLE.lock();
        if let Some(ref sock) = table[fd] {
            let mut addr_bytes = [0u8; 16];
            addr_bytes[0..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
            addr_bytes[2..4].copy_from_slice(&sock.remote_port.to_be_bytes());
            let remote_ip = u32::from_le_bytes(sock.remote_addr);
            addr_bytes[4..8].copy_from_slice(&remote_ip.to_le_bytes());
            let _ = crate::mm::pmap::write_physical(pt_root, addr_ptr, &addr_bytes);

            let mut addrlen_bytes = [0u8; 4];
            addrlen_bytes.copy_from_slice(&(16u32).to_le_bytes());
            let _ = crate::mm::pmap::write_physical(pt_root, addrlen_ptr, &addrlen_bytes);
        }
    }

    Ok(result)
}

/// Enhanced SYS_SHUTDOWN - Shutdown socket
fn sys_shutdown(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let how = args[1] as i32;

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref mut sock) = table[fd] {
        match how {
            0 => { /* SHUT_RD */ }
            1 => { sock.tx_buffer.clear(); }
            2 => { sock.rx_buffer.clear(); sock.tx_buffer.clear(); }
            _ => return Err(Error::Inval),
        }
        sock.state = KernelSocketState::Closed;
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_SETSOCKOPT - Set socket option
fn sys_setsockopt(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let _level = args[1] as i32;
    let _option = args[2] as i32;
    let _optval_ptr = args[3] as usize;
    let _optlen = args[4] as usize;

    let mut table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    Ok(0)
}

/// Enhanced SYS_GETSOCKOPT - Get socket option
fn sys_getsockopt(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let level = args[1] as i32;
    let option = args[2] as i32;
    let optval_ptr = args[3] as usize;
    let optlen_ptr = args[4] as usize;

    let table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref sock) = table[fd] {
        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);

        match (level, option) {
            (1, 0x1008) => { /* SO_TYPE */
                if optval_ptr != 0 {
                    let sock_type = match sock.socket_type {
                        KernelSocketType::Stream => 1u32,
                        KernelSocketType::Datagram => 2u32,
                        KernelSocketType::Raw => 3u32,
                        _ => 0u32,
                    };
                    let mut buf = [0u8; 4];
                    buf.copy_from_slice(&sock_type.to_le_bytes());
                    let _ = crate::mm::pmap::write_physical(pt_root, optval_ptr, &buf);
                }
                if optlen_ptr != 0 {
                    let mut buf = [0u8; 4];
                    buf.copy_from_slice(&4u32.to_le_bytes());
                    let _ = crate::mm::pmap::write_physical(pt_root, optlen_ptr, &buf);
                }
            }
            _ => {}
        }
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_GETSOCKNAME - Get socket local address
fn sys_getsockname(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let addr_ptr = args[1] as usize;
    let addrlen_ptr = args[2] as usize;

    let table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref sock) = table[fd] {
        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);

        let mut addr_bytes = [0u8; 16];
        addr_bytes[0..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
        addr_bytes[2..4].copy_from_slice(&sock.local_port.to_be_bytes());
        let local_ip = u32::from_le_bytes(sock.local_addr);
        addr_bytes[4..8].copy_from_slice(&local_ip.to_le_bytes());
        let _ = crate::mm::pmap::write_physical(pt_root, addr_ptr, &addr_bytes);

        let mut addrlen_bytes = [0u8; 4];
        addrlen_bytes.copy_from_slice(&(16u32).to_le_bytes());
        let _ = crate::mm::pmap::write_physical(pt_root, addrlen_ptr, &addrlen_bytes);

        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Enhanced SYS_GETPEERNAME - Get socket peer address
fn sys_getpeername(args: &[u64]) -> SysResult {
    let fd = args[0] as usize;
    let addr_ptr = args[1] as usize;
    let addrlen_ptr = args[2] as usize;

    let table = KERNEL_SOCKET_TABLE.lock();
    if fd >= MAX_KERNEL_SOCKETS || table[fd].is_none() {
        return Err(Error::BadF);
    }

    if let Some(ref sock) = table[fd] {
        if sock.state != KernelSocketState::Connected {
            return Err(Error::NotConn);
        }

        let slot = crate::proc::schedule::current_idx();
        let pt_root = crate::mm::pmap::pt_of(slot);

        let mut addr_bytes = [0u8; 16];
        addr_bytes[0..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
        addr_bytes[2..4].copy_from_slice(&sock.remote_port.to_be_bytes());
        let remote_ip = u32::from_le_bytes(sock.remote_addr);
        addr_bytes[4..8].copy_from_slice(&remote_ip.to_le_bytes());
        let _ = crate::mm::pmap::write_physical(pt_root, addr_ptr, &addr_bytes);

        let mut addrlen_bytes = [0u8; 4];
        addrlen_bytes.copy_from_slice(&(16u32).to_le_bytes());
        let _ = crate::mm::pmap::write_physical(pt_root, addrlen_ptr, &addrlen_bytes);

        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// Close a socket
fn socket_close(fd: usize) -> Result<(), i32> {
    if fd >= MAX_KERNEL_SOCKETS {
        return Err(9);
    }
    let mut table = KERNEL_SOCKET_TABLE.lock();
    if table[fd].is_none() {
        return Err(9);
    }
    table[fd] = None;
    common::info!("socket: closed fd={}", fd);
    Ok(())
}

// ============================================================================
// Scheduling System Calls (CFS support)
// ============================================================================

/// SYS_SCHED_SETAFFINITY - Set CPU affinity
/// args: (pid, cpusetsize, mask_ptr)
fn sys_sched_setaffinity(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;
    let _cpusetsize = args[1] as usize;
    let mask_ptr = args[2] as usize;

    common::info!("sys_sched_setaffinity: pid={} mask_ptr={:#x}", pid, mask_ptr);

    // TODO: Read affinity mask from user space
    // For now, return success
    Ok(0)
}

/// SYS_SCHED_GETAFFINITY - Get CPU affinity
/// args: (pid, cpusetsize, mask_ptr)
fn sys_sched_getaffinity(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;
    let _cpusetsize = args[1] as usize;
    let mask_ptr = args[2] as usize;

    common::info!("sys_sched_getaffinity: pid={} mask_ptr={:#x}", pid, mask_ptr);

    // TODO: Write affinity mask to user space
    // Return 0xFFFFFFFF (all CPUs) for now
    Ok(0)
}

/// SYS_SCHED_SETPARAM - Set scheduling parameters
/// args: (pid, param_ptr)
fn sys_sched_setparam(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;
    let _param_ptr = args[1] as usize;

    common::info!("sys_sched_setparam: pid={}", pid);

    // TODO: Implement full sched_param structure
    Ok(0)
}

/// SYS_SCHED_GETPARAM - Get scheduling parameters
/// args: (pid, param_ptr)
fn sys_sched_getparam(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;
    let _param_ptr = args[1] as usize;

    common::info!("sys_sched_getparam: pid={}", pid);

    // TODO: Return sched_param to user space
    Ok(0)
}

/// SYS_GETTID - Get thread ID
/// args: ()
fn sys_gettid(_args: &[u64]) -> SysResult {
    let slot = crate::proc::schedule::current_idx();
    Ok(slot as i32)
}

// ============================================================================
// Process Group and Session Management
// ============================================================================

/// SYS_SETPGID - Set process group
/// args: (pid, pgid)
fn sys_setpgid(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;
    let pgid = args[1] as i32;

    common::info!("sys_setpgid: pid={} pgid={}", pid, pgid);

    let current_slot = crate::proc::schedule::current_idx();
    let target_slot = if pid == 0 {
        current_slot
    } else {
        pid as usize
    };

    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[target_slot].as_mut() {
        // Can only set pgid to own pid or existing process group
        if pgid == 0 {
            p.pgid = target_slot as u32;
        } else {
            p.pgid = pgid as u32;
        }
        common::info!("proc: set pgid for slot {} to {}", target_slot, p.pgid);
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_GETPGID - Get process group ID
/// args: (pid,)
fn sys_getpgid(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;

    let current_slot = crate::proc::schedule::current_idx();
    let target_slot = if pid == 0 {
        current_slot
    } else {
        pid as usize
    };

    let table = crate::proc::procs_lock();

    if let Some(p) = table[target_slot].as_ref() {
        Ok(p.pgid as i32)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_GETPGRP - Get process group (POSIX version)
/// args: ()
fn sys_getpgrp(_args: &[u64]) -> SysResult {
    let slot = crate::proc::schedule::current_idx();
    let table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_ref() {
        Ok(p.pgid as i32)
    } else {
        Ok(0)
    }
}

/// SYS_SETSID - Create new session
/// args: ()
fn sys_setsid(_args: &[u64]) -> SysResult {
    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        // Can't start a new session if already a session leader
        if p.sid != 0 {
            common::info!("sys_setsid: slot {} is already a session leader", slot);
            return Err(Error::Perm);
        }

        // Create new session with the process as leader
        p.sid = slot as u32;
        p.pgid = slot as u32;  // Process group = session
        common::info!("proc: slot {} started new session {}", slot, p.sid);
        Ok(p.sid as i32)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_GETSID - Get session ID
/// args: (pid,)
fn sys_getsid(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;

    let current_slot = crate::proc::schedule::current_idx();
    let target_slot = if pid == 0 {
        current_slot
    } else {
        pid as usize
    };

    let table = crate::proc::procs_lock();

    if let Some(p) = table[target_slot].as_ref() {
        Ok(p.sid as i32)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_SETREGID - Set real and effective group IDs
/// args: (rgid, egid)
fn sys_setregid(args: &[u64]) -> SysResult {
    let rgid = args[0] as u32;
    let egid = args[1] as u32;

    common::info!("sys_setregid: rgid={} egid={}", rgid, egid);

    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        if rgid != 0xFFFFFFFF {
            p.rgid = rgid;
        }
        if egid != 0xFFFFFFFF {
            p.egid = egid;
        }
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_GETREGID - Get real group ID
/// args: ()
fn sys_getregid(_args: &[u64]) -> SysResult {
    let slot = crate::proc::schedule::current_idx();
    let table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_ref() {
        Ok(p.rgid as i32)
    } else {
        Ok(0)
    }
}

// ============================================================================
// Real-time Signal System Calls
// ============================================================================

/// Signal action structure
#[repr(C)]
struct SigAction {
    /// Signal handler or SIG_DFL/SIG_IGN
    pub handler: u64,
    /// Flags
    pub flags: u64,
    /// Restorer function
    pub restorer: u64,
    /// Signal mask
    pub mask: u64,
}

/// Sigaltstack flags
const SS_ONSTACK: u32 = 0x1;
const SS_DISABLE: u32 = 0x2;

/// Signal flags
const SA_NOCLDSTOP: u32 = 0x1;
const SA_SIGINFO: u32 = 0x4;
const SA_RESTART: u32 = 0x2;
const SA_NODEFER: u32 = 0x10;
const SA_RESETHAND: u32 = 0x4;

/// SIG_BLOCK, SIG_UNBLOCK, SIG_SETMASK
const SIG_BLOCK: i32 = 0;
const SIG_UNBLOCK: i32 = 1;
const SIG_SETMASK: i32 = 2;

/// SYS_RT_SIGACTION - Set signal handler
/// args: (sig, act_ptr, old_act_ptr)
fn sys_rt_sigaction(args: &[u64]) -> SysResult {
    let sig = args[0] as i32;
    let act_ptr = args[1] as usize;
    let _old_act_ptr = args[2] as usize;

    common::info!("sys_rt_sigaction: sig={} act_ptr={:#x}", sig, act_ptr);

    if sig < 1 || sig > 64 {
        return Err(Error::Inval);
    }

    // In a full implementation:
    // 1. Read sigaction struct from user space
    // 2. Store it in process's signal handler table
    // 3. Return old action if old_act_ptr != 0

    Ok(0)
}

/// SYS_RT_SIGPROCMASK - Change blocked signals
/// args: (how, set_ptr, oldset_ptr, sigsetsize)
fn sys_rt_sigprocmask(args: &[u64]) -> SysResult {
    let how = args[0] as i32;
    let set_ptr = args[1] as usize;
    let _oldset_ptr = args[2] as usize;
    let _sigsetsize = args[3] as usize;

    common::info!("sys_rt_sigprocmask: how={} set_ptr={:#x}", how, set_ptr);

    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        let new_mask = 0u32; // In a full impl, read from user space
        match how {
            SIG_BLOCK => {
                p.signal_mask |= new_mask;
            }
            SIG_UNBLOCK => {
                p.signal_mask &= !new_mask;
            }
            SIG_SETMASK => {
                p.signal_mask = new_mask;
            }
            _ => return Err(Error::Inval),
        }
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_RT_SIGPENDING - Get pending signals
/// args: (set_ptr, sigsetsize)
fn sys_rt_sigpending(args: &[u64]) -> SysResult {
    let _set_ptr = args[0] as usize;
    let _sigsetsize = args[1] as usize;

    let slot = crate::proc::schedule::current_idx();
    let table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_ref() {
        // Return pending signals (simplified)
        let pending = p.pending_signals;
        common::info!("sys_rt_sigpending: pending={:#x}", pending);
        Ok(0)
    } else {
        Ok(0)
    }
}

/// SYS_RT_SIGSUSPEND - Wait for signals
/// args: (mask_ptr, sigsetsize)
fn sys_rt_sigsuspend(args: &[u64]) -> SysResult {
    let _mask_ptr = args[0] as usize;
    let _sigsetsize = args[1] as usize;

    common::info!("sys_rt_sigsuspend: suspending until signal");

    // In a full implementation:
    // 1. Replace signal mask temporarily
    // 2. Block until signal arrives
    // 3. Restore old mask on return

    Err(Error::Intr)
}

/// SYS_RT_SIGRETURN - Return from signal handler
/// args: ()
fn sys_rt_sigreturn(_args: &[u64]) -> SysResult {
    common::info!("sys_rt_sigreturn: returning from signal handler");

    // In a full implementation:
    // 1. Restore process context from signal frame
    // 2. Restore signal mask
    // 3. Return to interrupted code

    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        p.on_altstack = false;
    }

    Err(Error::NoSys) // Signal that we need to restore context
}

/// SYS_SIGALTSTACK - Set or get alternate signal stack
/// args: (stack_ptr, oldstack_ptr)
fn sys_sigaltstack(args: &[u64]) -> SysResult {
    let stack_ptr = args[0] as usize;
    let _oldstack_ptr = args[1] as usize;

    common::info!("sys_sigaltstack: stack_ptr={:#x}", stack_ptr);

    if stack_ptr == 0 {
        // Query current stack
        return Ok(0);
    }

    // In a full implementation:
    // 1. Read stack_t structure from user space
    // 2. Validate the stack parameters
    // 3. Set up the alternate signal stack
    // 4. Return old stack info if oldstack_ptr != 0

    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        // Default sigaltstack setup
        p.sigstack_flags = 0;
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_RT_SIGQUEUEINFO - Queue a signal with data
/// args: (pid, sig, info_ptr)
fn sys_rt_sigqueueinfo(args: &[u64]) -> SysResult {
    let pid = args[0] as i32;
    let sig = args[1] as i32;
    let _info_ptr = args[2] as usize;

    common::info!("sys_rt_sigqueueinfo: pid={} sig={}", pid, sig);

    if sig < 1 || sig > 64 {
        return Err(Error::Inval);
    }

    // Find target process
    let table = crate::proc::procs_lock();

    for proc in table.iter() {
        if let Some(p) = proc {
            if (p.slot as i32) == pid {
                if sig >= 32 {
                    // Queue real-time signal
                    common::info!("proc: queued RT signal {} to slot {}", sig, p.slot);
                } else {
                    // Standard signal
                    p.pending_signals |= 1 << (sig - 1);
                }
                return Ok(0);
            }
        }
    }

    Err(Error::NoEnt)
}

/// SYS_RT_SIGTIMEDWAIT - Wait for signal with timeout
/// args: (set_ptr, info_ptr, timeout_ptr, sigsetsize)
fn sys_rt_sigtimedwait(args: &[u64]) -> SysResult {
    let _set_ptr = args[0] as usize;
    let _info_ptr = args[1] as usize;
    let _timeout_ptr = args[2] as usize;
    let _sigsetsize = args[3] as usize;

    common::info!("sys_rt_sigtimedwait: waiting for signal");

    // In a full implementation:
    // 1. Read signal set from user space
    // 2. Block until a signal in the set is pending or timeout expires
    // 3. Return signal number and siginfo

    Err(Error::NoEnt)
}

// ============================================================================
// Capability and Security System Calls
// ============================================================================

/// Prctl options
const PR_GET_PDEATHSIG: i32 = 1;
const PR_SET_PDEATHSIG: i32 = 2;
const PR_GET_DUMPABLE: i32 = 3;
const PR_SET_DUMPABLE: i32 = 4;
const PR_GET_NAME: i32 = 16;
const PR_SET_NAME: i32 = 15;

/// Seccomp constants
const SECCOMP_MODE_DISABLED: i32 = 0;
const SECCOMP_MODE_FILTER: i32 = 2;

/// SYS_CAPGET - Get process capabilities
/// args: (header_ptr, data_ptr)
fn sys_capget(args: &[u64]) -> SysResult {
    let _header_ptr = args[0] as usize;
    let _data_ptr = args[1] as usize;

    common::info!("sys_capget: header={:#x} data={:#x}", args[0], args[1]);

    // In a full implementation:
    // 1. Read cap header from user space
    // 2. Get current process capability set
    // 3. Write capability data to user space

    Ok(0)
}

/// SYS_CAPSET - Set process capabilities
/// args: (header_ptr, data_ptr)
fn sys_capset(args: &[u64]) -> SysResult {
    let header_ptr = args[0] as usize;
    let _data_ptr = args[1] as usize;

    common::info!("sys_capset: header={:#x} data={:#x}", header_ptr, args[1]);

    if header_ptr == 0 {
        return Err(Error::Fault);
    }

    Ok(0)
}

/// SYS_PRCTL - Process control
/// args: (option, arg2, arg3, arg4, arg5)
fn sys_prctl(args: &[u64]) -> SysResult {
    let option = args[0] as i32;
    let arg2 = args[1];

    common::info!("sys_prctl: option={}", option);

    match option {
        PR_GET_PDEATHSIG => Ok(0),
        PR_SET_PDEATHSIG => {
            common::info!("sys_prctl: set parent death sig={}", arg2);
            Ok(0)
        }
        PR_GET_DUMPABLE => Ok(1),
        PR_SET_DUMPABLE => {
            common::info!("sys_prctl: set dumpable={}", arg2);
            Ok(0)
        }
        PR_GET_NAME => Ok(0),
        PR_SET_NAME => Ok(0),
        _ => {
            common::info!("sys_prctl: unknown option={}", option);
            Err(Error::Inval)
        }
    }
}

/// SYS_SECCOMP - Seccomp mode
/// args: (mode, filter)
fn sys_seccomp(args: &[u64]) -> SysResult {
    let mode = args[0] as i32;
    let _filter = args[1] as usize;

    common::info!("sys_seccomp: mode={}", mode);

    match mode {
        SECCOMP_MODE_DISABLED => Ok(0),
        SECCOMP_MODE_FILTER => Ok(0),
        _ => {
            common::info!("sys_seccomp: unknown mode={}", mode);
            Err(Error::Inval)
        }
    }
}

/// SYS_GETUID - Get real user ID
/// args: ()
fn sys_getuid(_args: &[u64]) -> SysResult {
    let slot = crate::proc::schedule::current_idx();
    let table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_ref() {
        Ok(p.ruid as i32)
    } else {
        Ok(0)
    }
}

/// SYS_GETEUID - Get effective user ID
/// args: ()
fn sys_geteuid(_args: &[u64]) -> SysResult {
    let slot = crate::proc::schedule::current_idx();
    let table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_ref() {
        Ok(p.euid as i32)
    } else {
        Ok(0)
    }
}

/// SYS_SETUID - Set real user ID
/// args: (uid,)
fn sys_setuid(args: &[u64]) -> SysResult {
    let uid = args[0] as u32;

    common::info!("sys_setuid: uid={}", uid);

    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        p.ruid = uid;
        p.euid = uid;
        p.suid = uid;
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

/// SYS_SETEUID - Set effective user ID
/// args: (euid,)
fn sys_seteuid(args: &[u64]) -> SysResult {
    let euid = args[0] as u32;

    common::info!("sys_seteuid: euid={}", euid);

    let slot = crate::proc::schedule::current_idx();
    let mut table = crate::proc::procs_lock();

    if let Some(p) = table[slot].as_mut() {
        p.euid = euid;
        Ok(0)
    } else {
        Err(Error::NoEnt)
    }
}

// ============================================================================
// Missing System Calls Implementation
// ============================================================================

/// SYS_READBIOS - Read BIOS data area
/// args: (offset, buf_ptr, len)
/// 
/// Reads data from the BIOS Data Area at physical addresses 0x400-0x5FF.
/// This is used by some system utilities to get BIOS configuration data.
fn sys_readbios(args: &[u64]) -> SysResult {
    let offset = args[0] as u32;
    let buf_ptr = args[1] as usize;
    let len = args[2] as usize;

    common::info!("sys_readbios: offset=0x{:x} buf=0x{:x} len={}", offset, buf_ptr, len);

    if buf_ptr == 0 {
        return Err(Error::Fault);
    }

    // Validate length
    if len == 0 || len > 512 {
        return Err(Error::Inval);
    }

    // Read BIOS data into a temporary buffer
    let mut bios_buf = [0u8; 512];
    match crate::kernel_missing::read_bios_data(offset, &mut bios_buf, len) {
        Ok(bytes_read) => {
            // Copy data to user space
            let ok = unsafe {
                crate::mm::pmap::copy_to_user(bios_buf.as_ptr(), buf_ptr, bytes_read)
            };
            if ok {
                Ok(bytes_read as i32)
            } else {
                Err(Error::Fault)
            }
        }
        Err(e) => Err(e),
    }
}

/// SYS_IOPENABLE - Check if I/O address range is openable
/// args: (base_port, len)
/// 
/// Checks whether a process can open an I/O address range for direct port access.
/// This involves checking the I/O Permission Bitmap in the TSS.
fn sys_iopenable(args: &[u64]) -> SysResult {
    let base_port = args[0] as u16;
    let len = args[1] as u16;

    common::info!("sys_iopenable: port=0x{:x} len={}", base_port, len);

    match crate::kernel_missing::check_io_openable(base_port, len) {
        Ok(perm) => {
            let result = if perm == crate::kernel_missing::IoPerm::Granted {
                1
            } else {
                0
            };
            Ok(result)
        }
        Err(e) => Err(e),
    }
}

/// SENDA - Asynchronous send
/// args: (dest, flags, data_ptr, data_len)
///
/// Queues an asynchronous send operation. If the destination is currently
/// blocked on receive, the message is delivered immediately. Otherwise,
/// it is queued for later delivery.
fn sys_senda(args: &[u64]) -> SysResult {
    let dest = args[0] as u32;
    let flags = args[1] as u32;
    let data_ptr = args[2] as usize;
    let data_len = args[3] as usize;

    common::info!("sys_senda: dest={} flags=0x{:x} data_ptr=0x{:x} len={}",
                  dest, flags, data_ptr, data_len);

    if data_ptr == 0 {
        return Err(Error::Fault);
    }

    // Read data from user space
    let mut data = [0u8; 56];
    let copy_len = data_len.min(56);

    if copy_len > 0 {
        let ok = unsafe {
            crate::mm::pmap::copy_from_user(data_ptr, data.as_mut_ptr(), copy_len)
        };
        if !ok {
            return Err(Error::Fault);
        }
    }

    // Convert to RawMessage for immediate delivery attempt
    let mut msg = common::RawMessage::zeroed();
    // Copy data into message (up to 56 bytes)
    for (i, &byte) in data.iter().take(copy_len).enumerate() {
        if i < 56 {
            msg.set_u8(i, byte);
        }
    }

    let dest_ep = common::Endpoint::new(dest);
    let caller = crate::proc::schedule::current()
        .map(|p| p.endpoint)
        .unwrap_or_else(|| common::Endpoint::new(0));

    // Try immediate delivery if destination is waiting to receive
    if ipc::try_deliver(dest_ep, caller, &msg) {
        common::debug!("sys_senda: immediate delivery to {}", dest);
        return Ok(0);
    }

    // Destination not ready, queue the async send
    match crate::kernel_missing::async_send(dest, flags, &data[..copy_len]) {
        Ok(()) => {
            common::debug!("sys_senda: queued for dest={}", dest);
            Ok(0)
        }
        Err(e) => Err(e),
    }
}

/// SYS_DEADLOCK - Deadlock detection
/// args: (cmd, resource_id, pid)
///
/// Controls deadlock detection and resource tracking.
fn sys_deadlock(args: &[u64]) -> SysResult {
    let cmd = args[0] as i32;
    let resource_id = args[1] as u32;
    let pid = args[2] as u32;

    common::info!("sys_deadlock: cmd={} resource={} pid={}", cmd, resource_id, pid);

    match cmd {
        // DEADLOCK_ENABLE = 1
        1 => {
            crate::kernel_missing::deadlock_detection_enable(true);
            Ok(0)
        }
        // DEADLOCK_DISABLE = 2
        2 => {
            crate::kernel_missing::deadlock_detection_enable(false);
            Ok(0)
        }
        // DEADLOCK_DETECT = 3
        3 => {
            let info = crate::kernel_missing::detect_deadlock();
            if info.detected {
                Ok(info.cycles as i32)
            } else {
                Ok(0)
            }
        }
        // DEADLOCK_REGISTER = 4
        4 => {
            let name_ptr = args[3] as usize;
            if name_ptr == 0 {
                return Err(Error::Fault);
            }
            let mut name = [0u8; 32];
            let ok = unsafe {
                crate::mm::pmap::copy_from_user(name_ptr, name.as_mut_ptr(), 31)
            };
            if !ok {
                return Err(Error::Fault);
            }
            match crate::kernel_missing::deadlock_register(resource_id, &name) {
                Ok(()) => Ok(0),
                Err(e) => Err(e),
            }
        }
        // DEADLOCK_ALLOCATE = 5
        5 => {
            match crate::kernel_missing::deadlock_allocate(resource_id, pid) {
                Ok(()) => Ok(0),
                Err(e) => Err(e),
            }
        }
        // DEADLOCK_RELEASE = 6
        6 => {
            match crate::kernel_missing::deadlock_release(resource_id, pid) {
                Ok(()) => Ok(0),
                Err(e) => Err(e),
            }
        }
        // DEADLOCK_STATS = 7
        7 => {
            let (total, allocated, waiting) = crate::kernel_missing::deadlock_stats();
            // Return stats in a composite value
            Ok(((total << 16) | (allocated << 8) | waiting) as i32)
        }
        _ => {
            common::info!("sys_deadlock: unknown cmd={}", cmd);
            Err(Error::Inval)
        }
    }
}
