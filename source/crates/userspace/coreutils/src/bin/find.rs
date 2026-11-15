//! `find` command implementation
//!
//! Searches for files in a directory hierarchy.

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

/// File metadata as returned by VFS_STAT.
#[derive(Debug, Default)]
struct FileStat {
    st_mode: u32,
    st_size: u64,
    st_mtime: u64,
}

/// Open a directory via VFS_OPEN.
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

/// Read directory entries via VFS_READ. The reply carries the byte count at
/// slot 4; the buffer is not copied across IPC in this stub.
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

/// Stat a path via VFS_STAT. msg[4] = path pointer, msg[8] = stat buffer
/// pointer (unused by the stub).
fn get_stat(path: &[u8], _follow_links: bool) -> Result<FileStat, i32> {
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
    // Freestanding runtime: report the status best-effort to PM, then halt.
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

const MAX_PATH: usize = 4096;
const MAX_DEPTH: usize = 256;

/// Action to perform on matched files
#[derive(Debug, Clone, Copy)]
enum FindAction {
    /// Print the filename
    Print,
    /// Execute a command
    Exec,
    /// Print with format
    PrintF,
}

/// Find options
#[derive(Debug)]
struct FindOptions {
    /// Follow symlinks
    follow_links: bool,
    /// Case insensitive name matching
    ignore_case: bool,
    /// Max depth
    max_depth: usize,
    /// Print directories
    print_dirs: bool,
    /// Name pattern
    name: Option<Vec<u8>>,
    /// Type filter
    type_filter: Option<char>,
    /// Action
    action: FindAction,
}

impl FindOptions {
    pub fn new() -> Self {
        Self {
            follow_links: false,
            ignore_case: false,
            max_depth: MAX_DEPTH,
            print_dirs: false,
            name: None,
            type_filter: None,
            action: FindAction::Print,
        }
    }
}

/// Directory entry
struct DirEntry {
    /// Name
    name: Vec<u8>,
    /// Is directory
    is_dir: bool,
    /// Is file
    is_file: bool,
    /// Is symlink
    is_symlink: bool,
}

impl DirEntry {
    pub fn from_name(name: &[u8], stat: &FileStat) -> Self {
        let mode = stat.st_mode;
        Self {
            name: name.to_vec(),
            is_dir: (mode & 0o170000) == 0o040000,
            is_file: (mode & 0o170000) == 0o100000,
            is_symlink: (mode & 0o170000) == 0o120000,
        }
    }
}

/// Match a name against a pattern
fn match_name(name: &[u8], pattern: &Option<Vec<u8>>, ignore_case: bool) -> bool {
    match pattern {
        Some(p) => {
            if ignore_case {
                let name_lower: Vec<u8> = name.iter().map(|c| c.to_ascii_lowercase()).collect();
                let p_lower: Vec<u8> = p.iter().map(|c| c.to_ascii_lowercase()).collect();
                wildcard_match(&name_lower, &p_lower)
            } else {
                wildcard_match(name, p)
            }
        }
        None => true,
    }
}

/// Simple wildcard matching
fn wildcard_match(text: &[u8], pattern: &[u8]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    
    let mut ti = 0;
    let mut pi = 0;
    let mut star = None;
    let mut t_star = 0;
    
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == text[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star = Some(pi);
            t_star = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            t_star += 1;
            ti = t_star;
        } else {
            return false;
        }
    }
    
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    
    pi == pattern.len()
}

/// Check if entry matches type filter
fn match_type(entry: &DirEntry, filter: Option<char>) -> bool {
    match filter {
        Some('d') => entry.is_dir,
        Some('f') => entry.is_file,
        Some('l') => entry.is_symlink,
        Some('b') => false, // Block device
        Some('c') => false, // Char device
        Some('p') => false, // Pipe
        Some('s') => false, // Socket
        _ => true,
    }
}

/// Print a path
fn print_path(path: &[u8]) {
    let s = unsafe { core::str::from_utf8_unchecked(path) };
    // Remove trailing slash if present (except for root)
    let s = s.trim_end_matches('/');
    if s.is_empty() {
        write_str("/");
    } else {
        write_str(s);
    }
    write_line("");
}

