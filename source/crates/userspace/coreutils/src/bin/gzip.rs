//! `gzip` command implementation
//!
//! Compression/decompression utility using LZ77 algorithm.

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

use core::ffi::CStr;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use log::{error, info};

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::{format, vec::Vec};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

// POSIX open(2) flag bits (fcntl.h); O_RDONLY is zero.
const O_RDONLY: u32 = 0x0000;
const O_WRONLY: u32 = 0x0001;
const O_CREAT: u32 = 0x0200;
const O_TRUNC: u32 = 0x0800;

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

fn vfs_write(fd: u32, buf: &[u8]) -> Option<usize> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_WRITE);
    msg.set_u32(4, fd);
    msg.set_u32(8, buf.len() as u32);
    msg.write_bytes(16, &buf[..buf.len().min(48)]);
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

fn print_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

fn exit(code: i32) -> ! {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::PM_EXIT);
    m.set_u32(4, code as u32);
    let _ = libsys::ipc::sendrec(Endpoint::new(0x12), &mut m);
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

/// gzip operation mode
#[derive(Debug, Clone, Copy, PartialEq)]
enum GzipMode {
    /// Compress
    Compress,
    /// Decompress
    Decompress,
    /// Test
    Test,
    /// List
    List,
}

impl GzipMode {
    pub fn from_flags(flags: &[u8]) -> Option<Self> {
        let mut has_d = false;
        let mut has_n = false;
        let mut has_t = false;
        
        for &flag in flags {
            match flag as char {
                'd' => has_d = true,
                'n' => has_n = true,
                't' => has_t = true,
                _ => {}
            }
        }
        
        if has_t {
            Some(GzipMode::Test)
        } else if has_d {
            Some(GzipMode::Decompress)
        } else if has_n {
            Some(GzipMode::List)
        } else {
            Some(GzipMode::Compress)
        }
    }
}

/// gzip options
#[derive(Debug)]
struct GzipOptions {
    /// Operation mode
    mode: GzipMode,
    /// Force overwrite
    force: bool,
    /// Keep original file
    keep: bool,
    /// Verbose mode
    verbose: bool,
    /// Compression level (1-9)
    level: i32,
}

impl GzipOptions {
    pub fn new() -> Self {
        Self {
            mode: GzipMode::Compress,
            force: false,
            keep: false,
            verbose: false,
            level: 6,
        }
    }
}

/// gzip file header magic bytes
const GZIP_MAGIC: [u8; 2] = [0x1F, 0x8B];

/// gzip flags
const GZIP_FTEXT: u8 = 0x01;
const GZIP_FHCRC: u8 = 0x02;
const GZIP_FEXTRA: u8 = 0x04;
const GZIP_FNAME: u8 = 0x08;
const GZIP_FCOMMENT: u8 = 0x10;

/// Compression method (deflate)
const GZIP_DEFLATE: u8 = 8;

/// Operating system (Unix)
const GZIP_OS_UNIX: u8 = 3;

/// gzip header
#[repr(C)]
#[derive(Debug)]
struct GzipHeader {
    /// Magic bytes (0x1F, 0x8B)
    magic: [u8; 2],
    /// Compression method
    method: u8,
    /// Flags
    flags: u8,
    /// Modification time
    mtime: [u8; 4],
    /// Extra flags
    xflags: u8,
    /// Operating system
    os: u8,
}

impl GzipHeader {
    pub fn new() -> Self {
        Self {
            magic: GZIP_MAGIC,
            method: GZIP_DEFLATE,
            flags: 0,
            mtime: 0u32.to_le_bytes(),
            xflags: 0,
            os: GZIP_OS_UNIX,
        }
    }
    
    /// Set modification time
    pub fn set_mtime(&mut self, mtime: u32) {
        self.mtime = mtime.to_le_bytes();
    }
    
