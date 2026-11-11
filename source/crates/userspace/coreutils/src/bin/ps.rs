//! `ps` – list running processes.
//!
//! Queries the PM server for the process table via a dedicated IPC message
//! (PM_GETSYSINFO), then prints each process entry.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use common::message::callnr;
use common::{Endpoint, RawMessage};

const PM: Endpoint = Endpoint::new(0x12);
const TTY: Endpoint = Endpoint::new(0x32);

/// Maximum processes to list.
const MAX_PROCS: usize = 64;

/// Process info returned from PM.
#[derive(Copy, Clone)]
struct ProcInfo {
    pid: u32,
    parent: u32,
    state: u8,
    endpoint: u32,
}

impl ProcInfo {
    fn state_name(state: u8) -> &'static str {
        match state {
            0 => "running ",
            1 => "ready   ",
            2 => "blocked ",
            3 => "exited  ",
            _ => "unknown ",
        }
    }

    fn endpoint_name(ep: u32) -> &'static str {
        match ep {
            0xFFFE => "system  ",
            0xFFFD => "clock   ",
            0x0010 => "ds      ",
            0x0012 => "rs      ",
            0x0014 => "pm      ",
            0x0016 => "sched   ",
            0x0018 => "vfs     ",
            0x001A => "mib     ",
            0x001C => "vm      ",
            0x0020 => "tty     ",
            0x0022 => "mfs     ",
            0x0024 => "pfs     ",
            0x0026 => "is      ",
            0x0028 => "pci     ",
            0x002A => "ata     ",
            0x002C => "net     ",
            0x002E => "input   ",
            0x0030 => "clock   ",
            0x0032 => "random  ",
            0x0034 => "logd    ",
            _ => "user    ",
        }
    }
}

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 0);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = libsys::ipc::sendrec(TTY, &mut m);
}

fn write_str(s: &str) {
    for byte in s.bytes() {
        write_byte(byte);
    }
}

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 12];
    let mut i = 0;
    while n > 0 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

fn write_hex_prefix() {
    write_byte(b'0');
    write_byte(b'x');
}

fn write_hex(mut n: u32) {
    write_hex_prefix();
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 8];
    let mut i = 0;
    while n > 0 {
        let d = n & 0xF;
        buf[i] = if d < 10 { b'0' + d as u8 } else { b'a' + d as u8 - 10 };
        n >>= 4;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

fn write_fixed(s: &str, width: usize) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && i < width {
        write_byte(bytes[i]);
        i += 1;
    }
    while i < width {
        write_byte(b' ');
        i += 1;
    }
}

fn space() {
    write_byte(b' ');
}

/// Query PM for the process table via PM_GETSYSINFO.
fn query_process_table() -> [ProcInfo; MAX_PROCS] {
    let mut procs = [ProcInfo {
        pid: 0,
        parent: 0,
        state: 0,
        endpoint: 0,
    }; MAX_PROCS];

    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_GETSYSINFO);
    msg.set_u32(4, 0); // request slot 0 = process table
    msg.set_u32(8, 0);

    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        write_str("ps: cannot contact PM\n");
        return procs;
    }

    // PM returns process table entries in the message payload.
    // Each entry: pid(4) + parent(4) + state(1) + endpoint(4) = 13 bytes.
    // We can pack up to 4 entries per message. Read what we can.
    let entry_size = 13;
    let max_entries = 4.min(MSG_PAYLOAD / entry_size);

    let mut buf = [0u8; MSG_PAYLOAD];
    msg.read_bytes(0, &mut buf);

    for i in 0..max_entries.min(MAX_PROCS) {
        let base = i * entry_size;
        if base + 4 > buf.len() {
            break;
        }
        procs[i].pid = u32::from_le_bytes([buf[base], buf[base + 1], buf[base + 2], buf[base + 3]]);
        procs[i].parent = u32::from_le_bytes([buf[base + 4], buf[base + 5], buf[base + 6], buf[base + 7]]);
        procs[i].state = buf[base + 8];
        procs[i].endpoint = u32::from_le_bytes([buf[base + 9], buf[base + 10], buf[base + 11], buf[base + 12]]);
    }

    procs
}

/// Message payload size.
const MSG_PAYLOAD: usize = 56;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    write_str("  PID   PPID  STATE   ENDPOINT  NAME\n");

    let procs = query_process_table();

    for p in procs.iter() {
        if p.pid == 0 {
            continue;
        }
        space();
        write_dec(p.pid as u64);
        space();
        space();
        write_dec(p.parent as u64);
        space();
        space();
        write_fixed(ProcInfo::state_name(p.state), 7);
        space();
        write_hex(p.endpoint);
        space();
        space();
        write_fixed(ProcInfo::endpoint_name(p.endpoint), 8);
        write_byte(b'\n');
    }

    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}
