//! `head` – output the first part of files.
//!
//! Prints the first N lines of each file to stdout.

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
use alloc::vec::Vec;

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const VFS_OPEN: u32 = 0x0003;
const VFS_CLOSE: u32 = 0x0004;
const VFS_READ: u32 = 0x0005;

const DEFAULT_LINES: usize = 10;
const BUFFER_SIZE: usize = 4096;

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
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

/// Parse arguments for head
/// Syntax: head [-n lines] [file...]
fn parse_args(payload: &[u8]) -> (usize, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut lines = DEFAULT_LINES;
    let mut files: Vec<&str> = Vec::new();

    let parts: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;

    while i < parts.len() {
        let arg = parts[i];
        if (arg == "-n" || arg == "--lines") && i + 1 < parts.len() {
            // Parse number
            let num_str = parts[i + 1];
            if let Ok(n) = parse_number(num_str) {
                lines = n;
            }
            i += 2;
        } else if arg.starts_with("-n") {
            // -nlines format
            let num_str = &arg[2..];
            if let Ok(n) = parse_number(num_str) {
                lines = n;
            }
            i += 1;
        } else if arg.starts_with('-') && arg.len() > 1 {
            // -N format
            let num_str = &arg[1..];
            if let Ok(n) = parse_number(num_str) {
                lines = n;
            }
            i += 1;
        } else if !arg.starts_with('-') {
            files.push(arg);
            i += 1;
        } else {
            i += 1;
        }
    }

    (lines, files)
}

fn parse_number(s: &str) -> Result<usize, ()> {
    let mut n: usize = 0;
    for c in s.chars() {
        if c.is_ascii_digit() {
            n = n * 10 + (c as usize - '0' as usize);
        } else {
            return Err(());
        }
    }
    Ok(n)
}

/// Open a file
fn open_file(path: &str) -> Option<u32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_OPEN);
    let mut buf = [0u8; 48];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(0, &buf);
    m.set_u32(48, 0); // O_RDONLY
    m.set_u32(52, 0);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return None;
    }

    let result = m.get_u32(4) as i32;
    if result < 0 {
        None
    } else {
        Some(result as u32)
    }
}

/// Close a file
fn close_file(fd: u32) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_CLOSE);
    m.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut m);
}

/// Read from a file
fn read_file(fd: u32, buf: &mut [u8]) -> Option<usize> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_READ);
    m.set_u32(4, fd);
    m.set_u32(8, buf.len() as u32);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return None;
    }

    let n = m.get_u32(4) as i32;
    if n < 0 {
        None
    } else {
        Some(n as usize)
    }
}

/// Output first N lines of a file
fn head_file(fd: u32, n: usize) {
    let mut buf = [0u8; BUFFER_SIZE];
    let mut lines_printed = 0;
    let mut line_start = 0;

    loop {
        if lines_printed >= n {
            break;
        }

        let bytes_read = match read_file(fd, &mut buf) {
            Some(n) => n,
            None => break,
        };

        if bytes_read == 0 {
            break;
        }

        for i in 0..bytes_read {
            if buf[i] == b'\n' {
                // Print from line_start to i
                for j in line_start..=i {
                    write_byte(buf[j]);
                }
                lines_printed += 1;
                line_start = i + 1;

                if lines_printed >= n {
                    break;
                }
            }
        }

        // If we haven't printed anything yet and there's more data, keep reading
        if line_start > 0 && line_start < bytes_read {
            // Print remaining bytes from this buffer
            for i in line_start..bytes_read {
                write_byte(buf[i]);
            }
            line_start = 0;
        }
    }

    // Print trailing content if we haven't reached n lines
    if lines_printed < n && line_start > 0 {
        for i in line_start.. {
            if buf[i] == b'\n' {
                lines_printed += 1;
                if lines_printed >= n {
                    break;
                }
                write_byte(b'\n');
            }
        }
    }

    // Ensure we have a newline at the end
    let last_byte = buf[BUFFER_SIZE - 1];
    if last_byte != b'\n' && lines_printed < n {
        write_byte(b'\n');
    }
}

/// Read from stdin
fn head_stdin(n: usize) {
    let mut buf = [0u8; BUFFER_SIZE];
    let mut lines_printed = 0;

    // Read from fd 0 (stdin)
    let fd = 0u32;

    loop {
        if lines_printed >= n {
            break;
        }

        let bytes_read = match read_file(fd, &mut buf) {
            Some(n) => n,
            None => break,
        };

        if bytes_read == 0 {
            break;
        }

        for i in 0..bytes_read {
            write_byte(buf[i]);
            if buf[i] == b'\n' {
                lines_printed += 1;
                if lines_printed >= n {
                    break;
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (lines, files) = parse_args(&payload);

    if files.is_empty() {
        // Read from stdin
        head_stdin(lines);
    } else {
        for (i, file) in files.iter().enumerate() {
            if files.len() > 1 {
                // Print header for multiple files
                if i > 0 {
                    write_byte(b'\n');
                }
                write_str("==> ");
                write_str(file);
                write_line(" <==");
            }

            if let Some(fd) = open_file(file) {
                head_file(fd, lines);
                close_file(fd);
            } else {
                write_str("head: cannot open '");
                write_str(file);
                write_line("' for reading");
            }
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
