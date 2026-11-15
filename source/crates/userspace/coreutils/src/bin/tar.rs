//! `tar` command implementation
//!
//! Archive utility for creating and extracting tar archives.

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
use log::{error, info};

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::{vec::Vec, string::String, format};

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const O_RDONLY: u32 = 0;
const O_WRONLY: u32 = 1;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o200;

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

fn vfs_open(path: &[u8], flags: u32, mode: u32) -> Result<i32, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_OPEN);
    let mut buf = [0u8; 48];
    let n = path.len().min(47);
    buf[..n].copy_from_slice(&path[..n]);
    m.write_bytes(0, &buf);
    m.set_u32(48, flags);
    m.set_u32(52, mode);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let r = m.get_u32(4) as i32;
    if r < 0 { Err(r) } else { Ok(r) }
}

fn vfs_close(fd: i32) -> Result<(), i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_CLOSE);
    m.set_u32(4, fd as u32);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    Ok(())
}

fn vfs_read(fd: i32, buf: &mut [u8]) -> Result<usize, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_READ);
    m.set_u32(4, fd as u32);
    m.set_u32(8, buf.len() as u32);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let n = m.get_u32(4) as i32;
    if n < 0 { Err(n) } else { Ok(n as usize) }
}

fn vfs_write(fd: i32, data: &[u8]) -> Result<usize, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_WRITE);
    m.set_u32(4, fd as u32);
    m.set_u32(8, data.len() as u32);
    m.write_bytes(12, data);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let n = m.get_u32(4) as i32;
    if n < 0 { Err(n) } else { Ok(n as usize) }
}

/// File metadata as returned by VFS_STAT.
#[derive(Debug, Default)]
struct FileStat {
    st_mode: u32,
    st_size: u64,
    st_mtime: u64,
}

/// Stat a path via VFS_STAT. msg[4] = path pointer, msg[8] = stat buffer
/// pointer (unused by the stub).
fn get_stat(path: &[u8]) -> Result<FileStat, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_STAT);
    m.set_u32(4, path.as_ptr() as u32);
    m.set_u32(8, 0);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let r = m.get_u32(4) as i32;
    if r < 0 { return Err(r); }
    Ok(FileStat {
        st_mode: m.get_u32(12),
        st_size: m.get_u64(32),
        st_mtime: m.get_u64(64),
    })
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

/// tar operation mode
#[derive(Debug, Clone, Copy, PartialEq)]
enum TarMode {
    /// Create archive
    Create,
    /// Extract archive
    Extract,
    /// List archive contents
    List,
    /// Append to archive
    Append,
    /// Update archive
    Update,
}

impl TarMode {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "-c" | "--create" => Some(TarMode::Create),
            "-x" | "--extract" | "--get" => Some(TarMode::Extract),
            "-t" | "--list" => Some(TarMode::List),
            "-r" | "--append" => Some(TarMode::Append),
            "-u" | "--update" => Some(TarMode::Update),
            _ => None,
        }
    }
}

/// tar options
#[derive(Debug)]
struct TarOptions {
    /// Operation mode
    mode: TarMode,
    /// Verbose mode
    verbose: bool,
    /// File to create/extract from
    archive_file: Option<Vec<u8>>,
    /// Compress with gzip
    gzip: bool,
    /// Follow symlinks
    follow_links: bool,
    /// Preserve permissions
    preserve: bool,
    /// Unlink before extraction
    unlink: bool,
}

impl TarOptions {
    pub fn new() -> Self {
        Self {
            mode: TarMode::List,
            verbose: false,
            archive_file: None,
            gzip: false,
            follow_links: false,
            preserve: false,
            unlink: false,
        }
    }
}

