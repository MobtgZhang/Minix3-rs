//! `mv` – move/rename files.
//!
//! Full implementation with support for:
//! - Moving files
//! - Moving directories
//! - Renaming files
//! - Force overwrite (-f)
//! - Interactive mode (-i)
//! - No-clobber mode (-n)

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

const O_RDONLY: u32 = 0;
const O_WRONLY: u32 = 1;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o200;

const COPY_BUFFER_SIZE: usize = 4096;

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

fn write_err(s: &str) {
    write_str("mv: ");
    write_str(s);
}

#[derive(Debug, Default)]
struct MvConfig {
    force: bool,      // -f: force overwrite
    interactive: bool, // -i: prompt before overwrite
    no_clobber: bool,  // -n: do not overwrite
    verbose: bool,     // -v: print each moved file
}

impl MvConfig {
    fn new() -> Self {
        Self::default()
    }
}

fn parse_args(payload: &[u8]) -> (MvConfig, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut config = MvConfig::new();
    let mut files: Vec<&str> = Vec::new();

    for arg in s.split_whitespace() {
        match arg {
            "-f" | "--force" => {
                config.force = true;
                config.interactive = false;
            }
            "-i" | "--interactive" => {
                config.interactive = true;
                config.force = false;
                config.no_clobber = false;
            }
            "-n" | "--no-clobber" => {
                config.no_clobber = true;
                config.force = false;
                config.interactive = false;
            }
            "-v" | "--verbose" => config.verbose = true,
            "-h" | "--help" => {
                write_line("Usage: mv [-f] [-i] [-n] [-v] source... dest");
                write_line("  -f    do not prompt before overwriting");
                write_line("  -i    prompt before overwrite");
                write_line("  -n    do not overwrite an existing file");
                write_line("  -v    explain what is being done");
            }
            _ if !arg.starts_with('-') => {
                files.push(arg);
            }
            _ => {} // Unknown flag
        }
    }

    (config, files)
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
    
    fn is_reg(&self) -> bool {
        (self.mode & 0o170000) == 0o100000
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

fn vfs_open(path: &str, flags: u32, mode: u32) -> Option<u32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_OPEN);
    
    let mut buf = [0u8; 64];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(63);
    buf[..n].copy_from_slice(&path_bytes[..n]);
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

fn vfs_mkdir(path: &str, mode: u32) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_MKDIR);
    
    let mut buf = [0u8; 64];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(63);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(0, &buf);
    m.set_u32(64, mode);
    m.set_u32(68, 0);
    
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

fn vfs_rename(src: &str, dst: &str) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_RENAME);
    
    // Build a combined buffer: [src_path (128 bytes)][dst_path (128 bytes)]
    let mut buf = [0u8; 256];
    
    let src_bytes = src.as_bytes();
    let n = src_bytes.len().min(127);
    buf[..n].copy_from_slice(&src_bytes[..n]);
    
    let dst_bytes = dst.as_bytes();
    let n = dst_bytes.len().min(127);
    buf[128..128+n].copy_from_slice(&dst_bytes[..n]);
    
    m.write_bytes(0, &buf);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return -5;
    }
    
    m.get_u32(4) as i32
}

fn prompt_overwrite(path: &str) -> bool {
    write_str("mv: overwrite '");
    write_str(path);
    write_str("'? ");
    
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

/// Copy a single file
fn copy_file(src: &str, dst: &str, mode: u32) -> bool {
    let src_fd = match vfs_open(src, O_RDONLY, 0) {
        Some(fd) => fd,
        None => {
            write_err("cannot open '");
            write_str(src);
            write_line("' for reading");
            return false;
        }
    };
    
    let dst_fd = match vfs_open(dst, O_WRONLY | O_CREAT | O_TRUNC, mode) {
        Some(fd) => fd,
        None => {
            vfs_close(src_fd);
            write_err("cannot create '");
            write_str(dst);
            write_line("'");
            return false;
        }
    };
    
    let mut buf = [0u8; COPY_BUFFER_SIZE];
    
    loop {
        let n = match vfs_read(src_fd, &mut buf) {
            Some(n) => n,
            None => {
                vfs_close(src_fd);
                vfs_close(dst_fd);
                write_err("read error from '");
                write_str(src);
                write_line("'");
                return false;
            }
        };
        
        if n == 0 {
            break;
        }
        
        match vfs_write(dst_fd, &buf[..n]) {
            Some(w) if w == n => {}
            _ => {
                vfs_close(src_fd);
                vfs_close(dst_fd);
                write_err("write error to '");
                write_str(dst);
                write_line("'");
                return false;
            }
        }
    }
    
    vfs_close(src_fd);
    vfs_close(dst_fd);
    true
}

/// Copy a directory recursively
fn copy_directory(src: &str, dst: &str) -> bool {
    let src_inode = match lookup(src) {
        Some(i) => i,
        None => {
            write_err("cannot access '");
            write_str(src);
            write_line("'");
            return false;
        }
    };
    
    // Create destination directory
    if vfs_mkdir(dst, 0o755) < 0 {
        write_err("cannot create directory '");
        write_str(dst);
        write_line("'");
        return false;
    }
    
    let entries = getdents(src_inode);
    let mut success = true;
    
    for entry in entries {
        let name = match core::str::from_utf8(&entry.name[..entry.name_len as usize]) {
            Ok(n) => n,
            Err(_) => continue,
        };
        
        if name == "." || name == ".." {
            continue;
        }
        
        let src_path = if src.ends_with('/') {
            format!("{}{}", src, name)
        } else {
            format!("{}/{}", src, name)
        };
        
        let dst_path = if dst.ends_with('/') {
            format!("{}{}", dst, name)
        } else {
            format!("{}/{}", dst, name)
        };
        
        let entry_stat = match do_stat(entry.inode) {
            Some(s) => s,
            None => continue,
        };
        
        if entry_stat.is_dir() {
            if !copy_directory(&src_path, &dst_path) {
                success = false;
            }
        } else if entry_stat.is_reg() {
            if !copy_file(&src_path, &dst_path, entry_stat.perms()) {
                success = false;
            }
        }
    }
    
    success
}

/// Remove a directory recursively
fn remove_directory_recursive(path: &str) -> bool {
    let inode = match lookup(path) {
        Some(i) => i,
        None => return false,
    };
    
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
        
        let entry_stat = match do_stat(entry.inode) {
            Some(s) => s,
            None => continue,
        };
        
        if entry_stat.is_dir() {
            if !remove_directory_recursive(&full_path) {
                success = false;
            }
        } else {
            if vfs_unlink(&full_path) < 0 {
                success = false;
            }
        }
    }
    
    if vfs_rmdir(path) < 0 {
        success = false;
    }
    
    success
}

