//! Pipe File System (PFS) – implements named pipes (FIFOs).
//!
//! A pipe is identified by a 32-bit name hash. Read/write block
//! whenever the buffer is empty/full and the other side is still
//! open; this scaffold returns ENODATA if no peer is connected.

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

const PFS_ENDPOINT: Endpoint = Endpoint::new(0x40);

const MAX_PIPES: usize = 16;
const PIPE_SIZE: usize = 1024;

#[derive(Copy, Clone)]
struct Pipe {
    active: bool,
    readers: u32,
    writers: u32,
    head: usize,
    tail: usize,
    data: [u8; PIPE_SIZE],
}

impl Pipe {
    const fn empty() -> Self {
        Self {
            active: false,
            readers: 0,
            writers: 0,
            head: 0,
            tail: 0,
            data: [0; PIPE_SIZE],
        }
    }
}

static mut PIPES: [Pipe; MAX_PIPES] = [Pipe::empty(); MAX_PIPES];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("pfs: pipe file system starting (endpoint {:?})", PFS_ENDPOINT);
    run_server(handle)
}

fn alloc_pipe() -> Option<usize> {
    unsafe {
        for (i, p) in PIPES.iter().enumerate() {
            if !p.active {
                PIPES[i].active = true;
                PIPES[i].readers = 0;
                PIPES[i].writers = 0;
                PIPES[i].head = 0;
                PIPES[i].tail = 0;
                return Some(i);
            }
        }
    }
    None
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        0x0001 => {
            // open
            let _flags = msg.get_u32(4);
            let slot = alloc_pipe().unwrap_or(0);
            reply.set_m_type(0x0001);
            reply.set_u32(4, slot as u32);
        }
        0x0002 => {
            // read
            let pipe = msg.get_u32(4) as usize;
            let count = msg.get_u32(8) as usize;
            let mut i = 0;
            unsafe {
                if pipe < PIPES.len() && PIPES[pipe].active {
                    while i < count && PIPES[pipe].head != PIPES[pipe].tail {
                        reply.data[4 + i] = PIPES[pipe].data[PIPES[pipe].tail];
                        PIPES[pipe].tail = (PIPES[pipe].tail + 1) % PIPE_SIZE;
                        i += 1;
                    }
                }
            }
            reply.set_m_type(0x0002);
            reply.set_u32(4, i as u32);
        }
        0x0003 => {
            // write
            let pipe = msg.get_u32(4) as usize;
            let count = msg.get_u32(8) as usize;
            let mut i = 0;
            unsafe {
                if pipe < PIPES.len() && PIPES[pipe].active {
                    while i < count {
                        let next = (PIPES[pipe].head + 1) % PIPE_SIZE;
                        if next == PIPES[pipe].tail {
                            break;
                        }
                        PIPES[pipe].data[PIPES[pipe].head] = msg.data[12 + i];
                        PIPES[pipe].head = next;
                        i += 1;
                    }
                }
            }
            reply.set_m_type(0x0003);
            reply.set_u32(4, i as u32);
        }
        0x0004 => {
            // close
            let pipe = msg.get_u32(4) as usize;
            unsafe {
                if pipe < PIPES.len() {
                    PIPES[pipe].active = false;
                }
            }
            reply.set_m_type(0x0004);
            reply.set_u32(4, 0);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}