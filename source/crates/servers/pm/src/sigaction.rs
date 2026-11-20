//! Signal message handling for PM.

use crate::proc::MProc;
use common::message::callnr;
use common::RawMessage;
use spin::Mutex;

const NSIG: usize = 32;
pub(crate) const SIGKILL: u32 = 9;
pub(crate) const SIGSTOP: u32 = 19;

const SIG_BLOCK: i32 = 0;
const SIG_UNBLOCK: i32 = 1;
const SIG_SETMASK: i32 = 2;

struct SignalMask {
    blocked: u32,
    old_blocked: u32,
}

impl SignalMask {
    fn set_blocked(&mut self, mask: u32) {
        self.old_blocked = self.blocked;
        self.blocked = mask & !((1 << SIGKILL) | (1 << SIGSTOP));
    }

    fn restore_blocked(&mut self) {
        self.blocked = self.old_blocked;
    }
}

static SIGNAL_STATE: Mutex<SignalMask> = Mutex::new(SignalMask {
    blocked: 0,
    old_blocked: 0,
});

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
    if sig as u32 == SIGKILL || sig as u32 == SIGSTOP {
        reply.set_u32(4, 22u32);
        return (22, reply);
    }

    common::info!("pm: sigaction sig={} ({})", sig, SIGNAL_NAMES[sig]);

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_SIGRETURN (0x034).
pub fn do_sigreturn() -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGRETURN);

    let mut state = SIGNAL_STATE.lock();
    state.restore_blocked();

    common::info!("pm: sigreturn");

    reply.set_u32(4, 0);
    (0, reply)
}

/// Handle PM_SIGPENDING (0x032).
pub fn do_sigpending() -> (i32, RawMessage) {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(callnr::PM_SIGPENDING);

    reply.set_u32(4, 0);
    reply.set_u32(8, 0);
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

pub(crate) fn queue_process_signal(proc: &mut MProc, sig: u32) {
    if !proc.is_signal_ignored(sig) {
        proc.add_pending_signal(sig);
        common::info!(
            "pm: sig_proc ep={:?} sig={} ({})",
            proc.mp_endpoint, sig, SIGNAL_NAMES[sig as usize]
        );
    }
}
