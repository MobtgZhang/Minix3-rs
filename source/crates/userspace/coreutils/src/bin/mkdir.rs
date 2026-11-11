//! `mkdir` – make directories.
//!
//! Parses the path argument, calls VFS_MKDIR, and supports `-p` to create
//! parent directories as needed.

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

// VFS_LOOKUP is not part of the public callnr set.
const VFS_LOOKUP: u32 = 0x0009;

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

#[allow(dead_code)]
fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

fn print_err(s: &str) {
    write_str(s);
}

fn lookup(path: &str) -> Option<u32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_LOOKUP);
    m.set_u32(4, 1);
    m.set_u32(8, path.len() as u32);
    
    let mut buf = [0u8; 128];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(127);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(12, &buf);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return None;
    }
    
    let errno = m.get_u32(4) as i32;
    if errno != 0 {
        return None;
    }
    Some(m.get_u32(8))
}

/// Call VFS_MKDIR for a single path component with given mode.
fn vfs_mkdir(path: &str, mode: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_MKDIR);
    
    let mut buf = [0u8; 64];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(63);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(64, mode);
    msg.set_u32(68, 0);
    
    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return -5; // EIO
    }
    msg.get_u32(4) as i32
}

/// Create a directory and all parent directories if `-p` is given.
fn mkdir_all(path: &str, mode: u32) -> i32 {
    // First check if path already exists
    if lookup(path).is_some() {
        return -17; // EEXIST
    }

    let path_bytes = path.as_bytes();
    if path_bytes.is_empty() {
        return -22; // EINVAL
    }

    if path_bytes[0] != b'/' {
        // Relative path – mkdir directly.
        return vfs_mkdir(path, mode);
    }

    // Walk the path component by component, creating each.
    let mut i = 1;
    while i <= path_bytes.len() {
        // Find next '/' or end.
        let next_slash = path_bytes[i..]
            .iter()
            .position(|&b| b == b'/')
            .map(|p| i + p)
            .unwrap_or(path_bytes.len());

        if next_slash > i {
            let component = &path[..next_slash];
            if !component.is_empty() {
                // Check if already exists
                if lookup(component).is_some() {
                    // Already exists, skip
                } else {
                    let err = vfs_mkdir(component, mode);
                    // Ignore "already exists" error for -p.
                    if err < 0 && err != -17 && err != -20 {
                        return err;
                    }
                }
            }
        }
        i = next_slash + 1;
    }
    0
}

/// Parse mode argument
fn parse_mode(arg: &str) -> u32 {
    if arg.starts_with("0o") || arg.starts_with("0O") {
        // Octal mode
        let digits = &arg[2..];
        let mut mode: u32 = 0;
        for c in digits.chars() {
            if let Some(d) = c.to_digit(8) {
                mode = mode * 8 + d;
            } else {
                break;
            }
        }
        mode
    } else if arg.starts_with("0x") || arg.starts_with("0X") {
        // Hex mode
        let digits = &arg[2..];
        let mut mode: u32 = 0;
        for c in digits.chars() {
            if let Some(d) = c.to_digit(16) {
                mode = mode * 16 + d;
            } else {
                break;
            }
        }
        mode
    } else if let Ok(mode) = arg.parse::<u32>() {
        // Try as decimal first
        if mode > 0o777 {
            // Assume it's decimal representation of octal
            mode
        } else {
            // It's already octal representation as decimal digits
            mode
        }
    } else {
        0o755 // Default
    }
}

/// Look for `-p` flag, `-m mode` and a path in the message payload.
fn parse_args(payload: &[u8]) -> (bool, u32, &str) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut create_parents = false;
    let mut mode = 0o755;
    let mut path = "";
    let mut expect_mode = false;

    for arg in s.split_whitespace() {
        if expect_mode {
            mode = parse_mode(arg);
            expect_mode = false;
        } else if arg == "-p" || arg == "--parents" {
            create_parents = true;
        } else if arg == "-m" || arg == "--mode" {
            expect_mode = true;
        } else if !arg.starts_with('-') && path.is_empty() {
            path = arg;
        }
    }
    (create_parents, mode, path)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 128];
    let msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    let (parents, mode, path) = parse_args(&payload);

    if path.is_empty() {
        print_err("mkdir: missing operand\n");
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

    let err = if parents {
        mkdir_all(path, mode)
    } else {
        // Check if exists
        if lookup(path).is_some() {
            -17 // EEXIST
        } else {
            vfs_mkdir(path, mode)
        }
    };

    if err < 0 {
        print_err("mkdir: cannot create directory '");
        write_str(path);
        write_str("': ");
        match err {
            -1 => write_str("Operation not permitted"),
            -2 => write_str("No such file or directory"),
            -5 => write_str("I/O error"),
            -17 => write_str("File exists"),
            -20 => write_str("Not a directory"),
            -28 => write_str("No space left on device"),
            _ => write_str("Unknown error"),
        }
        write_str(" (");
        // Print error number
        let mut e = -err as u32;
        let mut buf = [0u8; 12];
        let mut i = 0;
        if e == 0 {
            buf[0] = b'0';
            i = 1;
        } else {
            while e > 0 {
                buf[i] = b'0' + (e % 10) as u8;
                e /= 10;
                i += 1;
            }
        }
        while i > 0 {
            i -= 1;
            write_byte(buf[i]);
        }
        write_str(")\n");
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
