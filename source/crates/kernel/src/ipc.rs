//! Mailboxes used by the current IPC syscall path.
//!
//! This is not yet MINIX's synchronous sender queue. Notifications do follow
//! its retained, per-source coalescing rule; receiving from a specific source
//! must leave other messages pending. See upstream minix/kernel/proc.c.

use common::consts::{ANY_ENDPOINT, NOTIFY_MESSAGE, NO_ENDPOINT, NR_PROCS, SYSTEM_ENDPOINT};
use common::{Endpoint, RawMessage};
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

#[derive(Copy, Clone)]
pub struct MessageSlot {
    pub valid: bool,
    pub src: Endpoint,
    pub msg: RawMessage,
}

impl MessageSlot {
    pub const fn empty() -> Self {
        Self {
            valid: false,
            src: Endpoint::new(0),
            msg: RawMessage::zeroed(),
        }
    }
}

// Retain separate bits for process slots and the project's kernel/driver
// endpoint range. ANY and NONE are selectors, never notification senders.
const KERNEL_SOURCE_BASE: u32 = 0xffff_ff00;
const NOTIFICATION_WORDS: usize = (NR_PROCS + 255).div_ceil(64);

static IPC: Mutex<IpcState> = Mutex::new(IpcState {
    pending: [MessageSlot::empty(); NR_PROCS],
});

struct IpcState {
    pending: [MessageSlot; NR_PROCS],
}

// IRQ handlers may notify while the interrupted syscall owns IPC. Keeping
// these bits atomic avoids spinning on a mutex held by that same CPU.
static NOTIFICATIONS: [[AtomicU64; NOTIFICATION_WORDS]; NR_PROCS] =
    [const { [const { AtomicU64::new(0) }; NOTIFICATION_WORDS] }; NR_PROCS];

fn source_index(source: Endpoint) -> Option<usize> {
    match source.raw() {
        ANY_ENDPOINT | NO_ENDPOINT => None,
        value if (value as usize) < NR_PROCS => Some(value as usize),
        KERNEL_SOURCE_BASE..=SYSTEM_ENDPOINT => {
            Some(NR_PROCS + (source.raw() - KERNEL_SOURCE_BASE) as usize)
        }
        _ => None,
    }
}

fn source_endpoint(index: usize) -> Endpoint {
    Endpoint::new(if index < NR_PROCS {
        index as u32
    } else {
        KERNEL_SOURCE_BASE + (index - NR_PROCS) as u32
    })
}

pub fn init() {
    common::info!("ipc: mailbox delivery and retained notifications online");
}

/// Queue a message if the destination's ordinary-message slot is empty.
pub fn try_deliver(dest: Endpoint, src: Endpoint, msg: &RawMessage) -> bool {
    let mut state = IPC.lock();
    let Some(slot) = state.pending.get_mut(dest.raw() as usize) else {
        return false;
    };
    if slot.valid {
        return false;
    }
    *slot = MessageSlot {
        valid: true,
        src,
        msg: *msg,
    };
    true
}

/// Receive any source, with retained notifications taking precedence.
pub fn drain(ep: Endpoint) -> Option<(Endpoint, RawMessage)> {
    drain_from(ep, Endpoint::new(ANY_ENDPOINT))
}

/// Receive a matching source without consuming another sender's message.
pub fn drain_from(ep: Endpoint, source: Endpoint) -> Option<(Endpoint, RawMessage)> {
    receive(ep, source, true)
}

/// SENDREC waits for an ordinary reply; notifications must remain pending.
pub fn drain_reply(ep: Endpoint, source: Endpoint) -> Option<(Endpoint, RawMessage)> {
    receive(ep, source, false)
}

fn receive(
    ep: Endpoint,
    source: Endpoint,
    allow_notification: bool,
) -> Option<(Endpoint, RawMessage)> {
    let index = ep.raw() as usize;
    let notifications = NOTIFICATIONS.get(index)?;
    if allow_notification {
        let sender = if source.raw() == ANY_ENDPOINT {
            notifications
                .iter()
                .enumerate()
                .find_map(|(word, pending)| {
                    let mut bits = pending.load(Ordering::Relaxed);
                    while bits != 0 {
                        let bit = bits.trailing_zeros() as usize;
                        let mask = 1u64 << bit;
                        let previous = pending.fetch_and(!mask, Ordering::AcqRel);
                        if previous & mask != 0 {
                            return Some(word * 64 + bit);
                        }
                        bits = previous & !mask;
                    }
                    None
                })
        } else {
            source_index(source).filter(|&bit| {
                let mask = 1u64 << (bit % 64);
                notifications[bit / 64].fetch_and(!mask, Ordering::AcqRel) & mask != 0
            })
        };
        if let Some(bit) = sender {
            let mut message = RawMessage::zeroed();
            message.set_m_type(NOTIFY_MESSAGE);
            return Some((source_endpoint(bit), message));
        }
    }
    let mut state = IPC.lock();
    let slot = &mut state.pending[index];
    if !slot.valid || (source.raw() != ANY_ENDPOINT && slot.src != source) {
        return None;
    }
    let result = (slot.src, slot.msg);
    *slot = MessageSlot::empty();
    Some(result)
}

/// Retain a notification independently of ordinary messages. Repeated
/// notifications from the same source coalesce until the receiver takes it.
/// False means an unsupported source or destination, never a busy mailbox.
pub fn notify_from(dest: Endpoint, source: Endpoint) -> bool {
    let Some(bit) = source_index(source) else {
        return false;
    };
    let Some(notifications) = NOTIFICATIONS.get(dest.raw() as usize) else {
        return false;
    };
    notifications[bit / 64].fetch_or(1u64 << (bit % 64), Ordering::Release);
    true
}

/// Post a notification originating from the kernel system task.
pub fn notify(dest_ep: u32) -> bool {
    notify_from(Endpoint::new(dest_ep), Endpoint::new(SYSTEM_ENDPOINT))
}