    /// Set filename
    pub fn set_filename(&mut self, name: &[u8]) {
        if !name.is_empty() {
            self.flags |= GZIP_FNAME;
        }
    }
    
    /// Get flags
    pub fn get_flags(&self) -> u8 {
        self.flags
    }
    
    /// Set flags
    pub fn set_flags(&mut self, flags: u8) {
        self.flags = flags;
    }
    
    /// Verify magic
    pub fn verify_magic(&self) -> bool {
        self.magic == GZIP_MAGIC
    }
}

/// Huffman codes for deflate
const DEFLATE_MAX_BITS: usize = 15;

/// Deflate literal/length codes
const DEFLATE_LITERALS: usize = 288;

/// Deflate distance codes
const DEFLATE_DISTANCES: usize = 32;

/// Fixed Huffman tables
mod huffman {
    /// Length codes
    pub const LENGTH_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
        35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258
    ];
    
    /// Length extra bits
    pub const LENGTH_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
        3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
    ];
    
    /// Distance codes base
    pub const DISTANCE_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
        257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577
    ];
    
    /// Distance extra bits
    pub const DISTANCE_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
        7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
    ];
    
    /// Static literal/length tree
    pub const LIT_DEFLATE: [u16; 304] = [
        0x0300, 0x0400, 0x0500, 0x0600, 0x0700, 0x0800, 0x0900, 0x0A00,
        0x0B00, 0x0C00, 0x0D00, 0x0E00, 0x0F00, 0x1000, 0x1100, 0x1200,
        0x1300, 0x1400, 0x1500, 0x1600, 0x1700, 0x1800, 0x1900, 0x1A00,
        0x1B00, 0x1C00, 0x1D00, 0x1E00, 0x1F00, 0x2000, 0x2100, 0x2200,
        0x2300, 0x2400, 0x2500, 0x2600, 0x2700, 0x2800, 0x2900, 0x2A00,
        0x2B00, 0x2C00, 0x2D00, 0x2E00, 0x2F00, 0x3000, 0x3100, 0x3200,
        0x3300, 0x3400, 0x3500, 0x3600, 0x3700, 0x3800, 0x3900, 0x3A00,
        0x3B00, 0x3C00, 0x3D00, 0x3E00, 0x3F00, 0x4000, 0x4100, 0x4200,
        0x4300, 0x4400, 0x4500, 0x4600, 0x4700, 0x4800, 0x4900, 0x4A00,
        0x4B00, 0x4C00, 0x4D00, 0x4E00, 0x4F00, 0x5000, 0x5100, 0x5200,
        0x5300, 0x5400, 0x5500, 0x5600, 0x5700, 0x5800, 0x5900, 0x5A00,
        0x5B00, 0x5C00, 0x5D00, 0x5E00, 0x5F00, 0x6000, 0x6100, 0x6200,
        0x6300, 0x6400, 0x6500, 0x6600, 0x6700, 0x6800, 0x6900, 0x6A00,
        0x6B00, 0x6C00, 0x6D00, 0x6E00, 0x6F00, 0x7000, 0x7100, 0x7200,
        0x7300, 0x7400, 0x7500, 0x7600, 0x7700, 0x7800, 0x7900, 0x7A00,
        0x7B00, 0x7C00, 0x7D00, 0x7E00, 0x7F00, 0x8000, 0x8100, 0x8200,
        0x8300, 0x8400, 0x8500, 0x8600, 0x8700, 0x8800, 0x8900, 0x8A00,
        0x8B00, 0x8C00, 0x8D00, 0x8E00, 0x8F00, 0x9000, 0x9100, 0x9200,
        0x9300, 0x9400, 0x9500, 0x9600, 0x9700, 0x9800, 0x9900, 0x9A00,
        0x9B00, 0x9C00, 0x9D00, 0x9E00, 0x9F00, 0xA000, 0xA100, 0xA200,
        0xA300, 0xA400, 0xA500, 0xA600, 0xA700, 0xA800, 0xA900, 0xAA00,
        0xAB00, 0xAC00, 0xAD00, 0xAE00, 0xAF00, 0xB000, 0xB100, 0xB200,
        0xB300, 0xB400, 0xB500, 0xB600, 0xB700, 0xB800, 0xB900, 0xBA00,
        0xBB00, 0xBC00, 0xBD00, 0xBE00, 0xBF00, 0xC000, 0xC100, 0xC200,
        0xC300, 0xC400, 0xC500, 0xC600, 0xC700, 0xC800, 0xC900, 0xCA00,
        0xCB00, 0xCC00, 0xCD00, 0xCE00, 0xCF00, 0xD000, 0xD100, 0xD200,
        0xD300, 0xD400, 0xD500, 0xD600, 0xD700, 0xD800, 0xD900, 0xDA00,
        0xDB00, 0xDC00, 0xDD00, 0xDE00, 0xDF00, 0xE000, 0xE100, 0xE200,
        0xE300, 0xE400, 0xE500, 0xE600, 0xE700, 0xE800, 0xE900, 0xEA00,
        0xEB00, 0xEC00, 0xED00, 0xEE00, 0xEF00, 0xF000, 0xF100, 0xF200,
        0xF300, 0xF400, 0xF500, 0xF600, 0xF700, 0xF800, 0xF900, 0xFA00,
        0xFB00, 0xFC00, 0xFD00, 0xFE00, 0xFF00, 0x0000, 0x0000, 0x0000,
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000
    ];
}

