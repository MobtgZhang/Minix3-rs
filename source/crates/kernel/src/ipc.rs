//! Inter-process communication primitives.

#![no_std]

use spin::Mutex;

use common::consts::NR_PROCS;
use common::{Endpoint, RawMessage};

/// Pending message slot.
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

static IPC: Mutex<IpcState> = Mutex::new(IpcState {
    pending: [MessageSlot::empty(); NR_PROCS],
});

struct IpcState {
    pub pending: [MessageSlot; NR_PROCS],
}

pub fn init() {
    common::info!("ipc: send/receive/notify/grant dispatch online");
}

/// Try to deliver a message immediately. Returns `true` if the message was
/// delivered, `false` if the destination is not currently receiving.
pub fn try_deliver(dest: Endpoint, src: Endpoint, msg: &RawMessage) -> bool {
    let mut state = IPC.lock();
    let idx = dest.0 as usize;
    if idx >= state.pending.len() {
        return false;
    }
    let slot = &mut state.pending[idx];
    if slot.valid {
        // Already a message queued – Minix only buffers one.
        return false;
    }
    slot.valid = true;
    slot.src = src;
    slot.msg = *msg;
    true
}

/// Drain a pending message for the given endpoint.
pub fn drain(ep: Endpoint) -> Option<(Endpoint, RawMessage)> {
    let mut state = IPC.lock();
    let idx = ep.0 as usize;
    if idx >= state.pending.len() {
        return None;
    }
    let slot = &mut state.pending[idx];
    if !slot.valid {
        return None;
    }
    let src = slot.src;
    let msg = slot.msg;
    slot.valid = false;
    slot.src = Endpoint::new(0);
    Some((src, msg))
}

/// Post a non-blocking notification to `dest`. Returns true if the
/// notification was queued, false if the destination already has a
/// pending message (in which case the notification is dropped — the
/// receiver will discover the missed notify by polling, matching
/// Minix semantics).
pub fn notify(dest_ep: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(common::consts::NOTIFY_MESSAGE);
    try_deliver(Endpoint::new(dest_ep), Endpoint::new(common::consts::SYSTEM_ENDPOINT), &msg)
}
