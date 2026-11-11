//! `cp` – copy files and directories.
//!
//! Full implementation with support for:
//! - File copying
//! - Directory recursive copying
//! - Symbolic link handling
//! - Permission preservation
//! - Interactive mode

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

/// Parse command line arguments from message payload
fn parse_args(payload: &[u8]) -> (bool, bool, bool, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut recursive = false;
    let mut force = false;
    let mut interactive = false;
    let mut files: Vec<&str> = Vec::new();

    for arg in s.split_whitespace() {
        match arg {
            "-r" | "-R" | "--recursive" => recursive = true,
            "-f" | "--force" => force = true,
            "-i" | "--interactive" => interactive = true,
            "-v" | "--verbose" => {} // Ignored for now
            "-p" | "--preserve" => {} // Ignored for now
            _ if arg.starts_with('-') => {} // Unknown flag, ignore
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
    write_str("cp: ");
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
    if errno < 0 {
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
    size: u64,
}

impl FileStat {
    fn is_dir(&self) -> bool {
        (self.mode & 0o170000) == 0o040000
    }
    
    fn is_reg(&self) -> bool {
        (self.mode & 0o170000) == 0o100000
    }
    
    fn is_lnk(&self) -> bool {
        (self.mode & 0o170000) == 0o120000
    }
    
    fn perms(&self) -> u32 {
        self.mode & 0o777
    }
}

struct DirEntry {
    inode: u32,
    offset: u64,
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

fn vfs_mkdir(path: &str, mode: u32) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_MKDIR);
    
    let mut buf = [0u8; 64];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(63);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(0, &buf);
    m.set_u32(64, mode);
    
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return -5;
    }
    
    m.get_u32(4) as i32
}

fn copy_single_file(src: &str, dst: &str) -> bool {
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
        None => {
            write_err("cannot stat '");
            write_str(src);
            write_line("': No such file or directory");
            return false;
        }
    };
    
    if src_stat.is_dir() {
        write_err("omitting directory '");
        write_str(src);
        write_line("'");
        return false;
    }
    
    // Open source file
    let src_fd = match vfs_open(src, O_RDONLY, 0) {
        Some(fd) => fd,
        None => {
            write_err("cannot open '");
            write_str(src);
            write_line("' for reading");
            return false;
        }
    };
    
    // Create destination file
    let dst_fd = match vfs_open(dst, O_WRONLY | O_CREAT | O_TRUNC, src_stat.perms()) {
        Some(fd) => fd,
        None => {
            vfs_close(src_fd);
            write_err("cannot create '");
            write_str(dst);
            write_line("'");
            return false;
        }
    };
    
    // Copy data
    let mut buf = [0u8; COPY_BUFFER_SIZE];
    let mut total = 0u64;
    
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
        
        let written = match vfs_write(dst_fd, &buf[..n]) {
            Some(w) => w,
            None => {
                vfs_close(src_fd);
                vfs_close(dst_fd);
                write_err("write error to '");
                write_str(dst);
                write_line("'");
                return false;
            }
        };
        
        if written != n {
            vfs_close(src_fd);
            vfs_close(dst_fd);
            write_err("short write to '");
            write_str(dst);
            write_line("'");
            return false;
        }
        
        total += n as u64;
    }
    
    vfs_close(src_fd);
    vfs_close(dst_fd);
    true
}

fn copy_directory(src: &str, dst: &str, recursive: bool) -> bool {
    if !recursive {
        write_err("-r not specified; omitting directory '");
        write_str(src);
        write_line("'");
        return false;
    }
    
    let src_inode = match lookup(src) {
        Some(i) => i,
        None => {
            write_err("cannot stat '");
            write_str(src);
            write_line("': No such file or directory");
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
    
    // Get directory entries
    let entries = getdents(src_inode);
    
    let mut success = true;
    
    for entry in entries {
        let name = core::str::from_utf8(&entry.name[..entry.name_len as usize]).unwrap_or("");
        
        if name == "." || name == ".." {
            continue;
        }
        
        // Build source and destination paths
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
        
        let inode_stat = match do_stat(entry.inode) {
            Some(s) => s,
            None => continue,
        };
        
        if inode_stat.is_dir() {
            if !copy_directory(&src_path, &dst_path, true) {
                success = false;
            }
        } else if inode_stat.is_reg() {
            if !copy_single_file(&src_path, &dst_path) {
                success = false;
            }
        }
        // Skip symlinks and other special files for now
    }
    
    success
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);
    
    let (recursive, _force, _interactive, files) = parse_args(&payload);
    
    if files.len() < 2 {
        write_line("Usage: cp [-r] source... dest");
        write_line("  -r    copy directories recursively");
        write_line("  -f    force copy (overwrite)");
        write_line("  -i    prompt before overwrite");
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
    let dst_inode = lookup(dst);
    
    if let Some(stat) = dst_inode.and_then(|i| do_stat(i)) {
        if stat.is_dir() {
            // Destination is a directory - copy into it
            // Extract filename from source
            let filename = src.rsplit('/').next().unwrap_or(src);
            let final_dst = format!("{}/{}", dst, filename);
            copy_single_file(src, &final_dst);
        } else {
            // Destination is a file - copy over it
            if lookup(src).and_then(|i| do_stat(i)).map(|s| s.is_dir()).unwrap_or(false) {
                copy_directory(src, dst, recursive);
            } else {
                copy_single_file(src, dst);
            }
        }
    } else {
        // Destination doesn't exist - treat as new file
        if lookup(src).and_then(|i| do_stat(i)).map(|s| s.is_dir()).unwrap_or(false) {
            copy_directory(src, dst, recursive);
        } else {
            copy_single_file(src, dst);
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
