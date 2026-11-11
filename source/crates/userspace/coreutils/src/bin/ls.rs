//! `ls` – list directory contents.
//!
//! Full implementation with support for:
//! - Directory listing
//! - Various display options
//! - Long format (-l)
//! - Hidden files (-a)
//! - Recursive listing (-R)
//! - Human-readable sizes (-h)
//! - Sort options (-t, -S, -r)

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
use alloc::{vec::Vec, format};

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

// VFS_LOOKUP is not part of the public callnr set; mirror the local convention
// used by other userspace utilities.
const VFS_LOOKUP: u32 = 0x0009;

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFDIR: u32 = 0o040000;
const S_IFCHR: u32 = 0o020000;
const S_IFBLK: u32 = 0o060000;
const S_IFIFO: u32 = 0o010000;
const S_IFLNK: u32 = 0o120000;
const S_IFSOCK: u32 = 0o140000;

#[allow(dead_code)]
const S_IRWXU: u32 = 0o700;
const S_IRUSR: u32 = 0o400;
const S_IWUSR: u32 = 0o200;
const S_IXUSR: u32 = 0o100;
const S_IRGRP: u32 = 0o040;
const S_IWGRP: u32 = 0o020;
const S_IXGRP: u32 = 0o010;
const S_IROTH: u32 = 0o004;
const S_IWOTH: u32 = 0o002;
const S_IXOTH: u32 = 0o001;

#[derive(Debug, Default)]
struct LsConfig {
    show_all: bool,       // -a: show hidden files
    long_format: bool,     // -l: long format
    recursive: bool,       // -R: recursive
    human_readable: bool,  // -h: human readable sizes
    sort_by_name: bool,    // default
    sort_by_size: bool,    // -S: sort by size
    sort_by_time: bool,    // -t: sort by time
    reverse: bool,         // -r: reverse order
    classify: bool,        // -F: classify (append / * @ etc)
    color: bool,           // --color: color output
}

impl LsConfig {
    fn new() -> Self {
        Self::default()
    }
}

fn parse_args(payload: &[u8]) -> (LsConfig, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut config = LsConfig::new();
    let mut paths: Vec<&str> = Vec::new();
    let mut i = 0;
    let bytes = s.as_bytes();
    
    while i < bytes.len() {
        // Skip whitespace
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\n' || bytes[i] == b'\r') {
            i += 1;
        }
        
        if i >= bytes.len() {
            break;
        }
        
        // Check if it's an option
        if bytes[i] == b'-' && i + 1 < bytes.len() {
            i += 1;
            
            // Handle -- options
            if bytes[i] == b'-' {
                i += 1;
                // Parse long options
                let start = i;
                while i < bytes.len() && bytes[i] != b' ' && bytes[i] != b'\t' && bytes[i] != b'\n' {
                    i += 1;
                }
                let opt = &s[start..i];
                
                match opt {
                    "all" => config.show_all = true,
                    "almost-all" => config.show_all = true,
                    "long" | "l" => config.long_format = true,
                    "recursive" | "R" => config.recursive = true,
                    "human-readable" | "h" => config.human_readable = true,
                    "sort-size" | "S" => config.sort_by_size = true,
                    "sort-time" | "t" => config.sort_by_time = true,
                    "reverse" | "r" => config.reverse = true,
                    "classify" | "F" => config.classify = true,
                    "color" => config.color = true,
                    "no-color" => config.color = false,
                    _ => {}
                }
                continue;
            }
            
            // Parse short options
            while i < bytes.len() && bytes[i] != b' ' && bytes[i] != b'\t' && bytes[i] != b'\n' {
                let c = bytes[i];
                i += 1;
                
                match c {
                    b'a' => config.show_all = true,
                    b'A' => config.show_all = true, // Almost all (exclude . and ..)
                    b'l' => config.long_format = true,
                    b'R' => config.recursive = true,
                    b'h' => config.human_readable = true,
                    b'S' => { config.sort_by_size = true; config.sort_by_name = false; }
                    b't' => { config.sort_by_time = true; config.sort_by_name = false; }
                    b'r' => config.reverse = true,
                    b'F' => config.classify = true,
                    b'1' => {} // Single column (default)
                    b'C' => {} // Multi-column (default)
                    b'-' => {} // End of options
                    _ => {}
                }
            }
        } else {
            // It's a path
            let start = i;
            while i < bytes.len() && bytes[i] != b' ' && bytes[i] != b'\t' && bytes[i] != b'\n' {
                i += 1;
            }
            let path = &s[start..i];
            if !path.is_empty() {
                paths.push(path);
            }
        }
    }
    
    if paths.is_empty() {
        paths.push(".");
    }
    
    (config, paths)
}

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

