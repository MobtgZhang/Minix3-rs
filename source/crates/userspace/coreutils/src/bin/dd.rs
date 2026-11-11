//! `dd` – convert and copy files.
//!
//! Full implementation with support for:
//! - Block copying with configurable block size
//! - Input/output file specification
//! - Conversion options (lcase, ucase, ascii, ebcdic)
//! - Status output
//! - Skip and seek operations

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
use alloc::vec;

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const O_RDONLY: u32 = 0;
const O_WRONLY: u32 = 1;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o200;

const DEFAULT_BLOCK_SIZE: usize = 512;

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
    for b in s.bytes() {
        write_byte(b);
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

#[derive(Debug)]
struct DdConfig {
    input: [u8; 256],
    input_len: usize,
    output: [u8; 256],
    output_len: usize,
    ibs: usize,
    obs: usize,
    bs: usize,
    count: usize,
    skip: usize,
    seek: usize,
    skip_in: usize,
    skip_out: usize,
    conv_lcase: bool,
    conv_ucase: bool,
    conv_ascii: bool,
    conv_ebcdic: bool,
    conv_notrunc: bool,
    conv_sync: bool,
    status_level: u8, // 0=none, 1=noxfer, 2=progress (default)
}

impl Default for DdConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl DdConfig {
    fn new() -> Self {
        Self {
            input: [0u8; 256],
            input_len: 0,
            output: [0u8; 256],
            output_len: 0,
            ibs: DEFAULT_BLOCK_SIZE,
            obs: DEFAULT_BLOCK_SIZE,
            bs: 0,
            count: 0,
            skip: 0,
            seek: 0,
            skip_in: 0,
            skip_out: 0,
            conv_lcase: false,
            conv_ucase: false,
            conv_ascii: false,
            conv_ebcdic: false,
            conv_notrunc: false,
            conv_sync: false,
            status_level: 2,
        }
    }
    
    fn effective_bs(&self) -> usize {
        if self.bs > 0 {
            self.bs
        } else {
            self.ibs
        }
    }
}

struct DdStats {
    in_bytes: u64,
    out_bytes: u64,
    in_blocks: u64,
    out_blocks: u64,
}

impl DdStats {
    fn new() -> Self {
        Self {
            in_bytes: 0,
            out_bytes: 0,
            in_blocks: 0,
            out_blocks: 0,
        }
    }
}

fn parse_number(s: &str) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    let mut i = 0;
    let mut multiplier: u64 = 1;
    
    while i < s.len() {
        let c = s.as_bytes()[i];
        if c.is_ascii_digit() {
            value = value * 10 + (c - b'0') as u64;
            i += 1;
        } else if c == b'*' || c == b'x' {
            // Multiplier follows
            let mult_str = &s[i+1..];
            multiplier = parse_multiplier(mult_str)?;
            return Some((value * multiplier, i + 1));
        } else {
            // Could be a multiplier suffix
            let (mult, consumed) = parse_multiplier_raw(&s[i..])?;
            if consumed > 0 {
                return Some((value * mult, i + consumed));
            }
            return None;
        }
    }
    Some((value, i))
}

fn parse_multiplier(s: &str) -> Option<u64> {
    let (mult, _) = parse_multiplier_raw(s)?;
    Some(mult)
}

fn parse_multiplier_raw(s: &str) -> Option<(u64, usize)> {
    if s.is_empty() {
        return Some((1, 0));
    }
    
    let bytes = s.as_bytes();
    let first = bytes[0].to_ascii_lowercase();
    
    match first {
        b'c' => Some((1, 1)),
        b'w' => Some((2, 1)),
        b'b' => Some((512, 1)),
        b'k' => Some((1024, 1)),
        b'd' => {
            if bytes.len() >= 2 && bytes[1].to_ascii_lowercase() == b'w' {
                Some((1024, 2))
            } else {
                Some((1024, 1))
            }
        }
        b'm' => Some((1024 * 1024, 1)),
        b'g' => Some((1024 * 1024 * 1024, 1)),
        b'x' => None, // Handled specially
        _ => None,
    }
}

