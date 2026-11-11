//! `pwd` – print working directory.
//!
//! Queries the VFS for the current working directory via VFS_GETCWD and
//! prints the absolute path followed by a newline.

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

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::string::{String, ToString};
use alloc::vec;

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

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

fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

/// Query the VFS for the current working directory.
///
/// Sends `VFS_GETCWD` with a caller-provided buffer (ptr at msg[4], size at
/// msg[8]). The reply carries status at msg[4], the actual length at msg[8]
/// and errno at msg[12]. `ERANGE` (buffer too small) is handled by growing
/// the buffer and retrying.
fn get_cwd() -> Option<String> {
    let mut size: usize = 256;
    for _ in 0..4 {
        let buf = vec![0u8; size];
        let mut msg = RawMessage::zeroed();
        msg.set_m_type(callnr::VFS_GETCWD);
        msg.set_u32(4, buf.as_ptr() as u32);
        msg.set_u32(8, size as u32);

        if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
            return None;
        }

        let status = msg.get_u32(4) as i32;
        let errno = msg.get_u32(12) as i32;
        if status < 0 || errno != 0 {
            // ERANGE: buffer too small – grow and retry.
            if errno == Error::Range.errno() && size < 4096 {
                size *= 2;
                continue;
            }
            return None;
        }

        let len = msg.get_u32(8) as usize;
        let len = len.min(size);
        // The VFS copies the path into the caller's buffer.
        let end = buf[..len].iter().position(|&b| b == 0).unwrap_or(len);
        let s = core::str::from_utf8(&buf[..end]).ok()?;
        if s.is_empty() {
            return Some("/".to_string());
        } else {
            return Some(s.to_string());
        }
    }
    None
}

/// Parse options from message payload (-L logical / -P physical).
fn parse_args(payload: &[u8]) -> (bool, bool) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut logical = true;
    let mut physical = false;

    for arg in s.split_whitespace() {
        if arg == "-L" {
            logical = true;
            physical = false;
        } else if arg == "-P" {
            logical = false;
            physical = true;
        } else if arg == "--logical" {
            logical = true;
            physical = false;
        } else if arg == "--physical" {
            logical = false;
            physical = true;
        } else if arg == "--" {
            break;
        } else if arg.starts_with('-') && arg.len() > 1 {
            write_str("pwd: invalid option -- ");
            write_byte(arg.as_bytes()[1]);
            write_byte(b'\n');
            write_line("Usage: pwd [-L|-P] [--help]");
        }
    }

    (logical, physical)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 64];
    let msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (logical, _physical) = parse_args(&payload);

    if logical {
        // Try to get logical cwd (the stored path)
        if let Some(cwd) = get_cwd() {
            write_line(&cwd);
        } else {
            // Fallback: just print "/"
            write_line("/");
        }
    } else {
        // Physical path - would need to resolve symlinks
        // For now, same as logical
        if let Some(cwd) = get_cwd() {
            write_line(&cwd);
        } else {
            write_line("/");
        }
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
