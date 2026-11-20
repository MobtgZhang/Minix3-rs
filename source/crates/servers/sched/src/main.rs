//! Scheduler server (SCHED) – user-mode scheduling decisions.
//!
//! This server tracks the endpoints registered for scheduling and their nice
//! levels. The kernel owns execution policy and run queues.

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
use common::message::callnr::{SCHED_GETNICE, SCHED_NICE, SCHED_START, SCHED_STOP};
use common::{Endpoint, RawMessage};
use common::info;
use sched::ProcessTable;
use servers_common::run_server;

const SCHED_ENDPOINT: Endpoint = Endpoint::new(0x15);

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("sched: scheduler server starting (endpoint {:?})", SCHED_ENDPOINT);
    let mut procs = ProcessTable::new();
    run_server(|msg| handle(&mut procs, msg))
}

fn handle(procs: &mut ProcessTable, msg: &RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    let endpoint = Endpoint::new(msg.get_u32(4));
    let result = match call {
        SCHED_START | 0x0001 => procs.start(endpoint).map(|()| 0),
        SCHED_STOP | 0x0002 => procs.stop(endpoint).map(|()| 0),
        SCHED_NICE | 0x0003 => procs.set_nice(endpoint, msg.get_u32(8) as i32).map(|()| 0),
        SCHED_GETNICE | 0x0004 => procs.nice(endpoint).map(i32::from),
        _ => Err(Error::NoSys),
    };
    match result {
        Ok(value) => {
            reply.set_m_type(call);
            reply.set_u32(4, value as u32);
        }
        Err(error) => reply.set_m_type(error as u32),
    }
    Some(reply)
}

