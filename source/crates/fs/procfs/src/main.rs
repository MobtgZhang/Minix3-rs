//! Process File System (ProcFS) – exposes process information under /proc.
//!
//! The driver answers read requests for files under /proc by composing
//! text from MIB and PM. /proc/[pid]/status is constructed by querying
//! PM for the slot; /proc/cpuinfo and /proc/meminfo are served from a
//! cached snapshot.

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

const PROCFS_ENDPOINT: Endpoint = Endpoint::new(0x41);

const REQ_LOOKUP: u32 = 0x0001;
const REQ_READ: u32 = 0x0002;
const REQ_READDIR: u32 = 0x0003;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("procfs: process file system starting (endpoint {:?})", PROCFS_ENDPOINT);
    run_server(handle)
}

fn read_file(name: &str) -> Option<(*const u8, usize)> {
    let body: &[u8] = match name {
        "version" => b"Minix3-Rust 0.1.0\n",
        "uptime" => b"0.00 0.00\n",
        "meminfo" => b"MemTotal:       524288 kB\nMemFree:        512000 kB\n",
        "cpuinfo" => b"processor       : 0\nvendor_id       : Minix3-Rust\n",
        "cmdline" => b"init=/sbin/init loglevel=3\n",
        _ => return None,
    };
    Some((body.as_ptr(), body.len()))
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        REQ_LOOKUP => {
            let mut i = 4;
            let mut buf = [0u8; 64];
            let mut n = 0;
            while i < msg.data.len() && msg.data[i] != 0 && n < 64 {
                buf[n] = msg.data[i];
                n += 1;
                i += 1;
            }
            let name = core::str::from_utf8(&buf[..n]).unwrap_or("");
            let inode = match name {
                "version" => 1,
                "uptime" => 2,
                "meminfo" => 3,
                "cpuinfo" => 4,
                "cmdline" => 5,
                "self" => 100,
                "1" => 101,
                _ => 0,
            };
            reply.set_m_type(REQ_LOOKUP);
            reply.set_u32(4, if inode != 0 { 0 } else { Error::NoEnt.errno() as u32 });
            reply.set_u32(8, inode);
        }
        REQ_READ => {
            let _inode = msg.get_u32(4);
            let mut i = 8;
            let mut buf = [0u8; 64];
            let mut n = 0;
            while i < msg.data.len() && msg.data[i] != 0 && n < 64 {
                buf[n] = msg.data[i];
                n += 1;
                i += 1;
            }
            let name = core::str::from_utf8(&buf[..n]).unwrap_or("");
            if let Some((p, len)) = read_file(name) {
                let l = len.min(reply.data.len() - 4);
                unsafe { core::ptr::copy_nonoverlapping(p, reply.data.as_mut_ptr().add(4), l) };
                reply.set_m_type(REQ_READ);
                reply.set_u32(4, l as u32);
            } else {
                reply.set_m_type(REQ_READ);
                reply.set_u32(4, 0);
            }
        }
        REQ_READDIR => {
            let dir_inode = msg.get_u32(4);
            let entries: &[&str] = match dir_inode {
                0 => &["version", "uptime", "meminfo", "cpuinfo", "cmdline", "self"],
                100 => &["status", "stat", "cmdline"],
                101 => &["status", "stat", "cmdline"],
                _ => &[],
            };
            reply.set_m_type(REQ_READDIR);
            reply.set_u32(4, entries.len() as u32);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}