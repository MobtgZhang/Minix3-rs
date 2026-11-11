//! MIB Server - Management Information Base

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

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const MIB_ENDPOINT: Endpoint = Endpoint::new(0x17);
const MIB_READ: u32 = 0x0001;
const MIB_WRITE: u32 = 0x0002;
const MIB_GETINFO: u32 = 0x0003;

const MAX_ENTRIES: usize = 64;

#[derive(Clone, Copy)]
struct Entry {
    valid: bool,
    name: [u8; 32],
    value: [u8; 64],
    name_len: usize,
    val_len: usize,
}

impl Entry {
    const fn empty() -> Self {
        Self { valid: false, name: [0; 32], value: [0; 64], name_len: 0, val_len: 0 }
    }
}

static mut TABLE: [Entry; MAX_ENTRIES] = [Entry::empty(); MAX_ENTRIES];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("mib: management info base starting (endpoint {:?})", MIB_ENDPOINT);
    unsafe { seed(); }
    run_server(handle)
}

unsafe fn seed() {
    let e = &mut TABLE[0];
    e.valid = true;
    e.name[..9].copy_from_slice(b"kern.ostype");
    e.value[..6].copy_from_slice(b"MINIX3");
    e.name_len = 9; e.val_len = 6;

    let e = &mut TABLE[1];
    e.valid = true;
    e.name[..13].copy_from_slice(b"kern.osrelease");
    e.value[..5].copy_from_slice(b"3.0.0");
    e.name_len = 13; e.val_len = 5;

    let e = &mut TABLE[2];
    e.valid = true;
    e.name[..12].copy_from_slice(b"kern.version");
    e.value[..15].copy_from_slice(b"Minix3-Rust 0.1");
    e.name_len = 12; e.val_len = 15;

    let e = &mut TABLE[3];
    e.valid = true;
    e.name[..13].copy_from_slice(b"kern.hostname");
    e.value[..5].copy_from_slice(b"minix");
    e.name_len = 13; e.val_len = 5;

    let e = &mut TABLE[4];
    e.valid = true;
    e.name[..8].copy_from_slice(b"hw.ncpu");
    e.value[..1].copy_from_slice(b"1");
    e.name_len = 8; e.val_len = 1;

    let e = &mut TABLE[5];
    e.valid = true;
    e.name[..11].copy_from_slice(b"hw.pagesize");
    e.value[..4].copy_from_slice(b"4096");
    e.name_len = 11; e.val_len = 4;

    let e = &mut TABLE[6];
    e.valid = true;
    e.name[..11].copy_from_slice(b"hw.physmem");
    e.value[..6].copy_from_slice(b"524288");
    e.name_len = 11; e.val_len = 6;
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();

    match call {
        MIB_READ => {
            let name_len = msg.get_u32(0) as usize;
            let end = (4 + name_len).min(64);
            let name = &msg.data[4..end];
            unsafe {
                for e in TABLE.iter() {
                    if e.valid && e.name_len == name.len() && &e.name[..name.len()] == name {
                        reply.set_m_type(MIB_READ);
                        reply.set_u32(0, e.val_len as u32);
                        reply.write_bytes(4, &e.value[..e.val_len]);
                        return Some(reply);
                    }
                }
            }
            reply.set_m_type(MIB_READ);
            reply.set_u32(0, 0);
            Some(reply)
        }
        MIB_WRITE => {
            reply.set_m_type(MIB_WRITE);
            reply.set_u32(0, 0);
            Some(reply)
        }
        MIB_GETINFO => {
            reply.set_m_type(MIB_GETINFO);
            unsafe {
                let mut n = 0u32;
                for e in TABLE.iter() {
                    if e.valid { n += 1; }
                }
                reply.set_u32(0, n);
            }
            Some(reply)
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
            Some(reply)
        }
    }
}
