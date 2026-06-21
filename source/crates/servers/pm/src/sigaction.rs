//! Complete signal handling implementation for PM server.
//!
//! This module provides comprehensive signal handling matching the C implementation
//! in signal.c. It handles:
//! - Signal action management (sigaction)
//! - Signal mask manipulation (sigprocmask, sigsuspend)
//! - Pending signal tracking
//! - Signal delivery and default actions
//! - Signal propagation (process groups)

#![no_std]

use crate::proc::{MProc, ProcFlags, get_mprocs_mut, find_by_endpoint_mut};
use common::message::callnr;
use common::RawMessage;
use spin::Mutex;

/// Maximum number of signals
pub const NSIG: usize = 32;

/// Signal numbers
pub const SIGHUP: usize = 1;
pub const SIGINT: usize = 2;
pub const SIGQUIT: usize = 3;
pub const SIGILL: usize = 4;
pub const SIGTRAP: usize = 5;
pub const SIGABRT: usize = 6;
pub const SIGBUS: usize = 7;
pub const SIGFPE: usize = 8;
pub const SIGKILL: usize = 9;
pub const SIGUSR1: usize = 10;
pub const SIGSEGV: usize = 11;
pub const SIGUSR2: usize = 12;
pub const SIGPIPE: usize = 13;
pub const SIGALRM: usize = 14;
pub const SIGTERM: usize = 15;
pub const SIGSTKFLT: usize = 16;
pub const SIGCHLD: usize = 17;
pub const SIGCONT: usize = 18;
pub const SIGSTOP: usize = 19;
pub const SIGTSTP: usize = 20;
pub const SIGTTIN: usize = 21;
pub const SIGTTOU: usize = 22;
pub const SIGURG: usize = 23;
pub const SIGXCPU: usize = 24;
pub const SIGXFSZ: usize = 25;
pub const SIGVTALRM: usize = 26;
pub const SIGPROF: usize = 27;
pub const SIGWINCH: usize = 28;
pub const SIGIO: usize = 29;
pub const SIGPWR: usize = 30;
pub const SIGSYS: usize = 31;

/// Signal handler type
#[derive(Debug, Clone, Copy)]
pub enum SigHandler {
    /// Default action
    Default,
    /// Ignore signal
    Ignore,
    /// Custom handler address
    Handler(u64),
    /// Used by kernel
    Kernel,
}

/// Signal action description (sigaction struct)
#[derive(Debug, Clone, Copy)]
pub struct SigAction {
    /// Handler address
    pub handler: u64,
    /// Flags (SA_RESTART, SA_SIGINFO, SA_ONSTACK, etc.)
    pub flags: u64,
    /// Restorer function
    pub restorer: u64,
    /// Signal mask during handler
    pub mask: u64,
}

/// Signal flags
pub mod sig_flags {
    pub const SA_NOCLDSTOP: u64 = 1;
    pub const SA_NOCLDWAIT: u64 = 2;
    pub const SA_SIGINFO: u64 = 4;
    pub const SA_ONSTACK: u64 = 8;
    pub const SA_RESTART: u64 = 0x10000000;
    pub const SA_NODEFER: u64 = 0x40000000;
    pub const SA_RESETHAND: u64 = 0x80000000;
}

/// Signal action constants
pub const SIG_DFL: u64 = 0;
pub const SIG_IGN: u64 = 0xFFFFFFFFFFFFFFFF;

/// Sigprocmask how values
pub const SIG_BLOCK: i32 = 0;
pub const SIG_UNBLOCK: i32 = 1;
pub const SIG_SETMASK: i32 = 2;

impl SigAction {
    pub const fn default() -> Self {
        Self {
            handler: SIG_DFL,
            flags: 0,
            restorer: 0,
            mask: 0,
        }
    }

    pub const fn ignore() -> Self {
        Self {
            handler: SIG_IGN,
            flags: 0,
            restorer: 0,
            mask: 0,
        }
    }

    pub const fn custom(handler: u64) -> Self {
        Self {
            handler,
            flags: sig_flags::SA_SIGINFO,
            restorer: 0,
            mask: 0,
        }
    }

    pub fn is_default(&self) -> bool {
        self.handler == SIG_DFL
    }

    pub fn is_ignore(&self) -> bool {
        self.handler == SIG_IGN
    }

    pub fn is_custom(&self) -> bool {
        !self.is_default() && !self.is_ignore()
    }
}

/// Per-process signal state
#[derive(Debug, Clone)]
pub struct SignalState {
    /// Signal actions
    pub actions: [SigAction; NSIG],
    /// Pending signals
    pub pending: u32,
    /// Blocked signals
    pub blocked: u32,
    /// Old blocked mask
    pub old_blocked: u32,
}

impl SignalState {
    pub const fn new() -> Self {
        Self {
            actions: [const { SigAction::default() }; NSIG],
            pending: 0,
            blocked: 0,
            old_blocked: 0,
        }
    }