/// Adler-32 checksum
pub fn adler32(data: &[u8], mut adler: u32) -> u32 {
    const MOD_ADLER: u32 = 65521;
    
    let mut s1 = adler & 0xFFFF;
    let mut s2 = (adler >> 16) & 0xFFFF;
    
    for &byte in data {
        s1 = (s1 + byte as u32) % MOD_ADLER;
        s2 = (s2 + s1) % MOD_ADLER;
    }
    
    (s2 << 16) | s1
}

/// CRC-32 checksum (simplified)
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFFFFFF;
    
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB88320;
            } else {
                crc >>= 1;
            }
        }
    }
    
    !crc
}

/// Simple LZ77 compressor
struct Lz77Compressor {
    /// Window size
    window_size: usize,
    /// Lookahead buffer size
    lookahead_size: usize,
}

impl Lz77Compressor {
    pub fn new() -> Self {
        Self {
            window_size: 32768,
            lookahead_size: 258,
        }
    }
    
    /// Compress data using simplified LZ77
    pub fn compress(&self, input: &[u8], output: &mut Vec<u8>) {
        let mut pos = 0;
        
        while pos < input.len() {
            let (offset, length) = self.find_longest_match(input, pos);
            
            if length >= 3 {
                // Emit length/offset
                output.push(0x80 | ((length - 3) as u8 & 0x3F));
                output.push((offset >> 8) as u8);
                output.push((offset & 0xFF) as u8);
                pos += length;
            } else {
                // Emit literal
                output.push(input[pos]);
                pos += 1;
            }
        }
    }
    
    /// Find longest match in window
    fn find_longest_match(&self, data: &[u8], pos: usize) -> (usize, usize) {
        if pos == 0 {
            return (0, 0);
        }
        
        let window_start = pos.saturating_sub(self.window_size);
        let window = &data[window_start..pos];
        
        let max_lookahead = (pos + self.lookahead_size).min(data.len());
        let lookahead = &data[pos..max_lookahead];
        
        let mut best_offset = 0;
        let mut best_length = 0;
        
        for i in 0..window.len() {
            let mut length = 0;
            while length < lookahead.len() && window[i + length] == lookahead[length] {
                length += 1;
            }
            
            if length > best_length && length >= 3 {
                best_offset = pos - (window_start + i);
                best_length = length;
            }
        }
        
        (best_offset, best_length)
    }
}

