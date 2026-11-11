//! Scheduler server (SCHED) – user-mode scheduling decisions.
//!
//! Real Minix delegates most of the scheduling to the kernel; SCHED is
//! the user-mode counterpart that maintains the per-process scheduling
//! policy (nice level, quantum, weight). On boot SCHED registers itself
//! with RS and then accepts `SCHED_START`, `SCHED_STOP`, `SCHED_NICE`
//! and similar requests from PM and from userland.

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

const SCHED_ENDPOINT: Endpoint = Endpoint::new(0x15);

const SCHED_START: u32 = 0x0001;
const SCHED_STOP: u32 = 0x0002;
const SCHED_NICE: u32 = 0x0003;
const SCHED_GETNICE: u32 = 0x0004;

const MAX_PROCS: usize = 64;

#[derive(Copy, Clone)]
struct SchedProc {
    active: bool,
    endpoint: Endpoint,
    priority: u8,
    quantum: u8,
    nice: i8,
}

impl SchedProc {
    const fn empty() -> Self {
        Self {
            active: false,
            endpoint: Endpoint::new(0),
            priority: 20,
            quantum: 5,
            nice: 0,
        }
    }
}

static mut PROCS: [SchedProc; MAX_PROCS] = [SchedProc::empty(); MAX_PROCS];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("sched: scheduler server starting (endpoint {:?})", SCHED_ENDPOINT);
    run_server(handle)
}

fn find_slot(ep: Endpoint) -> Option<usize> {
    unsafe {
        for (i, p) in PROCS.iter().enumerate() {
            if p.active && p.endpoint == ep {
                return Some(i);
            }
        }
        None
    }
}

fn alloc_slot(ep: Endpoint) -> Option<usize> {
    unsafe {
        for (i, p) in PROCS.iter().enumerate() {
            if !p.active {
                PROCS[i].active = true;
                PROCS[i].endpoint = ep;
                return Some(i);
            }
        }
        None
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    let caller = Endpoint::new(msg.get_u32(0));
    match call {
        SCHED_START => {
            // Start scheduling the given endpoint.
            let ep = Endpoint::new(msg.get_u32(4));
            if find_slot(ep).is_none() {
                alloc_slot(ep);
            }
            reply.set_m_type(SCHED_START);
            reply.set_u32(4, 0);
        }
        SCHED_STOP => {
            let ep = Endpoint::new(msg.get_u32(4));
            if let Some(i) = find_slot(ep) {
                unsafe { PROCS[i] = SchedProc::empty(); }
            }
            reply.set_m_type(SCHED_STOP);
            reply.set_u32(4, 0);
        }
        SCHED_NICE => {
            let ep = Endpoint::new(msg.get_u32(4));
            let nice = msg.get_u32(8) as i8;
            if let Some(i) = find_slot(ep) {
                unsafe { PROCS[i].nice = nice; }
            }
            reply.set_m_type(SCHED_NICE);
            reply.set_u32(4, 0);
        }
        SCHED_GETNICE => {
            let ep = Endpoint::new(msg.get_u32(4));
            let n = find_slot(ep).map(|i| unsafe { PROCS[i].nice }).unwrap_or(0);
            reply.set_m_type(SCHED_GETNICE);
            reply.set_u32(4, n as u32);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}

// New modules for SCHED phase 1
mod schedule;
mod quantum;
mod inherit;
mod alarm;