/// tar header structure (USTar format)
#[repr(C)]
#[derive(Debug)]
struct TarHeader {
    /// File name (100 bytes)
    name: [u8; 100],
    /// File mode (8 bytes)
    mode: [u8; 8],
    /// Owner UID (8 bytes)
    uid: [u8; 8],
    /// Owner GID (8 bytes)
    gid: [u8; 8],
    /// File size (12 bytes)
    size: [u8; 12],
    /// Modification time (12 bytes)
    mtime: [u8; 12],
    /// Checksum (8 bytes)
    checksum: [u8; 8],
    /// Link indicator (1 byte)
    link_indicator: u8,
    /// Linked file name (100 bytes)
    link_name: [u8; 100],
    /// Magic (6 bytes)
    magic: [u8; 6],
    /// Version (2 bytes)
    version: [u8; 2],
    /// Owner name (32 bytes)
    uname: [u8; 32],
    /// Group name (32 bytes)
    gname: [u8; 32],
    /// Device major (8 bytes)
    devmajor: [u8; 8],
    /// Device minor (8 bytes)
    devminor: [u8; 8],
    /// Prefix (155 bytes)
    prefix: [u8; 155],
    /// Padding to 512 bytes
    _padding: [u8; 12],
}

impl TarHeader {
    pub fn new() -> Self {
        Self {
            name: [0; 100],
            mode: [0; 8],
            uid: [0; 8],
            gid: [0; 8],
            size: [0; 12],
            mtime: [0; 12],
            checksum: [0; 8],
            link_indicator: 0,
            link_name: [0; 100],
            magic: *b"ustar\0",
            version: *b"00",
            uname: [0; 32],
            gname: [0; 32],
            devmajor: [0; 8],
            devminor: [0; 8],
            prefix: [0; 155],
            _padding: [0; 12],
        }
    }
    
    /// Get file name
    pub fn get_name(&self) -> &[u8] {
        let len = self.name.iter().position(|&c| c == 0).unwrap_or(100);
        &self.name[..len]
    }
    
    /// Set file name
    pub fn set_name(&mut self, name: &[u8]) {
        let len = name.len().min(99);
        self.name[..len].copy_from_slice(&name[..len]);
    }
    
    /// Get file size
    pub fn get_size(&self) -> u64 {
        let s = unsafe { core::str::from_utf8_unchecked(&self.size) };
        u64::from_str_radix(s.trim(), 8).unwrap_or(0)
    }
    
    /// Set file size
    pub fn set_size(&mut self, size: u64) {
        let s = format!("{:011o}", size);
        let len = s.len().min(11);
        self.size[..len].copy_from_slice(s.as_bytes());
    }
    
    /// Get modification time
    pub fn get_mtime(&self) -> u64 {
        let s = unsafe { core::str::from_utf8_unchecked(&self.mtime) };
        u64::from_str_radix(s.trim(), 8).unwrap_or(0)
    }
    
    /// Set modification time
    pub fn set_mtime(&mut self, mtime: u64) {
        let s = format!("{:011o}", mtime);
        let len = s.len().min(11);
        self.mtime[..len].copy_from_slice(s.as_bytes());
    }
    
    /// Get file mode
    pub fn get_mode(&self) -> u32 {
        let s = unsafe { core::str::from_utf8_unchecked(&self.mode) };
        u32::from_str_radix(s.trim(), 8).unwrap_or(0)
    }
    
    /// Set file mode
    pub fn set_mode(&mut self, mode: u32) {
        let s = format!("{:07o}", mode);
        let len = s.len().min(7);
        self.mode[..len].copy_from_slice(s.as_bytes());
    }

    /// Get owner uid (octal ASCII field)
    pub fn get_uid(&self) -> u32 {
        let s = unsafe { core::str::from_utf8_unchecked(&self.uid) };
        u32::from_str_radix(s.trim_end_matches(['\0', ' ']).trim_start(), 8).unwrap_or(0)
    }

    /// Get group gid (octal ASCII field)
    pub fn get_gid(&self) -> u32 {
        let s = unsafe { core::str::from_utf8_unchecked(&self.gid) };
        u32::from_str_radix(s.trim_end_matches(['\0', ' ']).trim_start(), 8).unwrap_or(0)
    }
    
    /// Get link indicator
    pub fn get_link_type(&self) -> char {
        match self.link_indicator {
            0 | b'0' => 'f', // Regular file
            b'1' => 'h',     // Hard link
            b'2' => 'l',     // Symbolic link
            b'3' => 'c',     // Character device
            b'4' => 'b',     // Block device
            b'5' => 'd',     // Directory
            b'6' => 'p',     // Named pipe
            _ => '?',
        }
    }
    
