//! `cat` – concatenate files to stdout.
//!
//! Opens each file with VFS_OPEN, reads in 4 KiB chunks via VFS_READ,
//! and writes to fd 1 (stdout) via VFS_WRITE.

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

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const BUFSIZE: usize = 4096;

fn vfs_open(path: &str, flags: u32, mode: u32) -> Option<u32> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_OPEN);
    let mut buf = [0u8; 48];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(48, flags);
    msg.set_u32(52, mode);
    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    let result = msg.get_u32(4) as i32;
    if result < 0 {
        return None;
    }
    Some(result as u32)
}

fn vfs_close(fd: u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_CLOSE);
    msg.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut msg);
}

fn vfs_read(fd: u32, buf: &mut [u8]) -> Option<usize> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_READ);
    msg.set_u32(4, fd);
    msg.set_u32(8, buf.len() as u32);
    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    let n = msg.get_u32(4) as i32;
    if n < 0 {
        return None;
    }
    Some(n as usize)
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

/// Read a file and write its contents to stdout (fd 1).
fn cat_file(fd: u32) {
    let mut buf = [0u8; BUFSIZE];
    loop {
        let n = vfs_read(fd, &mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        for &byte in &buf[..n] {
            write_byte(byte);
        }
    }
}

fn print_err(s: &str) {
    write_str(s);
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // In a no_std binary, args are not easily available. We treat all
    // remaining message payload bytes as the path. If no path is given,
    // cat reads from stdin (fd 0) in Unix. Here we support a simple
    // convention: the path is stored in the message payload at offset 16.
    // As a fallback, cat reads from stdin (fd 0).
    let fd = 0u32;

    // Try to open the file from the message payload.
    let msg = RawMessage::zeroed();
    // Look for a null-terminated path in the message.
    let mut path_buf = [0u8; 64];
    msg.read_bytes(0, &mut path_buf);
    let path_end = path_buf.iter().position(|&b| b == 0).unwrap_or(path_buf.len());

    if path_end > 0 {
        let path_str = core::str::from_utf8(&path_buf[..path_end]).unwrap_or("");
        if !path_str.is_empty() {
            if let Some(file_fd) = vfs_open(path_str, 0, 0) {
                cat_file(file_fd);
                vfs_close(file_fd);
            } else {
                print_err("cat: ");
                print_err(path_str);
                print_err(": no such file\n");
            }
        } else {
            // Empty path: read from stdin (fd 0).
            cat_file(fd);
        }
    } else {
        // No path: read from stdin (fd 0).
        cat_file(fd);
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