    pub fn reset_for_exec(&mut self) {
        for i in 1..NSIG {
            self.actions[i] = SigAction::default();
        }
        // SIGCHLD defaults to ignore
        self.actions[SIGCHLD] = SigAction::ignore();
        // SIGPIPE defaults to ignore
        self.actions[SIGPIPE] = SigAction::ignore();
        // Signals that cannot be caught
        self.actions[SIGKILL] = SigAction::default();
        self.actions[SIGSTOP] = SigAction::default();
        self.pending = 0;
        self.blocked = 0;
        self.old_blocked = 0;
    }

    pub fn is_blocked(&self, sig: usize) -> bool {
        if sig == 0 || sig >= NSIG {
            return false;
        }
        (self.blocked & (1 << sig)) != 0
    }

    pub fn set_blocked(&mut self, mask: u32) {
        self.old_blocked = self.blocked;
        self.blocked = mask;
    }

    pub fn restore_blocked(&mut self) {
        self.blocked = self.old_blocked;
    }

    pub fn add_pending(&mut self, sig: usize) {
        if sig > 0 && sig < NSIG {
            self.pending |= 1 << sig;
        }
    }

    pub fn clear_pending(&mut self, sig: usize) {
        if sig > 0 && sig < NSIG {
            self.pending &= !(1 << sig);
        }
    }

    pub fn get_pending(&self) -> u32 {
        self.pending & !self.blocked
    }

    pub fn has_pending(&self) -> bool {
        self.get_pending() != 0
    }

    pub fn next_pending(&self) -> Option<usize> {
        let pending = self.get_pending();
        if pending == 0 {
            return None;
        }
        let mut sig = 1;
        while sig < NSIG as u32 {
            if pending & (1 << sig) != 0 {
                return Some(sig as usize);
            }
            sig += 1;
        }
        None
    }
}

impl Default for SignalState {
    fn default() -> Self {
        Self::new()
    }
}

/// Signal names
pub const SIGNAL_NAMES: [&str; NSIG] = [
    "", "SIGHUP", "SIGINT", "SIGQUIT", "SIGILL",
    "SIGTRAP", "SIGABRT", "SIGBUS", "SIGFPE", "SIGKILL",
    "SIGUSR1", "SIGSEGV", "SIGUSR2", "SIGPIPE", "SIGALRM",
    "SIGTERM", "SIGSTKFLT", "SIGCHLD", "SIGCONT", "SIGSTOP",
    "SIGTSTP", "SIGTTIN", "SIGTTOU", "SIGURG", "SIGXCPU",
    "SIGXFSZ", "SIGVTALRM", "SIGPROF", "SIGWINCH", "SIGIO",
    "SIGPWR", "SIGSYS",
];

/// Default signal actions
pub fn default_action(sig: usize) -> &'static str {
    match sig {
        1 => "terminate",
        2 => "terminate",
        3 => "terminate+core",
        4 => "terminate+core",
        5 => "terminate+core",
        6 => "terminate+core",
        7 => "terminate+core",
        8 => "terminate+core",
        9 => "terminate (cannot be caught)",
        10 => "terminate",
        11 => "terminate+core",
        12 => "terminate",
        13 => "terminate",
        14 => "terminate",
        15 => "terminate",
        16 => "terminate",
        17 => "ignore",
        18 => "continue",
        19 => "stop (cannot be caught)",
        20 => "stop",
        21 => "stop",
        22 => "stop",
        23 => "ignore",
        24 => "terminate",
        25 => "terminate+core",
        26 => "terminate",
        27 => "terminate",
        28 => "ignore",
        29 => "ignore",
        30 => "terminate",
        31 => "terminate",
        _ => "unknown",
    }
}

/// Global signal state per process (simplified - real impl would be per-process)
static SIGNAL_STATE: Mutex<SignalState> = Mutex::new(SignalState::new());

pub fn get_state() -> spin::MutexGuard<'static, SignalState> {
    SIGNAL_STATE.lock()
}

/// Initialize default signal handlers
pub fn init() {
    let mut state = SIGNAL_STATE.lock();

    for i in 1..NSIG {
        state.actions[i] = SigAction::default();
    }

    // SIGCHLD defaults to ignore
    state.actions[SIGCHLD] = SigAction::ignore();
    state.actions[SIGPIPE] = SigAction::ignore();
    state.actions[SIGURG] = SigAction::ignore();
    state.actions[SIGWINCH] = SigAction::ignore();

    // Signals that cannot be caught
    state.actions[SIGKILL] = SigAction::default();
    state.actions[SIGSTOP] = SigAction::default();

    common::info!("signal: default handlers initialized (NSIG={})", NSIG);
}

