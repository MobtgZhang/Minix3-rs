//! Random number generator – /dev/random and /dev/urandom.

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

const RAND_ENDPOINT: Endpoint = Endpoint::new(0x34);
const RAND_OPEN: u32 = 0x0001;
const RAND_CLOSE: u32 = 0x0002;
const RAND_READ: u32 = 0x0003;
const RAND_GETENT: u32 = 0x0004;

static mut STATE: u64 = 0x9E37_79B9_7F4A_7C15;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("random: random driver starting (endpoint {:?})", RAND_ENDPOINT);
    run_server(handle)
}

fn next_u64() -> u64 {
    unsafe {
        let mut x = STATE;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        STATE = x;
        x
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        RAND_OPEN => {
            reply.set_m_type(RAND_OPEN);
            reply.set_u32(4, 0);
        }
        RAND_CLOSE => {
            reply.set_m_type(RAND_CLOSE);
            reply.set_u32(4, 0);
        }
        RAND_READ => {
            let count = msg.get_u32(8) as usize;
            let mut i = 0;
            while i + 8 <= count.min(reply.data.len() - 4) {
                let v = next_u64();
                reply.data[4 + i] = v as u8;
                reply.data[5 + i] = (v >> 8) as u8;
                reply.data[6 + i] = (v >> 16) as u8;
                reply.data[7 + i] = (v >> 24) as u8;
                reply.data[8 + i] = (v >> 32) as u8;
                reply.data[9 + i] = (v >> 40) as u8;
                reply.data[10 + i] = (v >> 48) as u8;
                reply.data[11 + i] = (v >> 56) as u8;
                i += 8;
            }
            reply.set_m_type(RAND_READ);
            reply.set_u32(4, i as u32);
        }
        RAND_GETENT => {
            reply.set_m_type(RAND_GETENT);
            reply.set_u32(4, 64);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}