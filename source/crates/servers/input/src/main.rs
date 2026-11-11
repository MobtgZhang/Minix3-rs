//! Input Server - Keyboard and Mouse Input Multiplexer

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

const INPUT_ENDPOINT: Endpoint = Endpoint::new(0x1E);
const INPUT_EVENT: u32 = 0x2500;
const INPUT_CONF: u32 = 0x2501;
const INPUT_SETLEDS: u32 = 0x2502;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("input: input server starting (endpoint {:?})", INPUT_ENDPOINT);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let mtype = msg.m_type();

    match mtype {
        INPUT_EVENT => {
            let device_id = msg.get_u32(4);
            let page = msg.get_u16(8);
            let code = msg.get_u16(10);
            let value = msg.get_u32(12);
            info!("input: event from device {}: page={}, code={}, value={}",
                  device_id, page, code, value);
            None
        }
        INPUT_CONF => {
            info!("input: conf");
            reply.set_m_type(INPUT_CONF);
            reply.set_u32(4, 1);
            Some(reply)
        }
        INPUT_SETLEDS => {
            let led_mask = msg.get_u32(4);
            info!("input: set_leds mask=0x{:x}", led_mask);
            reply.set_m_type(INPUT_SETLEDS);
            Some(reply)
        }
        _ => {
            reply.set_m_type(mtype);
            Some(reply)
        }
    }
}