    /// Set link indicator
    pub fn set_link_type(&mut self, link_type: char) {
        match link_type {
            'f' | '0' => self.link_indicator = b'0',
            'h' | '1' => self.link_indicator = b'1',
            'l' | '2' => self.link_indicator = b'2',
            'c' | '3' => self.link_indicator = b'3',
            'b' | '4' => self.link_indicator = b'4',
            'd' | '5' => self.link_indicator = b'5',
            'p' | '6' => self.link_indicator = b'6',
            _ => self.link_indicator = b'0',
        }
    }
    
    /// Calculate checksum
    fn calculate_checksum(&self) -> u32 {
        let bytes = unsafe {
            core::slice::from_raw_parts(self as *const TarHeader as *const u8, 512)
        };
        
        let mut sum = 0u32;
        for &byte in bytes {
            sum += byte as u32;
        }
        
        // Subtract the checksum bytes themselves
        sum - self.checksum.iter().map(|&c| c as u32).sum::<u32>() + 32 * 8
    }
    
    /// Set checksum
    pub fn set_checksum(&mut self) {
        let sum = self.calculate_checksum();
        let s = format!("{:07o} ", sum);
        let len = s.len().min(7);
        self.checksum[..len].copy_from_slice(s.as_bytes());
    }
    
    /// Verify checksum
    pub fn verify_checksum(&self) -> bool {
        let sum = self.calculate_checksum();
        let s = unsafe { core::str::from_utf8_unchecked(&self.checksum) };
        let expected = u32::from_str_radix(s.trim(), 8).unwrap_or(0);
        sum == expected
    }
}

/// tar block size
const TAR_BLOCK_SIZE: usize = 512;
/// Number of zero blocks at end of archive
const TAR_END_BLOCKS: usize = 2;

/// Create tar archive
fn tar_create(options: &TarOptions, files: &[Vec<u8>]) -> i32 {
    let mut exit_code = 0;
    
    // Open archive file
    let archive = match &options.archive_file {
        Some(path) => {
            match vfs_open(path, O_CREAT | O_WRONLY | O_TRUNC, 0o644) {
                Ok(fd) => fd,
                Err(e) => {
                    error!("tar: cannot open '{}': {}", 
                        unsafe { core::str::from_utf8_unchecked(path) }, e);
                    return 1;
                }
            }
        }
        None => 1, // stdout
    };
    
    for file in files {
        if create_entry(archive, file, options.verbose) != 0 {
            exit_code = 1;
        }
    }
    
    // Write end blocks
    let zeros = [0u8; TAR_BLOCK_SIZE * TAR_END_BLOCKS];
    let _ = vfs_write(archive, &zeros);
    
    if archive != 1 {
        let _ = vfs_close(archive);
    }
    
    exit_code
}

/// Create a single entry in the archive
fn create_entry(archive: i32, path: &[u8], verbose: bool) -> i32 {
    // Get file stats
    let stat = match get_stat(path) {
        Ok(s) => s,
        Err(e) => {
            error!("tar: cannot stat '{}': {:?}", 
                unsafe { core::str::from_utf8_unchecked(path) }, e);
            return 1;
        }
    };
    
    // Build header
    let mut header = TarHeader::new();
    header.set_name(path);
    header.set_mode(stat.st_mode);
    header.set_size(stat.st_size as u64);
    header.set_mtime(stat.st_mtime as u64);
    header.set_checksum();
    
    // Write header
    let header_bytes = unsafe {
        core::slice::from_raw_parts(&header as *const TarHeader as *const u8, TAR_BLOCK_SIZE)
    };
    
    if vfs_write(archive, header_bytes).is_err() {
        return 1;
    }
    
    if verbose {
        write_line(unsafe { core::str::from_utf8_unchecked(path) });
    }
    
    // Write content if regular file
    if (stat.st_mode & 0o170000) == 0o100000 {
        let mut remaining = stat.st_size as usize;
        let mut buf = [0u8; 8192];
        
        let fd = match vfs_open(path, O_RDONLY, 0) {
            Ok(f) => f,
            Err(e) => {
                error!("tar: cannot open '{}': {}", 
                    unsafe { core::str::from_utf8_unchecked(path) }, e);
                return 1;
            }
        };
        
        while remaining > 0 {
            let to_read = remaining.min(buf.len());
            match vfs_read(fd, &mut buf[..to_read]) {
                Ok(n) => {
                    if n == 0 {
                        break;
                    }
                    let _ = vfs_write(archive, &buf[..n]);
                    remaining -= n;
                }
                Err(_) => break,
            }
        }
        
        let _ = vfs_close(fd);
        
        // Pad to block boundary
        let total_written = stat.st_size as usize;
        let padding = (TAR_BLOCK_SIZE - (total_written % TAR_BLOCK_SIZE)) % TAR_BLOCK_SIZE;
        if padding > 0 {
            let zeros = [0u8; TAR_BLOCK_SIZE];
            let _ = vfs_write(archive, &zeros[..padding]);
        }
    }
    
    0
}