fn do_stat(inode: u32) -> Option<FileStat> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_STAT);
    m.set_u32(4, inode);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return None;
    }
    
    let errno = m.get_u32(4) as i32;
    if errno < 0 {
        return None;
    }
    
    // The VFS stat reply skeleton stores: st_mode u32(12), st_nlink u32(16),
    // st_size u64(32), st_mtime u64(64).  Parse st_nlink from the reply.
    Some(FileStat {
        mode: m.get_u32(12),
        nlink: m.get_u32(16),
        size: m.get_u64(32),
        mtime: m.get_u64(64),
    })
}

fn getdents(inode: u32) -> Vec<DirEntry> {
    let mut entries = Vec::new();
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_GETDENTS);
    m.set_u32(4, inode);
    m.set_u32(8, 0);
    m.set_u32(12, 4096);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return entries;
    }
    
    let errno = m.get_u32(4) as i32;
    if errno < 0 {
        return entries;
    }
    
    let count = m.get_u32(8) as usize;
    if count == 0 {
        return entries;
    }
    
    let mut data = [0u8; 4096];
    m.read_bytes(12, &mut data);
    
    let mut pos = 0;
    while pos + 8 < count {
        let inode = u32::from_le_bytes([data[pos], data[pos+1], data[pos+2], data[pos+3]]);
        let reclen = u16::from_le_bytes([data[pos+12], data[pos+13]]);
        let name_len = data[pos+14];
        
        if reclen as usize > 15 && name_len > 0 && (name_len as usize) < 256 {
            let mut entry = DirEntry {
                inode,
                reclen,
                name_len,
                name: [0u8; 256],
            };
            entry.name[..name_len as usize].copy_from_slice(&data[pos+15..pos+15+name_len as usize]);
            entries.push(entry);
        }
        
        if reclen == 0 {
            break;
        }
        pos += reclen as usize;
    }
    
    entries
}

#[derive(Debug)]
struct FileStat {
    mode: u32,
    /// Link count, parsed from the VFS stat reply (st_nlink).
    nlink: u32,
    size: u64,
    mtime: u64,
}

impl FileStat {
    fn is_dir(&self) -> bool {
        (self.mode & S_IFMT) == S_IFDIR
    }
    
    fn is_reg(&self) -> bool {
        (self.mode & S_IFMT) == S_IFREG
    }
    
    fn is_lnk(&self) -> bool {
        (self.mode & S_IFMT) == S_IFLNK
    }
    
    fn is_chr(&self) -> bool {
        (self.mode & S_IFMT) == S_IFCHR
    }
    
    fn is_blk(&self) -> bool {
        (self.mode & S_IFMT) == S_IFBLK
    }
    
    fn is_fifo(&self) -> bool {
        (self.mode & S_IFMT) == S_IFIFO
    }
    
    fn is_sock(&self) -> bool {
        (self.mode & S_IFMT) == S_IFSOCK
    }
    
    fn file_type_char(&self) -> u8 {
        match self.mode & S_IFMT {
            S_IFREG => b'-',
            S_IFDIR => b'd',
            S_IFCHR => b'c',
            S_IFBLK => b'b',
            S_IFIFO => b'p',
            S_IFLNK => b'l',
            S_IFSOCK => b's',
            _ => b'?',
        }
    }
    
    fn perms_str(&self) -> [u8; 9] {
        let mode = self.mode & 0o777;
        let mut s = [b'-'; 9];
        
        if mode & S_IRUSR != 0 { s[0] = b'r'; }
        if mode & S_IWUSR != 0 { s[1] = b'w'; }
        if mode & S_IXUSR != 0 { s[2] = b'x'; }
        if mode & S_IRGRP != 0 { s[3] = b'r'; }
        if mode & S_IWGRP != 0 { s[4] = b'w'; }
        if mode & S_IXGRP != 0 { s[5] = b'x'; }
        if mode & S_IROTH != 0 { s[6] = b'r'; }
        if mode & S_IWOTH != 0 { s[7] = b'w'; }
        if mode & S_IXOTH != 0 { s[8] = b'x'; }
        
        s
    }
    