/// Perform find operation recursively
fn find_recursive(
    dir_path: &[u8],
    depth: usize,
    options: &FindOptions,
) -> i32 {
    if depth >= options.max_depth {
        return 0;
    }
    
    // Open directory
    let dir_cstr = if dir_path.is_empty() || dir_path == b"." {
        b"."
    } else {
        dir_path
    };
    
    let fd = match vfs_open(dir_cstr, O_RDONLY, 0) {
        Ok(fd) => fd,
        Err(e) => {
            error!("find: cannot open '{}': {}", 
                unsafe { core::str::from_utf8_unchecked(dir_path) }, e);
            return -1;
        }
    };

    let mut entry_buf = [0u8; MAX_PATH + 256];
    let mut exit_code = 0;

    loop {
        // Read directory entry
        let len = match vfs_read(fd, &mut entry_buf) {
            Ok(l) => l,
            Err(_) => break, // End of directory
        };
        
        if len == 0 {
            break;
        }
        
        // Parse entry (simplified - in real impl would use getdents)
        let name = &entry_buf[..len.min(256)];
        if name.is_empty() || name[0] == b'.' && (len == 1 || name[1] == b'.' || len == 2) {
            continue;
        }
        
        // Build full path
        let mut full_path = dir_path.to_vec();
        if !full_path.is_empty() && full_path.last() != Some(&b'/') {
            full_path.push(b'/');
        }
        full_path.extend_from_slice(name);
        
        // Get file stats
        let stat = match get_stat(&full_path, options.follow_links) {
            Ok(s) => s,
            Err(_) => continue,
        };
        
        let entry = DirEntry::from_name(name, &stat);
        
        // Check type filter
        if !match_type(&entry, options.type_filter) {
            continue;
        }
        
        // Check name pattern
        if !match_name(&entry.name, &options.name, options.ignore_case) {
            continue;
        }
        
        // Print the match
        print_path(&full_path);
        
        // Recurse into directories
        if entry.is_dir {
            if find_recursive(&full_path, depth + 1, options) != 0 {
                exit_code = 1;
            }
        }
    }
    
    let _ = vfs_close(fd);
    exit_code
}

/// Show usage information
fn show_usage() {
    write_line("find: usage: find [path...] [expression]");
    write_line("");
    write_line("Options:");
    write_line("  -name PATTERN     Match file name (wildcards allowed)");
    write_line("  -type [dfsl]      Match by file type");
    write_line("  -maxdepth N       Descend at most N levels");
    write_line("  -follow           Follow symbolic links");
    write_line("  -print            Print filename (default)");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (Vec<Vec<u8>>, FindOptions) {
    let mut paths = Vec::new();
    let mut options = FindOptions::new();
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        match arg_bytes {
            b"-name" => {
                if i + 1 < args.len() {
                    let next = unsafe { CStr::from_ptr(args[i + 1] as *const core::ffi::c_char) };
                    options.name = Some(next.to_bytes().to_vec());
                    i += 1;
                }
            }
            b"-type" => {
                if i + 1 < args.len() {
                    let next = unsafe { CStr::from_ptr(args[i + 1] as *const core::ffi::c_char) };
                    let t = next.to_bytes();
                    if !t.is_empty() {
                        options.type_filter = Some(t[0] as char);
                    }
                    i += 1;
                }
            }
            b"-maxdepth" => {
                if i + 1 < args.len() {
                    let next = unsafe { CStr::from_ptr(args[i + 1] as *const core::ffi::c_char) };
                    if let Ok(s) = core::str::from_utf8(next.to_bytes()) {
                        if let Ok(n) = s.parse::<usize>() {
                            options.max_depth = n;
                        }
                    }
                    i += 1;
                }
            }
            b"-follow" => {
                options.follow_links = true;
            }
            b"-print" => {
                options.action = FindAction::Print;
            }
            b"-help" | b"--help" => {
                show_usage();
            }
            _ => {
                if arg_bytes[0] == b'-' {
                    // Unknown option
                } else {
                    paths.push(arg_bytes.to_vec());
                }
            }
        }
        
        i += 1;
    }
    
    // Default to current directory
    if paths.is_empty() {
        paths.push(b".".to_vec());
    }
    
    (paths, options)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    // Skip argv[0]
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (paths, options) = parse_args(args);
    
    let mut exit_code = 0;
    
    for path in &paths {
        if paths.len() > 1 {
            write_str(unsafe { core::str::from_utf8_unchecked(path) });
            write_byte(b'\n');
        }
        
        if find_recursive(path, 0, &options) != 0 {
            exit_code = 1;
        }
    }
    
    exit(exit_code)
}
