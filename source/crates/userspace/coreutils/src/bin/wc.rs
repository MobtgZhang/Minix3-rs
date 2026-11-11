//! `wc` – print newline, word, and byte counts.
//!
//! Counts lines, words, and characters in files.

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

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 24];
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

fn write_space() {
    write_byte(b' ');
}

/// Parse arguments for wc
/// Syntax: wc [-clw] [file...]
fn parse_args(payload: &[u8]) -> (bool, bool, bool, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut lines = true;
    let mut words = true;
    let mut chars = true;
    let mut files: Vec<&str> = Vec::new();

    for arg in s.split_whitespace() {
        if arg == "-c" || arg == "--bytes" || arg == "--chars" {
            lines = false;
            words = false;
            chars = true;
        } else if arg == "-l" || arg == "--lines" {
            lines = true;
            words = false;
            chars = false;
        } else if arg == "-w" || arg == "--words" {
            lines = false;
            words = true;
            chars = false;
        } else if arg.starts_with('-') && !arg.starts_with("--") {
            // Parse combined flags like -clw
            for c in arg.chars().skip(1) {
                match c {
                    'c' | 'm' => { lines = false; words = false; chars = true; }
                    'l' => { lines = true; words = false; chars = false; }
                    'w' => { lines = false; words = true; chars = false; }
                    _ => {}
                }
            }
        } else if !arg.starts_with('-') {
            files.push(arg);
        }
    }

    (lines, words, chars, files)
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

/// Count lines, words, and bytes in a file
fn count_file(fd: u32, show_lines: bool, show_words: bool, show_chars: bool) -> (u64, u64, u64) {
    let mut buf = [0u8; BUFFER_SIZE];
    let mut lines: u64 = 0;
    let mut words: u64 = 0;
    let mut chars: u64 = 0;
    let mut in_word = false;

    loop {
        let bytes_read = match read_file(fd, &mut buf) {
            Some(n) => n,
            None => break,
        };

        if bytes_read == 0 {
            break;
        }

        chars += bytes_read as u64;

        for i in 0..bytes_read {
            let b = buf[i];

            // Count newlines
            if b == b'\n' {
                lines += 1;
            }

            // Count words (sequence of non-space characters)
            if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
                in_word = false;
            } else if !in_word {
                words += 1;
                in_word = true;
            }
        }
    }

    // Ensure at least one line if file has content
    if chars > 0 && lines == 0 {
        lines = 1;
    }

    (lines, words, chars)
}

/// Print counts
fn print_counts(show_lines: bool, show_words: bool, show_chars: bool,
                lines: u64, words: u64, chars: u64, filename: Option<&str>) {
    if show_lines {
        write_dec(lines);
        write_space();
    }
    if show_words {
        write_dec(words);
        write_space();
    }
    if show_chars {
        write_dec(chars);
        write_space();
    }
    if let Some(name) = filename {
        write_str(name);
    }
    write_byte(b'\n');
}

/// Process a file
fn wc_file(path: &str, show_lines: bool, show_words: bool, show_chars: bool) {
    let fd = match open_file(path) {
        Some(fd) => fd,
        None => {
            write_str("wc: cannot open '");
            write_str(path);
            write_line("' for reading");
            return;
        }
    };

    let (lines, words, chars) = count_file(fd, show_lines, show_words, show_chars);
    close_file(fd);

    print_counts(show_lines, show_words, show_chars, lines, words, chars, Some(path));
}

/// Process stdin
fn wc_stdin(show_lines: bool, show_words: bool, show_chars: bool) {
    let (lines, words, chars) = count_file(0, show_lines, show_words, show_chars);
    print_counts(show_lines, show_words, show_chars, lines, words, chars, None);
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (show_lines, show_words, show_chars, files) = parse_args(&payload);

    // Default: show all if no flags specified
    let show_lines = if !show_lines && !show_words && !show_chars {
        true
    } else {
        show_lines
    };
    let show_words = if !show_lines && !show_words && !show_chars {
        true
    } else {
        show_words
    };
    let show_chars = if !show_lines && !show_words && !show_chars {
        true
    } else {
        show_chars
    };

    if files.is_empty() {
        wc_stdin(show_lines, show_words, show_chars);
    } else {
        let mut total_lines: u64 = 0;
        let mut total_words: u64 = 0;
        let mut total_chars: u64 = 0;

        for file in &files {
            let fd = match open_file(file) {
                Some(fd) => fd,
                None => continue,
            };

            let (lines, words, chars) = count_file(fd, show_lines, show_words, show_chars);
            close_file(fd);

            total_lines += lines;
            total_words += words;
            total_chars += chars;

            print_counts(show_lines, show_words, show_chars, lines, words, chars, Some(file));
        }

        // Print totals if multiple files
        if files.len() > 1 {
            print_counts(show_lines, show_words, show_chars, total_lines, total_words, total_chars, Some("total"));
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