    fn classify_suffix(&self) -> &'static str {
        if self.is_dir() {
            "/"
        } else if self.is_lnk() {
            "@"
        } else if self.is_fifo() {
            "|"
        } else if self.is_sock() {
            "="
        } else if self.is_reg() && (self.mode & S_IXUSR) != 0 {
            "*"
        } else {
            ""
        }
    }
}

struct DirEntry {
    inode: u32,
    #[allow(dead_code)]
    reclen: u16,
    name_len: u8,
    name: [u8; 256],
}

struct EntryInfo<'a> {
    name: &'a str,
    #[allow(dead_code)]
    inode: u32,
    stat: Option<FileStat>,
}

fn format_size(size: u64, human: bool) -> [u8; 8] {
    let mut s = [b' '; 8];
    
    if human {
        if size < 1024 {
            let n = size as u32;
            if n < 10 {
                s[0] = b'0' + n as u8;
                s[1] = b'B';
            } else {
                s[0] = b'0' + (n / 10) as u8;
                s[1] = b'0' + (n % 10) as u8;
                s[2] = b'B';
            }
        } else if size < 1024 * 1024 {
            let kb = size / 1024;
            let kb = kb as u32;
            if kb < 100 {
                s[0] = b'0' + (kb / 10) as u8;
                s[1] = b'.';
                s[2] = b'0' + (kb % 10) as u8;
                s[3] = b'K';
            } else {
                s[0] = b'0' + (kb / 100) as u8;
                s[1] = b'0' + ((kb / 10) % 10) as u8;
                s[2] = b'0' + (kb % 10) as u8;
                s[3] = b'K';
            }
        } else if size < 1024 * 1024 * 1024 {
            let mb = size / (1024 * 1024);
            let mb = mb as u32;
            if mb < 100 {
                s[0] = b'0' + (mb / 10) as u8;
                s[1] = b'.';
                s[2] = b'0' + (mb % 10) as u8;
                s[3] = b'M';
            } else {
                s[0] = b'0' + (mb / 100) as u8;
                s[1] = b'0' + ((mb / 10) % 10) as u8;
                s[2] = b'0' + (mb % 10) as u8;
                s[3] = b'M';
            }
        } else {
            let gb = size / (1024 * 1024 * 1024);
            s[0] = b'0' + gb as u8;
            s[1] = b'G';
        }
    } else {
        let mut n = size as u64;
        let mut pos = 7;
        if n == 0 {
            s[pos] = b'0';
        } else {
            while n > 0 && pos > 0 {
                s[pos] = b'0' + (n % 10) as u8;
                n /= 10;
                pos -= 1;
            }
        }
    }
    
    s
}

fn format_dec(mut n: u32) -> [u8; 6] {
    let mut s = [b' '; 6];
    if n == 0 {
        s[5] = b'0';
        return s;
    }
    let mut pos = 5;
    while n > 0 && pos > 0 {
        s[pos] = b'0' + (n % 10) as u8;
        n /= 10;
        pos -= 1;
    }
    s
}

fn print_entry_long(name: &str, stat: &FileStat, config: &LsConfig) {
    // File type and permissions
    write_byte(stat.file_type_char());
    let perms = stat.perms_str();
    for p in &perms {
        write_byte(*p);
    }
    write_str("  ");
    
    // Number of links, from the stat reply.
    let links = format_dec(stat.nlink);
    for b in &links {
        if *b != b' ' {
            write_byte(*b);
        }
    }
    write_str("  ");
    
    // Size
    let size_str = format_size(stat.size, config.human_readable);
    for b in &size_str {
        if *b != b' ' {
            write_byte(*b);
        }
    }
    write_str("  ");
    
    // Name
    print_name(name, stat, config);
    
    // Classify suffix
    if config.classify {
        write_str(stat.classify_suffix());
    }
    
    write_line("");
}

fn print_name(name: &str, stat: &FileStat, config: &LsConfig) {
    if config.color {
        if stat.is_dir() {
            write_str("\x1b[1;34m");  // Bold blue
        } else if stat.is_lnk() {
            write_str("\x1b[36m");    // Cyan
        } else if stat.is_reg() && (stat.mode & S_IXUSR) != 0 {
            write_str("\x1b[32m");     // Green for executable
        } else if stat.is_chr() || stat.is_blk() {
            write_str("\x1b[33;1m");   // Bold yellow for devices
        } else if stat.is_fifo() || stat.is_sock() {
            write_str("\x1b[35m");     // Magenta for FIFO/socket
        }
        write_str(name);
        write_str("\x1b[0m");
    } else {
        write_str(name);
    }
}