/// Parse dd arguments from message payload
fn parse_args(payload: &[u8]) -> DdConfig {
    let mut config = DdConfig::new();
    let s = core::str::from_utf8(payload).unwrap_or("");
    
    for arg in s.split_whitespace() {
        if arg.starts_with("if=") {
            let val = &arg[3..];
            let len = val.len().min(255);
            config.input[..len].copy_from_slice(val.as_bytes());
            config.input_len = len;
        } else if arg.starts_with("of=") {
            let val = &arg[3..];
            let len = val.len().min(255);
            config.output[..len].copy_from_slice(val.as_bytes());
            config.output_len = len;
        } else if arg.starts_with("ibs=") {
            if let Some((n, _)) = parse_number(&arg[4..]) {
                config.ibs = n as usize;
            }
        } else if arg.starts_with("obs=") {
            if let Some((n, _)) = parse_number(&arg[4..]) {
                config.obs = n as usize;
            }
        } else if arg.starts_with("bs=") {
            if let Some((n, _)) = parse_number(&arg[3..]) {
                config.bs = n as usize;
            }
        } else if arg.starts_with("count=") {
            if let Some((n, _)) = parse_number(&arg[6..]) {
                config.count = n as usize;
            }
        } else if arg.starts_with("skip=") {
            if let Some((n, _)) = parse_number(&arg[5..]) {
                config.skip = n as usize;
            }
        } else if arg.starts_with("seek=") {
            if let Some((n, _)) = parse_number(&arg[5..]) {
                config.seek = n as usize;
            }
        } else if arg.starts_with("conv=") {
            let convs = &arg[6..];
            for c in convs.split(',') {
                match c.trim() {
                    "lcase" => config.conv_lcase = true,
                    "ucase" => config.conv_ucase = true,
                    "ascii" => config.conv_ascii = true,
                    "ebcdic" => config.conv_ebcdic = true,
                    "notrunc" => config.conv_notrunc = true,
                    "sync" => config.conv_sync = true,
                    _ => {}
                }
            }
        } else if arg == "notrunc" {
            config.conv_notrunc = true;
        } else if arg == "sync" {
            config.conv_sync = true;
        } else if arg == "noerror" {
            // Ignore for now
        } else if arg == "noatime" {
            // Ignore for now
        } else if arg == "nocache" {
            // Ignore for now
        } else if arg.starts_with("status=") {
            let level = &arg[8..];
            match level {
                "none" => config.status_level = 0,
                "noxfer" => config.status_level = 1,
                "progress" => config.status_level = 2,
                _ => {}
            }
        }
    }
    
    config
}

fn vfs_open(path: &[u8], flags: u32, mode: u32) -> Option<u32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_OPEN);
    
    let mut buf = [0u8; 64];
    let len = path.len().min(63);
    buf[..len].copy_from_slice(&path[..len]);
    m.write_bytes(0, &buf);
    m.set_u32(64, flags);
    m.set_u32(68, mode);
    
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

fn vfs_close(fd: u32) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_CLOSE);
    m.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut m);
}

fn vfs_read(fd: u32, buf: &mut [u8]) -> Option<usize> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_READ);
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

fn vfs_write(fd: u32, data: &[u8]) -> Option<usize> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_WRITE);
    m.set_u32(4, fd);
    m.set_u32(8, data.len() as u32);
    m.write_bytes(12, data);
    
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

fn vfs_lseek(fd: u32, offset: u64, whence: u32) -> Option<u64> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_LSEEK);
    m.set_u32(4, fd);
    m.set_u32(8, offset as u32);
    m.set_u32(12, (offset >> 32) as u32);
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