/// Extract tar archive
fn tar_extract(options: &TarOptions) -> i32 {
    let mut exit_code = 0;
    
    // Open archive file
    let archive = match &options.archive_file {
        Some(path) => {
            match vfs_open(path, O_RDONLY, 0) {
                Ok(fd) => fd,
                Err(e) => {
                    error!("tar: cannot open '{}': {}", 
                        unsafe { core::str::from_utf8_unchecked(path) }, e);
                    return 1;
                }
            }
        }
        None => 0, // stdin
    };
    
    loop {
        // Read header
        let mut header_buf = [0u8; TAR_BLOCK_SIZE];
        let len = match vfs_read(archive, &mut header_buf) {
            Ok(l) => l,
            Err(_) => break,
        };
        
        if len < TAR_BLOCK_SIZE {
            break;
        }
        
        let header = unsafe {
            &*(header_buf.as_ptr() as *const TarHeader)
        };
        
        // Check for empty blocks
        if header.name[0] == 0 {
            break;
        }
        
        // Verify checksum
        if !header.verify_checksum() {
            error!("tar: checksum mismatch");
            exit_code = 1;
            continue;
        }
        
        let name = header.get_name();
        let size = header.get_size();
        
        if options.verbose {
            write_line(unsafe { core::str::from_utf8_unchecked(name) });
        }
        
        // Extract based on type
        match header.get_link_type() {
            'f' | '0' => {
                if extract_file(archive, name, size) != 0 {
                    exit_code = 1;
                }
            }
            'd' | '5' => {
                // Create directory
                // mkdir_recursive(name);
            }
            'l' | '2' => {
                // Create symlink
                // symlink(header.link_name.as_ptr() as *const i8, name.as_ptr() as *const i8);
            }
            _ => {}
        }
    }
    
    if archive != 0 {
        let _ = vfs_close(archive);
    }
    
    exit_code
}

/// Extract a file from the archive
fn extract_file(archive: i32, path: &[u8], size: u64) -> i32 {
    // Create parent directories if needed
    // create_parent_dirs(path);
    
    // Open destination file
    let fd = match vfs_open(path, O_CREAT | O_WRONLY | O_TRUNC, 0o644) {
        Ok(f) => f,
        Err(e) => {
            error!("tar: cannot create '{}': {}", 
                unsafe { core::str::from_utf8_unchecked(path) }, e);
            return 1;
        }
    };
    
    let mut remaining = size as usize;
    let mut buf = [0u8; 8192];
    
    while remaining > 0 {
        let to_read = remaining.min(buf.len());
        match vfs_read(archive, &mut buf[..to_read]) {
            Ok(n) => {
                if n == 0 {
                    break;
                }
                let _ = vfs_write(fd, &buf[..n]);
                remaining -= n;
            }
            Err(_) => break,
        }
    }
    
    let _ = vfs_close(fd);
    
    // Skip padding
    let total_read = size as usize;
    let padding = (TAR_BLOCK_SIZE - (total_read % TAR_BLOCK_SIZE)) % TAR_BLOCK_SIZE;
    if padding > 0 {
        let mut zeros = [0u8; TAR_BLOCK_SIZE];
        let _ = vfs_read(archive, &mut zeros[..padding]);
    }
    
    0
}

