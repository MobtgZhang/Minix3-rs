//! Klog driver – kernel log multiplexer.
//!
//! Receives log lines from kernel and other servers, then forwards them
//! to the active console device (T0). The TTY driver is the canonical
//! destination, but a network log sink can also be registered.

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

const KLOG_ENDPOINT: Endpoint = Endpoint::new(0x31);
const KLOG_WRITE: u32 = 0x0001;
const KLOG_READ: u32 = 0x0002;
const KLOG_CLEAR: u32 = 0x0003;
const KLOG_SETSINK: u32 = 0x0004;

const BUF_SIZE: usize = 8192;

static mut BUFFER: [u8; BUF_SIZE] = [0; BUF_SIZE];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;
static mut SINK: u32 = 0x32; // default: TTY

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("klog: log driver starting (endpoint {:?})", KLOG_ENDPOINT);
    run_server(handle)
}

fn push(b: u8) {
    unsafe {
        let next = (HEAD + 1) % BUF_SIZE;
        if next != TAIL {
            BUFFER[HEAD] = b;
            HEAD = next;
        }
    }
}

fn pop() -> Option<u8> {
    unsafe {
        if HEAD == TAIL {
            return None;
        }
        let b = BUFFER[TAIL];
        TAIL = (TAIL + 1) % BUF_SIZE;
        Some(b)
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        KLOG_WRITE => {
            let count = msg.get_u32(8) as usize;
            for i in 0..count {
                let b = msg.data[12 + i];
                push(b);
                arch::console_putc(b);
            }
            reply.set_m_type(KLOG_WRITE);
            reply.set_u32(4, count as u32);
        }
        KLOG_READ => {
            let count = msg.get_u32(8) as usize;
            let mut i = 0;
            while i < count {
                if let Some(b) = pop() {
                    reply.data[4 + i] = b;
                    i += 1;
                } else {
                    break;
                }
            }
            reply.set_m_type(KLOG_READ);
            reply.set_u32(4, i as u32);
        }
        KLOG_CLEAR => {
            unsafe { HEAD = 0; TAIL = 0; }
            reply.set_m_type(KLOG_CLEAR);
            reply.set_u32(4, 0);
        }
        KLOG_SETSINK => {
            unsafe { SINK = msg.get_u32(4); }
            reply.set_m_type(KLOG_SETSINK);
            reply.set_u32(4, 0);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}