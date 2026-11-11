//! Process Manager (PM) - handles fork, exec, exit, signal, credentials.
//!
//! PM owns the authoritative process table that all servers consult.
//! On `PM_FORK` we allocate a new slot, copy the caller's credentials
//! and signal masks, and reply with the new endpoint. On `PM_EXEC` we
//! swap the slot's executable path and reset registers for the next
//! `libsys::sys_exec` syscall. Real Minix routes the actual mmap
//! work through VM; we just update the bookkeeping.

#![no_std]
#![no_main]

mod proc;
mod sigaction;
mod forkexit;
mod credentials;
mod time;
mod ipc;
mod exec;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

use crate::proc::{MProc, ProcFlags, get_mprocs_mut, find_by_endpoint_mut, count_active,
                  MP_MAGIC, NGROUPS_MAX};
use crate::ipc::{
    nice_to_priority, priority_to_quantum, DEFAULT_USER_TIME_SLICE,
    sched_init, sched_stop, sched_nice,
    tell_vfs_fork, tell_vfs_exit, tell_vfs_exec,
    tell_vm_fork, tell_vm_willexit, tell_vm_exit, tell_vm_clear,
};
use crate::time::{
    PTRACE_TRACEME, PTRACE_PEEKTEXT, PTRACE_PEEKDATA, PTRACE_PEEKUSER,
    PTRACE_POKETEXT, PTRACE_POKEDATA, PTRACE_POKEUSER,
    PTRACE_CONT, PTRACE_KILL, PTRACE_SINGLESTEP,
    PTRACE_GETREGS, PTRACE_SETREGS, PTRACE_GETFPREGS, PTRACE_SETFPREGS,
    PTRACE_ATTACH, PTRACE_DETACH, PTRACE_SYSCALL,
    TraceState, TraceInfo,
    do_ptrace as time_do_ptrace,
};

const PM_ENDPOINT: Endpoint = Endpoint::new(0x12);

/// Process state enum (for backward compatibility)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    /// Process is running
    Running = 0,
    /// Process is ready to run
    Ready = 1,
    /// Process is blocked/waiting
    Blocked = 2,
    /// Process has exited (zombie)
    Zombie = 3,
}

/// Legacy process table entry (for backward compatibility)
#[derive(Copy, Clone)]
pub struct PProc {
    pub pid: u32,
    pub parent: u32,
    pub state: u8,
    pub uid: u32,
    pub euid: u32,
    pub gid: u32,
    pub egid: u32,
    pub endpoint: Endpoint,
    pub pgrp: u32,
    pub sid: u32,
}

impl PProc {
    pub const fn empty() -> Self {
        Self {
            pid: 0,
            parent: 0,
            state: 0,
            uid: 0,
            euid: 0,
            gid: 0,
            egid: 0,
            endpoint: Endpoint::new(0),
            pgrp: 0,
            sid: 0,
        }
    }
}

/// Get mutable reference to process table.
pub fn get_procs_mut() -> &'static mut [MProc; proc::MAX_PROCS] {
    proc::get_mprocs_mut()
}

/// Get mutable reference to next PID counter.
pub fn get_next_pid_mut() -> &'static mut u32 {
    proc::get_next_pid_mut()
}

