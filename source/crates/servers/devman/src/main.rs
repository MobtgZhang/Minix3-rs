//! DevMan Server - Device Manager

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

const DEVMAN_ENDPOINT: Endpoint = Endpoint::new(0x1D);
const DEVMAN_ADD_DEV: u32 = 0x2000;
const DEVMAN_DEL_DEV: u32 = 0x2001;
const DEVMAN_BIND: u32 = 0x2002;
const DEVMAN_UNBIND: u32 = 0x2003;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("devman: device manager starting (endpoint {:?})", DEVMAN_ENDPOINT);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let mtype = msg.m_type();

    match mtype {
        DEVMAN_ADD_DEV => {
            info!("devman: add_device");
            reply.set_m_type(DEVMAN_ADD_DEV);
            reply.set_u32(4, 1);
            Some(reply)
        }
        DEVMAN_DEL_DEV => {
            info!("devman: del_device");
            reply.set_m_type(DEVMAN_DEL_DEV);
            reply.set_u32(4, 0);
            Some(reply)
        }
        DEVMAN_BIND => {
            info!("devman: bind");
            reply.set_m_type(DEVMAN_BIND);
            reply.set_u32(4, 0);
            Some(reply)
        }
        DEVMAN_UNBIND => {
            info!("devman: unbind");
            reply.set_m_type(DEVMAN_UNBIND);
            reply.set_u32(4, 0);
            Some(reply)
        }
        _ => {
            reply.set_m_type(mtype);
            Some(reply)
        }
    }
}
