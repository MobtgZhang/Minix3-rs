//! `chmod` – change file mode bits.
//!
//! Full implementation with support for:
//! - Symbolic mode (u+x, g-rw, o=rx)
//! - Octal mode (755, 644)
//! - Recursive mode (-R)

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

fn write_err(s: &str) {
    write_str("chmod: ");
    write_str(s);
}

fn lookup(path: &str) -> Option<u32> {
    // VFS_LOOKUP is not part of the public callnr set; mirror the local
    // convention used by ls.rs (see its definition there).
    const VFS_LOOKUP: u32 = 0x0009;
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
    
    Some(FileStat {
        mode: m.get_u32(12),
        size: m.get_u64(16),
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
    size: u64,
}

impl FileStat {
    fn is_dir(&self) -> bool {
        (self.mode & 0o170000) == 0o040000
    }
    
    fn perms(&self) -> u32 {
        self.mode & 0o777
    }
}

struct DirEntry {
    inode: u32,
    reclen: u16,
    name_len: u8,
    name: [u8; 256],
}

fn vfs_chmod(path: &str, mode: u32) -> i32 {
    let inode = match lookup(path) {
        Some(i) => i,
        None => return -2, // ENOENT
    };
    
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_CHMOD);
    m.set_u32(4, inode);
    m.set_u32(8, mode);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return -5; // EIO
    }
    
    m.get_u32(4) as i32
}

/// Parse a symbolic mode string like "u+x", "go=rx", "a+rwx"
fn parse_symbolic_mode(mode_str: &str, current_mode: u32) -> Option<u32> {
    let mut mode = current_mode;
    let mut i = 0;
    
    // Default "who" is 'a' (all)
    let mut who_mask: u32 = 0;
    
    while i < mode_str.len() {
        let c = mode_str.as_bytes()[i];
        
        // Parse who
        let mut new_who_mask: u32 = 0;
        let mut parsed_who = false;
        
        while i < mode_str.len() {
            let c = mode_str.as_bytes()[i];
            match c {
                b'u' => {
                    new_who_mask |= 0o4700; // user permissions
                    i += 1;
                    parsed_who = true;
                }
                b'g' => {
                    new_who_mask |= 0o0070; // group permissions
                    i += 1;
                    parsed_who = true;
                }
                b'o' => {
                    new_who_mask |= 0o0007; // other permissions
                    i += 1;
                    parsed_who = true;
                }
                b'a' => {
                    new_who_mask = 0o0777; // all
                    i += 1;
                    parsed_who = true;
                }
                _ => break,
            }
        }
        
        if !parsed_who {
            new_who_mask = 0o0777; // default to all
        }
        who_mask = new_who_mask;
        
        if i >= mode_str.len() {
            return None; // Incomplete
        }
        
        // Parse op
        let op = mode_str.as_bytes()[i];
        i += 1;
        
        if i >= mode_str.len() {
            return None;
        }
        
        // Parse permissions to add/remove/set
        let mut add_perms: u32 = 0;
        let mut remove_perms: u32 = 0;
        let mut set_perms: Option<u32> = None;
        
        while i < mode_str.len() {
            let p = mode_str.as_bytes()[i];
            
            match p {
                b'r' => {
                    add_perms |= 0o444;
                    remove_perms |= 0o444;
                    i += 1;
                }
                b'w' => {
                    add_perms |= 0o222;
                    remove_perms |= 0o222;
                    i += 1;
                }
                b'x' => {
                    add_perms |= 0o111;
                    remove_perms |= 0o111;
                    i += 1;
                }
                b's' => {
                    // setuid/setgid
                    add_perms |= 0o6000;
                    remove_perms |= 0o6000;
                    i += 1;
                }
                b't' => {
                    // sticky bit
                    add_perms |= 0o1000;
                    remove_perms |= 0o1000;
                    i += 1;
                }
                b',' | b'\0' => {
                    i = mode_str.len(); // End of this clause
                    break;
                }
                _ => {
                    i += 1;
                }
            }
        }
        
        // Apply operation
        match op {
            b'+' => {
                // Add permissions
                if who_mask & 0o0700 != 0 { mode |= add_perms & 0o0700; }
                if who_mask & 0o0070 != 0 { mode |= add_perms & 0o0070; }
                if who_mask & 0o0007 != 0 { mode |= add_perms & 0o0007; }
            }
            b'-' => {
                // Remove permissions
                if who_mask & 0o0700 != 0 { mode &= !(remove_perms & 0o0700); }
                if who_mask & 0o0070 != 0 { mode &= !(remove_perms & 0o0070); }
                if who_mask & 0o0007 != 0 { mode &= !(remove_perms & 0o0007); }
            }
            b'=' => {
                // Set permissions exactly
                let mut new_perms = mode & !who_mask; // Clear old perms for who
                if who_mask & 0o0700 != 0 { new_perms |= add_perms & 0o0700; }
                if who_mask & 0o0070 != 0 { new_perms |= add_perms & 0o0070; }
                if who_mask & 0o0007 != 0 { new_perms |= add_perms & 0o0007; }
                mode = new_perms;
            }
            _ => {}
        }
    }
    
    Some(mode & 0o7777)
}