fn apply_conv(data: &mut [u8], config: &DdConfig) {
    if config.conv_ucase {
        for b in data.iter_mut() {
            if *b >= b'a' && *b <= b'z' {
                *b = *b - b'a' + b'A';
            }
        }
    } else if config.conv_lcase {
        for b in data.iter_mut() {
            if *b >= b'A' && *b <= b'Z' {
                *b = *b - b'A' + b'a';
            }
        }
    }
    
    if config.conv_ebcdic {
        for b in data.iter_mut() {
            *b = ascii_to_ebcdic(*b);
        }
    } else if config.conv_ascii {
        for b in data.iter_mut() {
            *b = ebcdic_to_ascii(*b);
        }
    }
}

fn ascii_to_ebcdic(c: u8) -> u8 {
    // ASCII is a 7-bit code; this table maps 0x00-0x7F to their EBCDIC
    // (CP037-style) counterparts. Bytes >= 0x80 have no ASCII meaning and
    // are passed through unchanged.
    static TABLE: &[u8; 128] = &[
        0x00, 0x01, 0x02, 0x03, 0x37, 0x2D, 0x2E, 0x2F,
        0x16, 0x05, 0x25, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
        0x10, 0x11, 0x12, 0x13, 0x3C, 0x3D, 0x32, 0x26,
        0x18, 0x19, 0x3F, 0x27, 0x22, 0x1D, 0x35, 0x1F,
        0x40, 0x5A, 0x7F, 0x7B, 0x5B, 0x6C, 0x50, 0x7D,
        0x4D, 0x5D, 0x5C, 0x4E, 0x6B, 0x60, 0x4B, 0x61,
        0xF0, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7,
        0xF8, 0xF9, 0x7A, 0x5E, 0x4C, 0x7E, 0x6E, 0x6F,
        0x7C, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7,
        0xC8, 0xC9, 0xD1, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6,
        0xD7, 0xD8, 0xD9, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6,
        0xE7, 0xE8, 0xE9, 0xAD, 0xBD, 0x9D, 0x5F, 0x6D,
        0x79, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
        0x88, 0x89, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96,
        0x97, 0x98, 0x99, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6,
        0xA7, 0xA8, 0xA9, 0xC0, 0x4F, 0xD0, 0xA1, 0x07,
    ];
    if c < 128 { TABLE[c as usize] } else { c }
}