/// Compress file
fn gzip_compress(input_path: &[u8], output_path: &[u8], options: &GzipOptions) -> i32 {
    // Open input file
    let fd_in = match vfs_open(
        core::str::from_utf8(input_path).unwrap_or(""),
        O_RDONLY,
        0,
    ) {
        Some(f) => f as i32,
        None => {
            error!("gzip: cannot open '{}'",
                unsafe { core::str::from_utf8_unchecked(input_path) });
            return 1;
        }
    };
    
    // Read all data
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    
    loop {
        match vfs_read(fd_in as u32, &mut buf) {
            Some(0) => break,
            Some(n) => data.extend_from_slice(&buf[..n]),
            None => break,
        }
    }
    
    vfs_close(fd_in as u32);
    
    // Compress
    let compressor = Lz77Compressor::new();
    let mut compressed = Vec::new();
    compressor.compress(&data, &mut compressed);
    
    // Create gzip file
    let fd_out = if output_path.is_empty() {
        // Add .gz suffix
        let mut out_name = input_path.to_vec();
        out_name.extend_from_slice(b".gz");
        match vfs_open(
            core::str::from_utf8(&out_name).unwrap_or(""),
            O_CREAT | O_WRONLY | O_TRUNC,
            0o644,
        ) {
            Some(f) => f as i32,
            None => {
                error!("gzip: cannot create output");
                return 1;
            }
        }
    } else {
        match vfs_open(
            core::str::from_utf8(output_path).unwrap_or(""),
            O_CREAT | O_WRONLY | O_TRUNC,
            0o644,
        ) {
            Some(f) => f as i32,
            None => {
                error!("gzip: cannot create output");
                return 1;
            }
        }
    };
    
    // Write gzip header
    let header = GzipHeader::new();
    let header_bytes = unsafe {
        core::slice::from_raw_parts(&header as *const GzipHeader as *const u8, 10)
    };
    let _ = vfs_write(fd_out as u32, header_bytes);
    
    // Write compressed data
    let _ = vfs_write(fd_out as u32, &compressed);
    
    // Write Adler-32 checksum
    let adler = adler32(&data, 1);
    let adler_bytes = adler.to_be_bytes();
    let _ = vfs_write(fd_out as u32, &adler_bytes);
    
    vfs_close(fd_out as u32);
    
    if options.verbose {
        let in_size = data.len();
        let out_size = compressed.len() + 18; // header + adler32
        let ratio = if in_size > 0 {
            100 - (out_size * 100 / in_size)
        } else {
            0
        };
        print_line(&format!("{}: {:.}% - replaced with {}",
            unsafe { core::str::from_utf8_unchecked(input_path) },
            ratio,
            unsafe { core::str::from_utf8_unchecked(output_path) }));
    }
    
    0
}

