//! Pipe File System (PFS) – implements named pipes (FIFOs).
//!
//! A pipe is identified by a 32-bit name hash. Read/write block
//! whenever the buffer is empty/full and the other side is still
//! open; this scaffold returns ENODATA if no peer is connected.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

#[cfg(not(test))]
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
use common::consts::MSG_SIZE;
use common::RawMessage;
use common::Endpoint;
use common::info;
use servers_common::run_server;

const PFS_ENDPOINT: Endpoint = Endpoint::new(0x40);

const MAX_PIPES: usize = 16;
const PIPE_SIZE: usize = 1024;
const READ_DATA_START: usize = 12;
const WRITE_DATA_START: usize = 16;

#[derive(Copy, Clone)]
struct Pipe {
    active: bool,
    head: usize,
    tail: usize,
    data: [u8; PIPE_SIZE],
}

impl Pipe {
    const fn empty() -> Self {
        Self {
            active: false,
            head: 0,
            tail: 0,
            data: [0; PIPE_SIZE],
        }
    }
}

#[cfg_attr(not(test), no_mangle)]
pub extern "C" fn _start() -> ! {
    info!("pfs: pipe file system starting (endpoint {:?})", PFS_ENDPOINT);
    let mut pipes = [Pipe::empty(); MAX_PIPES];
    run_server(|msg| handle(&mut pipes, msg))
}

fn alloc_pipe(pipes: &mut [Pipe]) -> Option<usize> {
    let (index, pipe) = pipes.iter_mut().enumerate().find(|(_, pipe)| !pipe.active)?;
    *pipe = Pipe { active: true, ..Pipe::empty() };
    Some(index)
}

fn handle(pipes: &mut [Pipe], msg: &RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    reply.set_m_type(call);
    match call {
        0x0001 => {
            let result = alloc_pipe(pipes).map_or((-Error::NoSpc.errno()) as u32, |slot| slot as u32);
            reply.set_u32(4, result);
        }
        0x0002..=0x0004 => {
            let index = msg.get_u32(4) as usize;
            let Some(pipe) = pipes.get_mut(index).filter(|pipe| pipe.active) else {
                reply.set_u32(4, (-Error::BadF.errno()) as u32);
                return Some(reply);
            };
            let count = msg.get_u32(8) as usize;
            let mut transferred = 0;
            match call {
                0x0002 => {
                    let count = count.min(MSG_SIZE - READ_DATA_START);
                    for byte in &mut reply.data[READ_DATA_START..READ_DATA_START + count] {
                        if pipe.head == pipe.tail {
                            break;
                        }
                        *byte = pipe.data[pipe.tail];
                        pipe.tail = (pipe.tail + 1) % PIPE_SIZE;
                        transferred += 1;
                    }
                }
                0x0003 => {
                    let count = count.min(MSG_SIZE - WRITE_DATA_START);
                    for &byte in &msg.data[WRITE_DATA_START..WRITE_DATA_START + count] {
                        let next = (pipe.head + 1) % PIPE_SIZE;
                        if next == pipe.tail {
                            break;
                        }
                        pipe.data[pipe.head] = byte;
                        pipe.head = next;
                        transferred += 1;
                    }
                }
                _ => pipe.active = false,
            }
            reply.set_u32(4, transferred);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(call: u32, slot: u32, count: u32) -> RawMessage {
        let mut msg = RawMessage::zeroed();
        msg.set_m_type(call);
        msg.set_u32(4, slot);
        msg.set_u32(8, count);
        msg
    }

    #[test]
    fn inline_pipe_data_does_not_overlap_metadata() {
        let mut pipes = [Pipe::empty(); MAX_PIPES];
        let slot = handle(&mut pipes, &request(1, 0, 0)).unwrap().get_u32(4);
        let mut write = request(3, slot, u32::MAX);
        let payload = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUV";
        write.data[WRITE_DATA_START..].copy_from_slice(payload);
        assert_eq!(handle(&mut pipes, &write).unwrap().get_u32(4), payload.len() as u32);

        let reply = handle(&mut pipes, &request(2, slot, u32::MAX)).unwrap();
        assert_eq!(reply.m_type(), 2);
        assert_eq!(reply.get_u32(4), payload.len() as u32);
        assert_eq!(&reply.data[READ_DATA_START..READ_DATA_START + payload.len()], payload);
        assert_eq!(handle(&mut pipes, &request(2, slot, 1)).unwrap().get_u32(4), 0);
    }

    #[test]
    fn a_full_pipe_table_does_not_alias_a_live_slot() {
        let mut pipes = [Pipe::empty(); MAX_PIPES];
        for index in 0..MAX_PIPES {
            assert_eq!(handle(&mut pipes, &request(1, 0, 0)).unwrap().get_u32(4), index as u32);
        }
        assert_eq!(handle(&mut pipes, &request(1, 0, 0)).unwrap().get_u32(4) as i32, -Error::NoSpc.errno());
        assert_eq!(handle(&mut pipes, &request(4, 0, 0)).unwrap().get_u32(4), 0);
        assert_eq!(handle(&mut pipes, &request(2, 0, 1)).unwrap().get_u32(4) as i32, -Error::BadF.errno());
        assert_eq!(handle(&mut pipes, &request(1, 0, 0)).unwrap().get_u32(4), 0);
    }
}