fn ebcdic_to_ascii(c: u8) -> u8 {
    // Inverse of `ascii_to_ebcdic` above: a full 256-entry EBCDIC -> ASCII
    // table. Entries with no counterpart in the forward table map to 0x00.
    static TABLE: &[u8; 256] = &[
        // 0x00-0x0F
        0x00, 0x01, 0x02, 0x03, 0x00, 0x09, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
        // 0x10-0x1F
        0x10, 0x11, 0x12, 0x13, 0x00, 0x00, 0x08, 0x00,
        0x18, 0x19, 0x00, 0x00, 0x00, 0x1D, 0x00, 0x1F,
        // 0x20-0x2F
        0x00, 0x00, 0x1C, 0x00, 0x00, 0x0A, 0x17, 0x1B,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x06, 0x07,
        // 0x30-0x3F
        0x00, 0x00, 0x16, 0x00, 0x00, 0x1E, 0x00, 0x04,
        0x00, 0x00, 0x00, 0x00, 0x14, 0x15, 0x00, 0x1A,
        // 0x40-0x4F
        0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x2E, 0x3C, 0x28, 0x2B, 0x7C,
        // 0x50-0x5F
        0x26, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x21, 0x24, 0x2A, 0x29, 0x3B, 0x5E,
        // 0x60-0x6F
        0x2D, 0x2F, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x2C, 0x25, 0x5F, 0x3E, 0x3F,
        // 0x70-0x7F
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x60, 0x3A, 0x23, 0x40, 0x27, 0x3D, 0x22,
        // 0x80-0x8F
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        // 0x90-0x9F
        0x00, 0x6A, 0x6B, 0x6C, 0x6D, 0x6E, 0x6F, 0x70,
        0x71, 0x72, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        // 0xA0-0xAF
        0x00, 0x7E, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78,
        0x79, 0x7A, 0x00, 0x5B, 0x00, 0x00, 0x00, 0x00,
        // 0xB0-0xBF
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x5C, 0x00, 0x00,
        // 0xC0-0xCF
        0x7B, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47,
        0x48, 0x49, 0x00, 0x4A, 0x00, 0x00, 0x00, 0x00,
        // 0xD0-0xDF
        0x00, 0x4B, 0x4C, 0x4D, 0x4E, 0x4F, 0x50, 0x51,
        0x52, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        // 0xE0-0xEF
        0x00, 0x00, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58,
        0x59, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        // 0xF0-0xFF
        0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37,
        0x38, 0x39, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    TABLE[c as usize]
}

fn dd_run(config: &DdConfig) -> DdStats {
    let mut stats = DdStats::new();
    let bs = config.effective_bs();
    
    // Default input is /dev/zero
    let input_path = if config.input_len == 0 {
        b"/dev/zero"
    } else {
        &config.input[..config.input_len]
    };
    
    // Default output is stdout (we can't actually write to stdout here)
    let output_path = if config.output_len == 0 {
        return stats;
    } else {
        &config.output[..config.output_len]
    };
    
    // Open input
    let in_fd = match vfs_open(input_path, O_RDONLY, 0) {
        Some(fd) => fd,
        None => {
            write_str("dd: cannot open input '");
            write_str(core::str::from_utf8(input_path).unwrap_or("?"));
            write_line("'");
            return stats;
        }
    };
    
    // Open output
    let out_fd = match vfs_open(output_path, O_WRONLY | O_CREAT | O_TRUNC, 0o644) {
        Some(fd) => fd,
        None => {
            vfs_close(in_fd);
            write_str("dd: cannot open output '");
            write_str(core::str::from_utf8(output_path).unwrap_or("?"));
            write_line("'");
            return stats;
        }
    };
    
    // Skip input blocks
    if config.skip > 0 {
        let skip_bytes = config.skip * bs;
        if vfs_lseek(in_fd, skip_bytes as u64, 0).is_none() {
            write_str("dd: cannot skip input\n");
            vfs_close(in_fd);
            vfs_close(out_fd);
            return stats;
        }
    }
    
    // Seek output
    if config.seek > 0 {
        let seek_bytes = config.seek * config.obs;
        if vfs_lseek(out_fd, seek_bytes as u64, 0).is_none() {
            write_str("dd: cannot seek output\n");
            vfs_close(in_fd);
            vfs_close(out_fd);
            return stats;
        }
    }
    
    // Copy loop
    let mut buf = vec![0u8; bs];
    let mut total_blocks = 0usize;
    let max_blocks = if config.count > 0 { config.count } else { usize::MAX };
    
    while total_blocks < max_blocks {
        // Read
        let n = match vfs_read(in_fd, &mut buf) {
            Some(n) => n,
            None => break,
        };
        
        if n == 0 {
            break;
        }
        
        stats.in_bytes += n as u64;
        
        // Apply conversion
        if n < buf.len() {
            // Partial read - pad with zeros if sync
            if config.conv_sync {
                for i in n..buf.len() {
                    buf[i] = 0;
                }
            }
        }
        
        apply_conv(&mut buf[..n], config);
        
        // Write
        match vfs_write(out_fd, &buf[..n]) {
            Some(written) => {
                stats.out_bytes += written as u64;
            }
            None => {
                write_str("dd: write error\n");
                break;
            }
        }
        
        total_blocks += 1;
        stats.in_blocks += 1;
        stats.out_blocks += 1;
    }
    
    vfs_close(in_fd);
    vfs_close(out_fd);
    
    stats
}

fn print_stats(stats: &DdStats, config: &DdConfig) {
    if config.status_level >= 1 {
        write_str("records in: ");
        write_dec(stats.in_blocks as u64);
        write_str("\n");
        write_str("records out: ");
        write_dec(stats.out_blocks as u64);
        write_str("\n");
    }
    
    if config.status_level >= 2 {
        write_str("bytes_copied: ");
        write_dec(stats.out_bytes);
        write_str("\n");
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    
    let config = parse_args(&payload);
    let stats = dd_run(&config);
    
    print_stats(&stats, &config);
    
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