/// List tar archive contents
fn tar_list(options: &TarOptions) -> i32 {
    // Open archive file
    let archive = match &options.archive_file {
        Some(path) => {
            match vfs_open(path, O_RDONLY, 0) {
                Ok(fd) => fd,
                Err(e) => {
                    error!("tar: cannot open '{}': {}", 
                        unsafe { core::str::from_utf8_unchecked(path) }, e);
                    return 1;
                }
            }
        }
        None => 0, // stdin
    };
    
    loop {
        // Read header
        let mut header_buf = [0u8; TAR_BLOCK_SIZE];
        let len = match vfs_read(archive, &mut header_buf) {
            Ok(l) => l,
            Err(_) => break,
        };
        
        if len < TAR_BLOCK_SIZE {
            break;
        }
        
        let header = unsafe {
            &*(header_buf.as_ptr() as *const TarHeader)
        };
        
        // Check for empty blocks
        if header.name[0] == 0 {
            break;
        }
        
        let name = header.get_name();
        let size = header.get_size();
        let link_type = header.get_link_type();
        
        if options.verbose {
            write_str(&format!("{:o} {} {} ", header.get_mode(), header.get_uid(), header.get_gid()));
            write_str(&format!("{:>11} ", size));
            // Print date
            write_str("- ");
        }
        
        write_line(unsafe { core::str::from_utf8_unchecked(name) });
        
        // Skip file content
        let blocks = ((size as usize + TAR_BLOCK_SIZE - 1) / TAR_BLOCK_SIZE) * TAR_BLOCK_SIZE;
        let mut skip = [0u8; 8192];
        let mut remaining = blocks;
        
        while remaining > 0 {
            let to_skip = remaining.min(skip.len());
            let _ = vfs_read(archive, &mut skip[..to_skip]);
            remaining -= to_skip;
        }
    }
    
    if archive != 0 {
        let _ = vfs_close(archive);
    }
    
    0
}

/// Show usage information
fn show_usage() {
    write_line("tar: usage: tar [OPTION...] [FILE]...");
    write_line("");
    write_line("Options:");
    write_line("  -c, --create       Create a new archive");
    write_line("  -x, --extract      Extract files from archive");
    write_line("  -t, --list         List archive contents");
    write_line("  -r, --append       Append files to archive");
    write_line("  -v, --verbose      Verbosely list files");
    write_line("  -f, --file=ARCHIVE Use archive file");
    write_line("  -z, --gzip         Filter through gzip");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (TarOptions, Vec<Vec<u8>>) {
    let mut options = TarOptions::new();
    let mut files = Vec::new();
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        if arg_bytes[0] == b'-' {
            // Parse flags
            let flags = &arg_bytes[1..];
            
            for &flag in flags {
                match flag as char {
                    'c' => options.mode = TarMode::Create,
                    'x' => options.mode = TarMode::Extract,
                    't' => options.mode = TarMode::List,
                    'r' => options.mode = TarMode::Append,
                    'u' => options.mode = TarMode::Update,
                    'v' => options.verbose = true,
                    'z' => options.gzip = true,
                    'f' => {
                        // Get filename from next arg
                        if i + 1 < args.len() {
                            i += 1;
                            let next = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
                            options.archive_file = Some(next.to_bytes().to_vec());
                        }
                    }
                    'h' => {
                        show_usage();
                    }
                    '-' => {
                        if arg_bytes.starts_with(b"--help") {
                            show_usage();
                        } else if arg_bytes.starts_with(b"--create") {
                            options.mode = TarMode::Create;
                        } else if arg_bytes.starts_with(b"--extract") {
                            options.mode = TarMode::Extract;
                        } else if arg_bytes.starts_with(b"--list") {
                            options.mode = TarMode::List;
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
    
    let exit_code = match options.mode {
        TarMode::Create => tar_create(&options, &files),
        TarMode::Extract => tar_extract(&options),
        TarMode::List => tar_list(&options),
        _ => {
            show_usage();
            1
        }
    };
    
    exit(exit_code)
}