fn list_dir(path: &str, config: &LsConfig) {
    let inode = if path.is_empty() || path == "." {
        1 // root inode
    } else {
        match lookup(path) {
            Some(i) => i,
            None => {
                write_str("ls: cannot access '");
                write_str(path);
                write_line("': No such file or directory");
                return;
            }
        }
    };
    
    let entries = getdents(inode);
    
    let mut infos: Vec<EntryInfo> = Vec::new();
    
    for entry in &entries {
        let name = match core::str::from_utf8(&entry.name[..entry.name_len as usize]) {
            Ok(n) => n,
            Err(_) => continue,
        };
        
        // Filter hidden files
        if !config.show_all && name.starts_with('.') {
            continue;
        }
        
        // Filter . and .. unless -a
        if !config.show_all && (name == "." || name == "..") {
            continue;
        }
        
        let stat = do_stat(entry.inode);
        infos.push(EntryInfo {
            name,
            inode: entry.inode,
            stat,
        });
    }
    
    // Sort
    if config.sort_by_size {
        infos.sort_by(|a, b| {
            let a_size = a.stat.as_ref().map(|s| s.size).unwrap_or(0);
            let b_size = b.stat.as_ref().map(|s| s.size).unwrap_or(0);
            b_size.cmp(&a_size)
        });
    } else if config.sort_by_time {
        infos.sort_by(|a, b| {
            let a_time = a.stat.as_ref().map(|s| s.mtime).unwrap_or(0);
            let b_time = b.stat.as_ref().map(|s| s.mtime).unwrap_or(0);
            b_time.cmp(&a_time)
        });
    } else {
        infos.sort_by(|a, b| {
            // Directories first, then by name
            let a_is_dir = a.stat.as_ref().map(|s| s.is_dir()).unwrap_or(false);
            let b_is_dir = b.stat.as_ref().map(|s| s.is_dir()).unwrap_or(false);
            
            if a_is_dir != b_is_dir {
                if a_is_dir { core::cmp::Ordering::Less } else { core::cmp::Ordering::Greater }
            } else {
                a.name.cmp(b.name)
            }
        });
    }
    
    if config.reverse {
        infos.reverse();
    }
    
    // Print entries
    if config.long_format {
        for info in &infos {
            if let Some(ref stat) = info.stat {
                print_entry_long(info.name, stat, config);
            } else {
                write_line(info.name);
            }
        }
    } else {
        let mut col = 0u32;
        let cols = 3u32;
        
        for info in &infos {
            print_name(info.name, info.stat.as_ref().unwrap_or(&FileStat { mode: 0, size: 0, mtime: 0, nlink: 1 }), config);
            
            if config.classify {
                if let Some(ref stat) = info.stat {
                    write_str(stat.classify_suffix());
                }
            }
            
            write_str("  ");
            col += 1;
            if col >= cols {
                write_line("");
                col = 0;
            }
        }
        
        if col != 0 {
            write_line("");
        }
    }
}

fn list_path(path: &str, config: &LsConfig) {
    if config.recursive {
        write_str(path);
        write_line(":");
    }
    
    list_dir(path, config);
    
    if config.recursive {
        let inode = if path.is_empty() || path == "." {
            1
        } else {
            match lookup(path) {
                Some(i) => i,
                None => return,
            }
        };
        
        let entries = getdents(inode);
        
        for entry in &entries {
            let name = match core::str::from_utf8(&entry.name[..entry.name_len as usize]) {
                Ok(n) => n,
                Err(_) => continue,
            };
            
            if !config.show_all && name.starts_with('.') {
                continue;
            }
            
            if name == "." || name == ".." {
                continue;
            }
            
            if let Some(ref stat) = do_stat(entry.inode) {
                if stat.is_dir() {
                    let new_path = if path.ends_with('/') || path.is_empty() || path == "." {
                        format!("{}{}", if path.is_empty() || path == "." { "" } else { path }, name)
                    } else {
                        format!("{}/{}", path, name)
                    };
                    write_line("");
                    list_path(&new_path, config);
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    
    let (config, paths) = parse_args(&payload);
    
    if paths.is_empty() {
        list_dir(".", &config);
    } else if paths.len() == 1 {
        list_path(paths[0], &config);
    } else {
        for (i, path) in paths.iter().enumerate() {
            if paths.len() > 1 {
                if i > 0 {
                    write_line("");
                }
                write_str(path);
                write_str(":\n");
            }
            list_path(path, &config);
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