/// Initialize the process table with init process
fn init_process_table() {
    let procs = proc::get_mprocs_mut();
    if let Some(init) = procs.first_mut() {
        init.mp_endpoint = PM_ENDPOINT.0;
        init.mp_pid = 1;
        init.mp_parent = 0;
        init.mp_realuid = 0;
        init.mp_effuid = 0;
        init.mp_svuid = 0;
        init.mp_realgid = 0;
        init.mp_effgid = 0;
        init.mp_svgid = 0;
        init.mp_procgrp = 1;
        init.mp_sid = 1;  // Init is session leader
        init.mp_flags = ProcFlags::IN_USE | ProcFlags::PRIV_PROC;
        init.mp_magic = MP_MAGIC;
        init.mp_name[..5].copy_from_slice(b"init\0");

        common::info!(
            "pm: init process table - pid={} ep={:?} pgrp={}",
            init.mp_pid, init.mp_endpoint, init.mp_procgrp
        );
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("pm: process manager starting (endpoint {:?})", PM_ENDPOINT);
    init_process_table();
    info!("pm: process table initialized, {} slots available", proc::MAX_PROCS);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let reply = match call {
        // ─── Existing handlers (preserved) ────────────────────────────────
        callnr::PM_FORK => {
            let (err, r) = forkexit::do_fork(msg);
            if err == 0 { Some(r) } else { Some(r) }
        }
        callnr::PM_EXEC => {
            let (_err, r) = exec::do_exec(msg);
            Some(r)
        }
        callnr::PM_EXIT => {
            let (_err, r) = forkexit::do_exit(msg);
            Some(r)
        }
        callnr::PM_WAIT4 => {
            let (_err, r) = forkexit::do_wait4(msg);
            Some(r)
        }
        callnr::PM_KILL => {
            let (_err, r) = forkexit::do_kill(msg);
            Some(r)
        }
        callnr::PM_GETPID => {
            let (_err, r) = credentials::do_getpid(msg);
            Some(r)
        }
        callnr::PM_GETUID => {
            let (_err, r) = credentials::do_getuid(msg);
            Some(r)
        }
        callnr::PM_SETUID => {
            let (_err, r) = credentials::do_setuid(msg);
            Some(r)
        }
        callnr::PM_REBOOT => {
            let (_err, r) = time::do_reboot(msg);
            Some(r)
        }
        callnr::PM_SETSID => {
            let (_err, r) = credentials::do_setsid(msg);
            Some(r)
        }
        callnr::PM_GETRUSAGE => {
            let (_err, r) = time::do_getrusage(msg);
            Some(r)
        }

        // ─── Fork/Exit related ───────────────────────────────────────────
        callnr::PM_SRV_FORK => {
            let (_err, r) = forkexit::do_srv_fork(msg);
            Some(r)
        }
        callnr::PM_SRV_KILL => {
            let (_err, r) = forkexit::do_srv_kill(msg);
            Some(r)
        }
        callnr::PM_NEWEXEC => {
            let (_err, r) = exec::do_newexec(msg);
            Some(r)
        }
        callnr::PM_EXVRIFY => {
            let (_err, r) = exec::do_exvverify(msg);
            Some(r)
        }

        // ─── Credentials (uid/gid) ───────────────────────────────────────
        callnr::PM_MKNOD => {
            let (_err, r) = credentials::do_mknod(msg);
            Some(r)
        }
        callnr::PM_GETGID => {
            let (_err, r) = credentials::do_getgid(msg);
            Some(r)
        }
        callnr::PM_SETGID => {
            let (_err, r) = credentials::do_setgid(msg);
            Some(r)
        }
        callnr::PM_SETEUID => {
            let (_err, r) = credentials::do_seteuid(msg);
            Some(r)
        }
        callnr::PM_SETEGID => {
            let (_err, r) = credentials::do_setegid(msg);
            Some(r)
        }
        callnr::PM_GETPPID => {
            let (_err, r) = credentials::do_getppid(msg);
            Some(r)
        }
        callnr::PM_GETPGRP => {
            let (_err, r) = credentials::do_getpgrp(msg);
            Some(r)
        }
        callnr::PM_SETPGRP => {
            let (_err, r) = credentials::do_setpgrp(msg);
            Some(r)
        }
        callnr::PM_GETPGID => {
            let (_err, r) = credentials::do_getpgid(msg);
            Some(r)
        }
        callnr::PM_SETPGID => {
            let (_err, r) = credentials::do_setpgid(msg);
            Some(r)
        }
        callnr::PM_GETPRIORITY => {
            let (_err, r) = credentials::do_getpriority(msg);
            Some(r)
        }
        callnr::PM_SETPRIORITY => {
            let (_err, r) = credentials::do_setpriority(msg);
            Some(r)
        }
        callnr::PM_NICE => {
            let (_err, r) = credentials::do_nice(msg);
            Some(r)
        }
        callnr::PM_GETEPINFO => {
            let (_err, r) = credentials::do_getepinfo(msg);
            Some(r)
        }
        callnr::PM_GETEPINFO_PUB => {
            let (_err, r) = credentials::do_getepinfo_pub(msg);
            Some(r)
        }
        callnr::PM_GETPROCNR => {
            let (_err, r) = credentials::do_getprocnr(msg);
            Some(r)
        }
        callnr::PM_GETSYSINFO => {
            let (_err, r) = credentials::do_getsysinfo(msg);
            Some(r)
        }

        // ─── Signal handling ─────────────────────────────────────────────
        callnr::PM_SIGACTION => {
            let (_err, r) = sigaction::do_sigaction(msg);
            Some(r)
        }
        callnr::PM_SIGSUSPEND => {
            let (_err, r) = sigaction::do_sigsuspend(msg);
            Some(r)
        }
        callnr::PM_SIGPENDING => {
            let (_err, r) = sigaction::do_sigpending(msg);
            Some(r)
        }
        callnr::PM_SIGPROCMASK => {
            let (_err, r) = sigaction::do_sigprocmask(msg);
            Some(r)
        }
        callnr::PM_SIGRETURN => {
            let (_err, r) = sigaction::do_sigreturn(msg);
            Some(r)
        }

        // ─── Time / Timer ────────────────────────────────────────────────
        callnr::PM_GETTIMEOFDAY => {
            let (_err, r) = time::do_gettimeofday(msg);
            Some(r)
        }
        callnr::PM_SETTIMEOFDAY => {
            let (_err, r) = time::do_settimeofday(msg);
            Some(r)
        }
        callnr::PM_CLOCK_GETTIME => {
            let (_err, r) = time::do_clock_gettime(msg);
            Some(r)
        }
        callnr::PM_CLOCK_SETTIME => {
            let (_err, r) = time::do_clock_settime(msg);
            Some(r)
        }
        callnr::PM_CLOCK_GETRES => {
            let (_err, r) = time::do_clock_getres(msg);
            Some(r)
        }
        callnr::PM_ITIMER => {
            let (_err, r) = time::do_itimer(msg);
            Some(r)
        }
        callnr::PM_GETITIMER => {
            let (_err, r) = time::do_getitimer(msg);
            Some(r)
        }
        callnr::PM_SETITIMER => {
            let (_err, r) = time::do_setitimer(msg);
            Some(r)
        }

        // ─── Other ───────────────────────────────────────────────────────
        callnr::PM_PTRACE => {
            let (_err, r) = time_do_ptrace(msg);
            Some(r)
        }
        callnr::PM_SVRREBOOT => {
            let (_err, r) = time::do_svrreboot(msg);
            Some(r)
        }
        callnr::PM_PROCEVENT => {
            let (_err, r) = time::do_procevent(msg);
            Some(r)
        }

        // ─── Unknown ─────────────────────────────────────────────────────
        _ => {
            info!("pm: unknown call 0x{:x}", call);
            let mut reply = RawMessage::zeroed();
            reply.set_m_type(call);
            reply.set_u32(4, Error::NoSys.errno() as u32);
            Some(reply)
        }
    };
    reply
}
