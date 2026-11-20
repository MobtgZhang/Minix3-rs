//! IPC Server - System V IPC (Shared Memory & Semaphores)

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

use common::RawMessage;
use common::info;
use servers_common::run_server;

use common::sysv_ipc::{IPC_ENDPOINT, IPC_SEMCTL, IPC_SEMGET, IPC_SEMOP};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ipc: IPC server starting (endpoint {:?})", IPC_ENDPOINT);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let mtype = msg.m_type();

    match mtype {
        IPC_SEMGET => {
            info!("ipc: semget called");
            reply.set_m_type(IPC_SEMGET);
            reply.set_u32(4, 0);
            Some(reply)
        }
        IPC_SEMCTL => {
            info!("ipc: semctl called");
            reply.set_m_type(IPC_SEMCTL);
            reply.set_u64(4, 0);
            Some(reply)
        }
        IPC_SEMOP => {
            info!("ipc: semop called");
            reply.set_m_type(IPC_SEMOP);
            reply.set_u32(4, 0);
            Some(reply)
        }
        _ => {
            reply.set_m_type(mtype);
            Some(reply)
        }
    }
}
