//! Data Store server (DS) – publish/subscribe for system state.
//!
//! Each subscriber registers a `(key, endpoint)` pair. When a `PUBLISH`
//! comes in for a key, the new value is stored and a notification is
//! sent to every matching subscriber.

#![no_std]
#![no_main]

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

use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const DS_ENDPOINT: Endpoint = Endpoint::new(0x16);
const MAX_SUBSCRIBERS: usize = 32;
const MAX_KEY_LEN: usize = 16;
const MAX_VAL_LEN: usize = 32;
const MAX_KEYS: usize = 32;

#[derive(Clone, Copy)]
struct Subscription {
    active: bool,
    key: [u8; MAX_KEY_LEN],
    key_len: usize,
    subscriber: Endpoint,
}

impl Subscription {
    const fn empty() -> Self {
        Self {
            active: false,
            key: [0; MAX_KEY_LEN],
            key_len: 0,
            subscriber: Endpoint::new(0),
        }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    valid: bool,
    key: [u8; MAX_KEY_LEN],
    key_len: usize,
    val: [u8; MAX_VAL_LEN],
    val_len: usize,
}

impl Entry {
    const fn empty() -> Self {
        Self {
            valid: false,
            key: [0; MAX_KEY_LEN],
            key_len: 0,
            val: [0; MAX_VAL_LEN],
            val_len: 0,
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ds: data-store server starting (endpoint {:?})", DS_ENDPOINT);
    let mut subscriptions = [Subscription::empty(); MAX_SUBSCRIBERS];
    let mut store = [Entry::empty(); MAX_KEYS];
    run_server(|msg| handle(msg, &mut store, &mut subscriptions))
}

fn find_entry(store: &[Entry], key: &[u8]) -> Option<usize> {
    store.iter().position(|entry| entry.valid && &entry.key[..entry.key_len] == key)
}

fn notify_subscribers(subscriptions: &[Subscription], key: &[u8]) {
    for subscription in subscriptions {
        if subscription.active && &subscription.key[..subscription.key_len] == key {
            let mut notification = RawMessage::zeroed();
            notification.set_m_type(common::message::MessageType::Notify as u32);
            let _ = libsys::ipc::send(subscription.subscriber, &notification);
        }
    }
}

fn handle(
    msg: &RawMessage,
    store: &mut [Entry],
    subscriptions: &mut [Subscription],
) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let mtype = msg.m_type();
    match mtype {
        0x0001 => {
            // PUBLISH: args[0]=keylen, args[1..] key + value
            let key_len = msg.get_u32(0) as usize;
            let key_end = 4 + key_len.min(MAX_KEY_LEN);
            let key = &msg.data[4..key_end];
            let val_len = msg.data.len().saturating_sub(key_end).min(MAX_VAL_LEN);
            let val = &msg.data[key_end..key_end + val_len];
            if let Some(slot) = find_entry(store, key).or_else(|| store.iter().position(|entry| !entry.valid)) {
                let entry = &mut store[slot];
                entry.valid = true;
                entry.key[..key.len()].copy_from_slice(key);
                entry.key_len = key.len();
                entry.val[..val.len()].copy_from_slice(val);
                entry.val_len = val.len();
            }
            notify_subscribers(subscriptions, key);
            reply.set_m_type(0x0001);
            Some(reply)
        }
        0x0002 => {
            // SUBSCRIBE
            let sub_ep = Endpoint::new(msg.get_u32(4));
            let key_len = (msg.data.len() - 8).min(MAX_KEY_LEN);
            if let Some(subscription) = subscriptions.iter_mut().find(|subscription| !subscription.active) {
                subscription.active = true;
                subscription.subscriber = sub_ep;
                subscription.key[..key_len].copy_from_slice(&msg.data[8..8 + key_len]);
                subscription.key_len = key_len;
            }
            reply.set_m_type(0x0002);
            Some(reply)
        }
        0x0003 => {
            // RETRIEVE
            let key_len = msg.get_u32(0) as usize;
            let key_end = 4 + key_len.min(MAX_KEY_LEN);
            let key = &msg.data[4..key_end];
            reply.set_m_type(0x0003);
            if let Some(slot) = find_entry(store, key) {
                let entry = &store[slot];
                reply.set_u32(0, entry.val_len as u32);
                reply.write_bytes(4, &entry.val[..entry.val_len]);
            }
            Some(reply)
        }
        0x0004 => {
            // DELETE
            let key_len = msg.get_u32(0) as usize;
            let key_end = 4 + key_len.min(MAX_KEY_LEN);
            let key = &msg.data[4..key_end];
            if let Some(slot) = find_entry(store, key) {
                store[slot].valid = false;
            }
            reply.set_m_type(0x0004);
            Some(reply)
        }
        _ => {
            reply.set_m_type(mtype);
            Some(reply)
        }
    }
}

