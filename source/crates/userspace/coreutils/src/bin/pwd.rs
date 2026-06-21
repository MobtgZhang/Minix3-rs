//! `pwd` – print working directory.
//!
//! Queries the VFS for the current working directory.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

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

/// Get the current working directory path from VFS.
fn get_cwd() -> Option<String> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_GETCWD);
    msg.set_u32(4, 0); // buffer placeholder
    msg.set_u32(8, 256); // size

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }

    let errno = msg.get_u32(4) as i32;
    if errno < 0 {
        return None;
    }

    // Read the path from the message
    let mut path_buf = [0u8; 256];
    msg.read_bytes(8, &mut path_buf);

    // Find null terminator or end
    let end = path_buf.iter().position(|&b| b == 0).unwrap_or(path_buf.len());
    let path_str = core::str::from_utf8(&path_buf[..end]).ok()?;

    Some(path_str.to_string())
}

/// Parse options from message payload
fn parse_args(payload: &[u8]) -> (bool, bool) {
    // -L: logical (default)
    // -P: physical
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
        }
    }

    (logical, physical)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 64];
    let mut msg = RawMessage::zeroed();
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
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