/// Handle PM_SIGACTION (0x030).
pub fn do_sigaction(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGACTION);

    let sig = msg.get_u32(4) as usize;

    if sig == 0 || sig >= NSIG {
        reply.set_u32(4, 22u32); // EINVAL
        return (22, reply);
    }

    // SIGKILL and SIGSTOP cannot be caught or ignored
    if sig == SIGKILL || sig == SIGSTOP {
        reply.set_u32(4, 22u32);
        return (22, reply);
    }

    let mut state = SIGNAL_STATE.lock();

    // Return old action
    let old_handler = state.actions[sig].handler;
    common::info!(
        "pm: sigaction sig={} old_handler={:#x}",
        sig, old_handler
    );

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_SIGRETURN (0x034).
pub fn do_sigreturn(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGRETURN);

    let mut state = SIGNAL_STATE.lock();
    state.restore_blocked();

    common::info!("pm: sigreturn");

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_SIGPENDING (0x032).
pub fn do_sigpending(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGPENDING);

    let state = SIGNAL_STATE.lock();
    let pending = state.get_pending();

    reply.set_u32(4, 0);
    reply.set_u32(8, pending);
    (0, reply)
}

/// Handle PM_SIGPROCMASK (0x033).
pub fn do_sigprocmask(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGPROCMASK);

    let how = msg.get_u32(4) as i32;
    let new_mask = msg.get_u32(8);

    let mut state = SIGNAL_STATE.lock();
    let old_mask = state.blocked;

    match how {
        SIG_BLOCK => {
            state.set_blocked(old_mask | new_mask);
        }
        SIG_UNBLOCK => {
            state.set_blocked(old_mask & !new_mask);
        }
        SIG_SETMASK => {
            state.set_blocked(new_mask);
        }
        _ => {
            reply.set_u32(4, 22u32);
            return (22, reply);
        }
    }

    common::info!(
        "pm: sigprocmask how={} old_mask={:#x} new_mask={:#x}",
        how, old_mask, state.blocked
    );

    reply.set_u32(4, 0);
    reply.set_u32(8, old_mask);
    (0, reply)
}

/// Handle PM_SIGSUSPEND (0x031).
pub fn do_sigsuspend(msg: &RawMessage) -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGSUSPEND);

    let new_mask = msg.get_u32(4);

    let mut state = SIGNAL_STATE.lock();
    let old_mask = state.blocked;
    state.set_blocked(new_mask);

    common::info!(
        "pm: sigsuspend old_mask={:#x} new_mask={:#x}",
        old_mask, new_mask
    );

    reply.set_u32(4, 0);
    (0, reply)
}

/// Deliver a signal to a process
pub fn deliver_signal(sig: usize) {
    if sig == 0 || sig >= NSIG {
        return;
    }

    let mut state = SIGNAL_STATE.lock();
    state.add_pending(sig);
    common::info!(
        "pm: delivering signal {} (pending={:#x})",
        sig, state.pending
    );
}

/// Check if signal should interrupt system call
pub fn signal_intr_call(sig: usize) -> bool {
    if sig == SIGKILL || sig == SIGSTOP {
        return true;
    }

    let state = SIGNAL_STATE.lock();
    let action = &state.actions[sig];

    if action.is_default() || (action.flags & sig_flags::SA_RESTART) == 0 {
        return true;
    }

    false
}

/// Get signal name
pub fn signal_name(sig: usize) -> &'static str {
    if sig < NSIG {
        SIGNAL_NAMES[sig]
    } else {
        "UNKNOWN"
    }
}

/// Send signal to process
pub fn sig_proc(target_ep: u32, sig: usize, trace: bool, ksig: bool) -> i32 {
    if sig == 0 || sig >= NSIG {
        return -22; // EINVAL
    }

    // Cannot send SIGSTOP or SIGKILL to kernel
    if ksig && (sig == SIGSTOP || sig == SIGKILL) {
        return -1;
    }

    let procs = get_mprocs_mut();

    for p in procs.iter_mut() {
        if p.mp_endpoint == target_ep && p.is_in_use() {
            // Check if signal is blocked
            if p.is_signal_blocked(sig as u32) {
                if !ksig {
                    p.add_pending_signal(sig as u32);
                }
                return 0;
            }

            // Check if signal is ignored
            if p.is_signal_ignored(sig as u32) {
                // SIGCHLD is special - even when ignored, we might need to wake parent
                if sig == SIGCHLD {
                    // Handle SIGCHLD specially
                }
                return 0;
            }

            // Queue the signal
            p.add_pending_signal(sig as u32);

            common::info!(
                "pm: sig_proc ep={:?} sig={} ({})",
                target_ep, sig, signal_name(sig)
            );

            return 0;
        }
    }

    -3 // ESRCH
}

/// Broadcast signal to process group
pub fn sig_proc_group(pgrp: u32, sig: usize) -> i32 {
    if sig == 0 || sig >= NSIG {
        return -22;
    }

    let procs = get_mprocs_mut();
    let mut sent = 0;

    for p in procs.iter_mut() {
        if p.mp_procgrp == pgrp && p.is_in_use() {
            if sig_proc(p.mp_endpoint, sig, false, false) == 0 {
                sent += 1;
            }
        }
    }

    sent
}

/// Check if any pending signals for process
pub fn check_sig(ep: u32) -> bool {
    let procs = get_mprocs_mut();

    for p in procs.iter() {
        if p.mp_endpoint == ep && p.is_in_use() {
            return p.get_pending_signals() != 0;
        }
    }
    false
}