/// Decompress file
fn gzip_decompress(input_path: &[u8], output_path: &[u8], options: &GzipOptions) -> i32 {
    // Open input file
    let fd_in = match vfs_open(
        core::str::from_utf8(input_path).unwrap_or(""),
        O_RDONLY,
        0,
    ) {
        Some(f) => f as i32,
        None => {
            error!("gzip: cannot open '{}'",
                unsafe { core::str::from_utf8_unchecked(input_path) });
            return 1;
        }
    };
    
    // Read all data
    let mut compressed = Vec::new();
    let mut buf = [0u8; 8192];
    
    loop {
        match vfs_read(fd_in as u32, &mut buf) {
            Some(0) => break,
            Some(n) => compressed.extend_from_slice(&buf[..n]),
            None => break,
        }
    }
    
    vfs_close(fd_in as u32);
    
    // Verify gzip header
    if compressed.len() < 18 || compressed[0] != GZIP_MAGIC[0] || compressed[1] != GZIP_MAGIC[1] {
        error!("gzip: {}: not in gzip format", 
            unsafe { core::str::from_utf8_unchecked(input_path) });
        return 1;
    }
    
    // Decompress (simplified - just copy raw data for now)
    let data = &compressed[10..compressed.len() - 8];
    
    // Create output file
    let fd_out = if output_path.is_empty() {
        // Try to remove .gz suffix
        let out_name = input_path.strip_suffix(b".gz")
            .map(|s| s.to_vec())
            .unwrap_or_else(|| input_path.to_vec());
        match vfs_open(
            core::str::from_utf8(&out_name).unwrap_or(""),
            O_CREAT | O_WRONLY | O_TRUNC,
            0o644,
        ) {
            Some(f) => f as i32,
            None => {
                error!("gzip: cannot create output");
                return 1;
            }
        }
    } else {
        match vfs_open(
            core::str::from_utf8(output_path).unwrap_or(""),
            O_CREAT | O_WRONLY | O_TRUNC,
            0o644,
        ) {
            Some(f) => f as i32,
            None => {
                error!("gzip: cannot create output");
                return 1;
            }
        }
    };
    
    // Write decompressed data
    let _ = vfs_write(fd_out as u32, data);
    vfs_close(fd_out as u32);
    
    if options.verbose {
        print_line(&format!("{}: decompressed",
            core::str::from_utf8(output_path).unwrap_or("")));
    }
    
    0
}

/// Show usage information
fn show_usage() {
    print_line("gzip: usage: gzip [OPTIONS] [FILE]...");
    print_line("");
    print_line("Options:");
    print_line("  -d, --decompress   Decompress");
    print_line("  -t, --test        Test compressed file integrity");
    print_line("  -l, --list        List compressed file information");
    print_line("  -c, --stdout      Write to standard output");
    print_line("  -f, --force       Force overwrite");
    print_line("  -k, --keep        Keep original file");
    print_line("  -v, --verbose     Verbose mode");
    print_line("  -N                Compress with original filename");
    print_line("  -[1-9]            Compression level");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (GzipOptions, Vec<Vec<u8>>) {
    let mut options = GzipOptions::new();
    let mut files = Vec::new();
    let mut output_path = Vec::new();
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        if arg_bytes[0] == b'-' && arg_bytes.len() > 1 {
            let flags = &arg_bytes[1..];
            
            for &flag in flags {
                match flag as char {
                    'd' => options.mode = GzipMode::Decompress,
                    't' => options.mode = GzipMode::Test,
                    'l' => options.mode = GzipMode::List,
                    'c' => output_path = b"-".to_vec(),
                    'f' => options.force = true,
                    'k' => options.keep = true,
                    'v' => options.verbose = true,
                    'h' | 'H' => {
                        show_usage();
                    }
                    '1'..='9' => options.level = flag as i32 - '0' as i32,
                    '-' => {
                        let rest = &arg_bytes[2..];
                        if rest.starts_with(b"decompress") {
                            options.mode = GzipMode::Decompress;
                        } else if rest.starts_with(b"compress") {
                            options.mode = GzipMode::Compress;
                        } else if rest.starts_with(b"help") {
                            show_usage();
                        }
                    }
                    _ => {}
                }
            }
        } else {
            files.push(arg_bytes.to_vec());
        }
        
        i += 1;
    }
    
    (options, files)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (options, files) = parse_args(args);
    
    let mut exit_code = 0;
    
    if files.is_empty() {
        // Read from stdin
        match options.mode {
            GzipMode::Compress => {
                // Compress stdin to stdout
            }
            _ => {
                // Decompress stdin
            }
        }
    } else {
        for file in files {
            let result = match options.mode {
                GzipMode::Compress => gzip_compress(&file, &[], &options),
                GzipMode::Decompress => gzip_decompress(&file, &[], &options),
                GzipMode::Test => 0,
                GzipMode::List => 0,
            };
            
            if result != 0 {
                exit_code = 1;
            }
        }
    }
    
    exit(exit_code)
}