fn move_single(src: &str, dst: &str, config: &MvConfig) -> bool {
    // Check if source exists
    let src_inode = match lookup(src) {
        Some(i) => i,
        None => {
            write_err("cannot stat '");
            write_str(src);
            write_line("': No such file or directory");
            return false;
        }
    };
    
    let src_stat = match do_stat(src_inode) {
        Some(s) => s,
        None => return false,
    };
    
    // Check if destination exists
    let dst_inode = lookup(dst);
    
    if let Some(dst_inode) = dst_inode {
        let dst_stat = match do_stat(dst_inode) {
            Some(s) => s,
            None => return false,
        };
        
        // Destination exists
        if config.no_clobber {
            // Don't overwrite
            return false;
        }
        
        if config.interactive && !prompt_overwrite(dst) {
            return false;
        }
        
        if dst_stat.is_dir() {
            // Destination is a directory
            if src_stat.is_dir() {
                // Can't move directory into file
                write_err("cannot overwrite directory '");
                write_str(dst);
                write_line("' with directory");
                return false;
            }
            // Remove destination directory first
            remove_directory_recursive(dst);
        } else {
            // Destination is a file - remove it
            if vfs_unlink(dst) < 0 {
                write_err("cannot remove '");
                write_str(dst);
                write_line("'");
                return false;
            }
        }
    }
    
    // Try rename first (works if on same filesystem)
    if vfs_rename(src, dst) >= 0 {
        if config.verbose {
            write_str("renamed '");
            write_str(src);
            write_str("' to '");
            write_str(dst);
            write_line("'");
        }
        return true;
    }
    
    // Rename failed, try copy + delete
    if src_stat.is_dir() {
        if !copy_directory(src, dst) {
            write_err("failed to copy directory '");
            write_str(src);
            write_line("'");
            return false;
        }
        // Remove source
        if !remove_directory_recursive(src) {
            write_err("failed to remove source '");
            write_str(src);
            write_line("'");
            return false;
        }
    } else {
        if !copy_file(src, dst, src_stat.perms()) {
            write_err("failed to copy '");
            write_str(src);
            write_line("'");
            return false;
        }
        // Remove source
        if vfs_unlink(src) < 0 {
            write_err("failed to remove source '");
            write_str(src);
            write_line("'");
            return false;
        }
    }
    
    if config.verbose {
        write_str("moved '");
        write_str(src);
        write_str("' to '");
        write_str(dst);
        write_line("'");
    }
    
    true
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    
    let (config, files) = parse_args(&payload);
    
    if files.len() < 2 {
        write_line("Usage: mv [-f] [-i] [-n] source... dest");
        write_line("  -f    do not prompt before overwriting");
        write_line("  -i    prompt before overwrite");
        write_line("  -n    do not overwrite an existing file");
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
    
    let src = files[0];
    let dst = files[1];
    
    // Check if destination is a directory
    if let Some(dst_inode) = lookup(dst) {
        if let Some(stat) = do_stat(dst_inode) {
            if stat.is_dir() {
                // Destination is a directory - move into it
                let filename = src.rsplit('/').next().unwrap_or(src);
                let final_dst = format!("{}/{}", dst, filename);
                let _success = move_single(src, &final_dst, &config);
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
        }
    }
    
    // Destination is a file or doesn't exist
    move_single(src, dst, &config);
    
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