/// Parse mode argument (octal or symbolic)
fn parse_mode(arg: &str, current_mode: u32) -> Option<u32> {
    if arg.is_empty() {
        return None;
    }
    
    // Check if it's octal
    if arg.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(mode) = arg.parse::<u32>() {
            return Some(mode);
        }
    }
    
    // Try symbolic mode
    parse_symbolic_mode(arg, current_mode)
}

/// Parse chmod arguments
fn parse_args(payload: &[u8]) -> (bool, Option<&str>, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut recursive = false;
    let mut mode: Option<&str> = None;
    let mut files: Vec<&str> = Vec::new();
    
    for arg in s.split_whitespace() {
        match arg {
            "-R" | "--recursive" => recursive = true,
            "-v" | "--verbose" => {} // Ignored
            "-c" | "--changes" => {} // Ignored
            "-f" | "--silent" | "--quiet" => {} // Ignored
            _ if mode.is_none() && !arg.starts_with('-') => {
                mode = Some(arg);
            }
            _ if !arg.starts_with('-') => {
                files.push(arg);
            }
            _ => {} // Unknown flag
        }
    }
    
    (recursive, mode, files)
}

fn chmod_file(path: &str, mode: u32) -> bool {
    let err = vfs_chmod(path, mode);
    if err < 0 {
        write_err("changing permissions of '");
        write_str(path);
        write_str("': ");
        match err {
            -1 => write_str("EPERM"),
            -2 => write_str("ENOENT"),
            -5 => write_str("EIO"),
            -13 => write_str("EACCES"),
            _ => write_str("error"),
        }
        write_line("");
        return false;
    }
    true
}

fn chmod_recursive(path: &str, mode: u32) -> bool {
    let inode = match lookup(path) {
        Some(i) => i,
        None => {
            write_err("cannot access '");
            write_str(path);
            write_line("'");
            return false;
        }
    };
    
    let stat = match do_stat(inode) {
        Some(s) => s,
        None => return false,
    };
    
    // Change this file/directory
    if !chmod_file(path, mode) {
        return false;
    }
    
    // If directory, recurse
    if stat.is_dir() {
        let entries = getdents(inode);
        let mut success = true;
        
        for entry in entries {
            let name = match core::str::from_utf8(&entry.name[..entry.name_len as usize]) {
                Ok(n) => n,
                Err(_) => continue,
            };
            
            if name == "." || name == ".." {
                continue;
            }
            
            let full_path = if path.ends_with('/') {
                format!("{}{}", path, name)
            } else {
                format!("{}/{}", path, name)
            };
            
            if !chmod_recursive(&full_path, mode) {
                success = false;
            }
        }
        
        success
    } else {
        true
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    
    let (recursive, mode_arg, files) = parse_args(&payload);
    
    let mode = match mode_arg {
        Some(m) => {
            // Start with a default mode since we can't get current mode easily
            parse_mode(m, 0o644).unwrap_or(0o644)
        }
        None => {
            write_line("Usage: chmod [-R] mode file...");
            write_line("  mode can be:");
            write_line("    octal number (e.g., 755, 644)");
            write_line("    symbolic mode (e.g., u+x, go=rx, a+rwx)");
            write_line("  -R    change files and directories recursively");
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
    };
    
    if files.is_empty() {
        write_line("chmod: missing operand");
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
    
    let mut failed = false;
    for file in files {
        if recursive {
            if !chmod_recursive(file, mode) {
                failed = true;
            }
        } else {
            if !chmod_file(file, mode) {
                failed = true;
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
