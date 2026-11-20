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

const TABLE: &[(&[u8], &[u8])] = &[
    (b"kern.ostype", b"MINIX3"),
    (b"kern.osrelease", b"3.0.0"),
    (b"kern.version", b"Minix3-Rust 0.1"),
    (b"kern.hostname", b"minix"),
    (b"hw.ncpu", b"1"),
    (b"hw.pagesize", b"4096"),
    (b"hw.physmem", b"524288"),
];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("mib: management info base starting (endpoint {:?})", MIB_ENDPOINT);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();

    match call {
        MIB_READ => {
            let name_len = msg.get_u32(0) as usize;
            let end = (4 + name_len).min(64);
            let name = &msg.data[4..end];
            if let Some(&(_, value)) = TABLE.iter().find(|(key, _)| *key == name) {
                reply.set_u32(0, value.len() as u32);
                reply.write_bytes(4, value);
            }
            reply.set_m_type(MIB_READ);
            Some(reply)
        }
        MIB_WRITE => {
            reply.set_m_type(MIB_WRITE);
            reply.set_u32(0, 0);
            Some(reply)
        }
        MIB_GETINFO => {
            reply.set_m_type(MIB_GETINFO);
            reply.set_u32(0, TABLE.len() as u32);
            Some(reply)
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
            Some(reply)
        }
    }
}
