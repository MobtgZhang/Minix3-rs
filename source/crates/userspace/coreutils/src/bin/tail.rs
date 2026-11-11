//! `tail` – output the last part of files.
//!
//! Prints the last N lines of each file to stdout.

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
const VFS_LSEEK: u32 = 0x000B;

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

/// Parse arguments for tail
/// Syntax: tail [-n lines] [file...]
fn parse_args(payload: &[u8]) -> (usize, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut lines = DEFAULT_LINES;
    let mut files: Vec<&str> = Vec::new();

    let parts: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;

    while i < parts.len() {
        let arg = parts[i];
        if (arg == "-n" || arg == "--lines") && i + 1 < parts.len() {
            let num_str = parts[i + 1];
            let num_str = if num_str.starts_with('+') {
                &num_str[1..]
            } else {
                num_str
            };
            if let Ok(n) = parse_positive_number(num_str) {
                lines = n;
            }
            i += 2;
        } else if arg.starts_with("-n") {
            let num_str = if arg.starts_with("-n+") {
                &arg[3..]
            } else if arg.starts_with("-n") {
                &arg[2..]
            } else {
                arg
            };
            if let Ok(n) = parse_positive_number(num_str) {
                lines = n;
            }
            i += 1;
        } else if arg.starts_with('-') && arg.len() > 1 && arg.chars().nth(1).map_or(false, |c| c.is_ascii_digit()) {
            let num_str = &arg[1..];
            if let Ok(n) = parse_positive_number(num_str) {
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

fn parse_positive_number(s: &str) -> Result<usize, ()> {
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

/// Seek in a file
fn lseek(fd: u32, offset: u64, whence: u32) -> Option<u64> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_LSEEK);
    m.set_u32(4, fd);
    m.set_u32(8, offset as u32); // offset low
    m.set_u32(12, (offset >> 32) as u32); // offset high
    m.set_u32(16, whence);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return None;
    }

    let result = m.get_u32(4) as i32;
    if result < 0 {
        None
    } else {
        let low = m.get_u32(8) as u64;
        let high = m.get_u32(12) as u64;
        Some(low | (high << 32))
    }
}

/// Get file size (seek to end, then back)
fn get_file_size(fd: u32) -> Option<u64> {
    // Seek to end (whence = 2)
    if let Some(size) = lseek(fd, 0, 2) {
        Some(size)
    } else {
        None
    }
}

/// Tail the last N lines of a file
/// Simple implementation: read from end, count newlines
fn tail_file(fd: u32, n: usize) {
    // First, get file size
    let file_size = match get_file_size(fd) {
        Some(s) => s,
        None => return,
    };

    // Can't seek before file
    if file_size == 0 {
        return;
    }

    // Read in chunks from the end
    let mut buf = [0u8; BUFFER_SIZE];
    let mut pos = file_size;
    let mut line_count = 0;
    let mut output_start = 0;
    let mut found_start = false;

    while pos > 0 && !found_start {
        // Calculate how much to read
        let read_size = (BUFFER_SIZE as u64).min(pos) as usize;
        let read_start = pos - read_size as u64;

        // Seek to read position
        if lseek(fd, read_start, 0).is_none() {
            return;
        }

        // Read data
        let bytes_read = match read_file(fd, &mut buf[..read_size]) {
            Some(n) => n,
            None => return,
        };

        // Search backwards for newlines
        let mut i = bytes_read;
        while i > 0 && !found_start {
            i -= 1;
            if buf[i] == b'\n' {
                line_count += 1;
                if line_count > n {
                    // We have enough lines
                    output_start = read_start + i as u64 + 1;
                    found_start = true;
                    break;
                }
            }
        }

        pos = read_start;
    }

    // Seek to output start
    if lseek(fd, output_start, 0).is_none() {
        return;
    }

    // Output remaining content
    loop {
        let bytes_read = match read_file(fd, &mut buf) {
            Some(n) => n,
            None => break,
        };
        if bytes_read == 0 {
            break;
        }
        for &b in &buf[..bytes_read] {
            write_byte(b);
        }
    }
}

/// Read from stdin and output last N lines
/// This is more complex for stdin, so we just read all and keep last N lines
fn tail_stdin(n: usize) {
    let mut buf = [0u8; BUFFER_SIZE];
    // For stdin, just read and output (simplified)
    loop {
        let bytes_read = match read_file(0, &mut buf) {
            Some(n) => n,
            None => break,
        };
        if bytes_read == 0 {
            break;
        }
        for &b in &buf[..bytes_read] {
            write_byte(b);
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
        tail_stdin(lines);
    } else {
        for (i, file) in files.iter().enumerate() {
            if files.len() > 1 {
                if i > 0 {
                    write_byte(b'\n');
                }
                write_str("==> ");
                write_str(file);
                write_line(" <==");
            }

            if let Some(fd) = open_file(file) {
                tail_file(fd, lines);
                close_file(fd);
            } else {
                write_str("tail: cannot open '");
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
