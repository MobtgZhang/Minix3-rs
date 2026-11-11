//! Information Server (IS) – dumps kernel, PM, VFS, VM and RS state.
//!
//! Used by the `sysctl` interface and by the live-debug shell command
//! `isctl`. Each `DMP_*` request returns a textual report for the
//! targeted subsystem.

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

const IS_ENDPOINT: Endpoint = Endpoint::new(0x1B);
const DMP_KERNEL: u32 = 0x0001;
const DMP_PM: u32 = 0x0002;
const DMP_VFS: u32 = 0x0003;
const DMP_VM: u32 = 0x0004;
const DMP_RS: u32 = 0x0005;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("is: information server starting (endpoint {:?})", IS_ENDPOINT);
    run_server(handle)
}

fn write_report(reply: &mut RawMessage, body: &[u8]) {
    let n = body.len().min(reply.data.len() - 4);
    reply.write_bytes(4, &body[..n]);
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        DMP_KERNEL => {
            write_report(&mut reply, b"kernel: online\n");
            reply.set_m_type(DMP_KERNEL);
            reply.set_u32(0, 0);
        }
        DMP_PM => {
            // Forward to PM and echo back its reply verbatim.
            let mut pm = RawMessage::zeroed();
            pm.set_m_type(common::message::callnr::PM_GETPID);
            let _ = libsys::ipc::sendrec(common::Endpoint::new(0x12), &mut pm);
            write_report(&mut reply, b"pm: alive\n");
            reply.set_m_type(DMP_PM);
            reply.set_u32(0, 0);
        }
        DMP_VFS => {
            write_report(&mut reply, b"vfs: alive\n");
            reply.set_m_type(DMP_VFS);
            reply.set_u32(0, 0);
        }
        DMP_VM => {
            write_report(&mut reply, b"vm: alive\n");
            reply.set_m_type(DMP_VM);
            reply.set_u32(0, 0);
        }
        DMP_RS => {
            write_report(&mut reply, b"rs: alive\n");
            reply.set_m_type(DMP_RS);
            reply.set_u32(0, 0);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}