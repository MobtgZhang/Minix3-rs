//! `rm` – remove files and directories.
//!
//! Full implementation with support for:
//! - Removing files
//! - Removing directories (-r)
//! - Force removal (-f)
//! - Interactive mode (-i)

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

// VFS_LOOKUP is not part of the public callnr set.
const VFS_LOOKUP: u32 = 0x0009;

/// Parse command line arguments
fn parse_args(payload: &[u8]) -> (bool, bool, bool, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut recursive = false;
    let mut force = false;
    let mut interactive = false;
    let mut files: Vec<&str> = Vec::new();

    for arg in s.split_whitespace() {
        match arg {
            "-r" | "-R" | "--recursive" => recursive = true,
            "-f" | "--force" => { force = true; interactive = false; }
            "-i" | "--interactive" => { interactive = true; force = false; }
            "-v" | "--verbose" => {} // Ignored
            _ if arg.starts_with('-') => {} // Unknown flag
            _ => files.push(arg),
        }
    }

    (recursive, force, interactive, files)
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

fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

fn write_err(s: &str) {
    write_str("rm: ");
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
        None
    } else {
        Some(m.get_u32(8))
    }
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
        let offset = u64::from_le_bytes([data[pos+4], data[pos+5], data[pos+6], data[pos+7], data[pos+8], data[pos+9], data[pos+10], data[pos+11]]);
        let reclen = u16::from_le_bytes([data[pos+12], data[pos+13]]);
        let name_len = data[pos+14];
        
        if reclen as usize > 15 && name_len > 0 && (name_len as usize) < 256 {
            let mut entry = DirEntry {
                inode,
                offset,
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
    #[allow(dead_code)]
    size: u64,
}

impl FileStat {
    fn is_dir(&self) -> bool {
        (self.mode & 0o170000) == 0o040000
    }
    
    #[allow(dead_code)]
    fn is_reg(&self) -> bool {
        (self.mode & 0o170000) == 0o100000
    }
}

struct DirEntry {
    inode: u32,
    #[allow(dead_code)]
    offset: u64,
    #[allow(dead_code)]
    reclen: u16,
    name_len: u8,
    name: [u8; 256],
}

fn vfs_unlink(path: &str) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_UNLINK);
    m.set_u32(4, 1); // parent dir
    m.set_u32(8, path.len() as u32);
    
    let mut buf = [0u8; 128];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(127);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(12, &buf);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return -5;
    }
    
    m.get_u32(4) as i32
}

fn vfs_rmdir(path: &str) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_RMDIR);
    m.set_u32(4, 1); // parent dir
    m.set_u32(8, path.len() as u32);
    
    let mut buf = [0u8; 128];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(127);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(12, &buf);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return -5;
    }
    
    m.get_u32(4) as i32
}

fn remove_file(path: &str, force: bool) -> bool {
    match lookup(path) {
        None => {
            if !force {
                write_err("cannot remove '");
                write_str(path);
                write_line("': No such file or directory");
            }
            return false;
        }
        Some(inode) => {
            let stat = match do_stat(inode) {
                Some(s) => s,
                None => {
                    if !force {
                        write_err("cannot stat '");
                        write_str(path);
                        write_line("'");
                    }
                    return false;
                }
            };
            
            if stat.is_dir() {
                write_err("cannot remove '");
                write_str(path);
                write_line("': Is a directory");
                return false;
            }
        }
    }
    
    let err = vfs_unlink(path);
    if err < 0 {
        if !force || err != -2 { // ENOENT
            write_err("cannot remove '");
            write_str(path);
            write_line("'");
        }
        return false;
    }
    
    true
}

fn remove_directory(path: &str, recursive: bool, force: bool, interactive: bool) -> bool {
    let inode = match lookup(path) {
        Some(i) => i,
        None => {
            if !force {
                write_err("cannot remove '");
                write_str(path);
                write_line("': No such file or directory");
            }
            return false;
        }
    };
    
    let stat = match do_stat(inode) {
        Some(s) => s,
        None => {
            write_err("cannot stat '");
            write_str(path);
            write_line("'");
            return false;
        }
    };
    
    if !stat.is_dir() {
        write_err("cannot remove '");
        write_str(path);
        write_line("': Not a directory");
        return false;
    }
    
    if !recursive {
        write_err("cannot remove '");
        write_str(path);
        write_line("': Is a directory");
        return false;
    }
    
    // Get directory entries
    let entries = getdents(inode);
    let mut success = true;
    
    for entry in entries {
        let name = core::str::from_utf8(&entry.name[..entry.name_len as usize]).unwrap_or("");
        
        if name == "." || name == ".." {
            continue;
        }
        
        let full_path = if path.ends_with('/') {
            format!("{}{}", path, name)
        } else {
            format!("{}/{}", path, name)
        };
        
        let entry_stat = match do_stat(entry.inode) {
            Some(s) => s,
            None => continue,
        };
        
        if entry_stat.is_dir() {
            if !remove_directory(&full_path, true, force, interactive) {
                success = false;
            }
        } else {
            if !remove_file(&full_path, force) {
                success = false;
            }
        }
    }
    
    // Now remove the directory itself
    let err = vfs_rmdir(path);
    if err < 0 {
        if !force || err != -2 {
            write_err("cannot remove '");
            write_str(path);
            write_line("'");
        }
        success = false;
    }
    
    success
}

fn prompt_confirm(path: &str) -> bool {
    write_str("rm: remove '");
    write_str(path);
    write_str("'? ");
    
    // Simple: just read one character
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0003);
    m.set_u32(4, 0);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    
    if libsys::ipc::sendrec(TTY, &mut m).is_ok() {
        let c = m.get_u8(16);
        match c as char {
            'y' | 'Y' => return true,
            _ => return false,
        }
    }
    false
}

fn remove_path(path: &str, recursive: bool, force: bool, interactive: bool) -> bool {
    // Check if it's a directory
    let inode = match lookup(path) {
        Some(i) => i,
        None => {
            if !force {
                write_err("cannot remove '");
                write_str(path);
                write_line("': No such file or directory");
            }
            return false;
        }
    };
    
    let stat = match do_stat(inode) {
        Some(s) => s,
        None => {
            write_err("cannot stat '");
            write_str(path);
            write_line("'");
            return false;
        }
    };
    
    if interactive && !prompt_confirm(path) {
        return false;
    }
    
    if stat.is_dir() {
        remove_directory(path, recursive, force, interactive)
    } else {
        remove_file(path, force)
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    
    let (recursive, force, interactive, files) = parse_args(&payload);
    
    if files.is_empty() {
        write_line("Usage: rm [-r] [-f] [-i] file...");
        write_line("  -r    remove directories recursively");
        write_line("  -f    ignore nonexistent files, never prompt");
        write_line("  -i    prompt before every removal");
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
    
    for file in files {
        let _ = remove_path(file, recursive, force, interactive);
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
