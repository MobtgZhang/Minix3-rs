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

static mut SUBS: [Subscription; MAX_SUBSCRIBERS] = [Subscription::empty(); MAX_SUBSCRIBERS];
static mut STORE: [Entry; MAX_KEYS] = [Entry::empty(); MAX_KEYS];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ds: data-store server starting (endpoint {:?})", DS_ENDPOINT);
    run_server(handle)
}

fn find_or_alloc_entry(key: &[u8]) -> Option<usize> {
    unsafe {
        let mut free = None;
        for (i, e) in STORE.iter().enumerate() {
            if e.valid && e.key_len == key.len() && &e.key[..key.len()] == key {
                return Some(i);
            }
            if !e.valid && free.is_none() {
                free = Some(i);
            }
        }
        free
    }
}

fn notify_subscribers(key: &[u8]) {
    unsafe {
        for s in SUBS.iter() {
            if s.active && s.key_len == key.len() && &s.key[..key.len()] == key {
                let mut m = RawMessage::zeroed();
                m.set_m_type(common::message::MessageType::Notify as u32);
                let _ = libsys::ipc::send(s.subscriber, &m);
            }
        }
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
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
            unsafe {
                if let Some(slot) = find_or_alloc_entry(key) {
                    let e = &mut STORE[slot];
                    e.valid = true;
                    let klen = key.len();
                    e.key[..klen].copy_from_slice(key);
                    e.key_len = klen;
                    let vlen = val.len();
                    e.val[..vlen].copy_from_slice(val);
                    e.val_len = vlen;
                }
            }
            notify_subscribers(key);
            reply.set_m_type(0x0001);
            Some(reply)
        }
        0x0002 => {
            // SUBSCRIBE
            let sub_ep = Endpoint::new(msg.get_u32(4));
            let key_len = ((msg.data.len() - 8).min(MAX_KEY_LEN)) as usize;
            unsafe {
                for s in SUBS.iter_mut() {
                    if !s.active {
                        s.active = true;
                        s.subscriber = sub_ep;
                        s.key[..key_len].copy_from_slice(&msg.data[8..8 + key_len]);
                        s.key_len = key_len;
                        break;
                    }
                }
            }
            reply.set_m_type(0x0002);
            Some(reply)
        }
        0x0003 => {
            // RETRIEVE
            let key_len = msg.get_u32(0) as usize;
            let key_end = 4 + key_len.min(MAX_KEY_LEN);
            let key = &msg.data[4..key_end];
            unsafe {
                if let Some(slot) = find_or_alloc_entry(key) {
                    let e = STORE[slot];
                    if e.valid {
                        reply.set_m_type(0x0003);
                        reply.set_u32(0, e.val_len as u32);
                        reply.write_bytes(4, &e.val[..e.val_len]);
                        return Some(reply);
                    }
                }
            }
            reply.set_m_type(0x0003);
            reply.set_u32(0, 0);
            Some(reply)
        }
        0x0004 => {
            // DELETE
            let key_len = msg.get_u32(0) as usize;
            let key_end = 4 + key_len.min(MAX_KEY_LEN);
            let key = &msg.data[4..key_end];
            unsafe {
                if let Some(slot) = find_or_alloc_entry(key) {
                    STORE[slot].valid = false;
                }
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

// New modules for DS phase 1
mod store;
mod auth;
mod subscribe;