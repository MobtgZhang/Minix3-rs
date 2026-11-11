//! `rmdir` – remove empty directories.
//!
//! Removes directories that are empty.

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
use alloc::{vec::Vec, string::String};

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const VFS_RMDIR: u32 = 0x0011;
const VFS_LOOKUP: u32 = 0x0009;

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

/// Parse arguments for rmdir
/// Syntax: rmdir [-p] dir...
fn parse_args(payload: &[u8]) -> (bool, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut parents = false;
    let mut dirs = Vec::new();

    for arg in s.split_whitespace() {
        if arg == "-p" || arg == "--parents" {
            parents = true;
        } else if !arg.starts_with('-') {
            dirs.push(arg);
        }
    }

    (parents, dirs)
}

/// Check if path exists
fn exists(path: &str) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_LOOKUP);
    m.set_u32(4, 1); // root inode
    m.set_u32(8, path.len() as u32);

    let mut buf = [0u8; 256];
    buf[..path.len().min(256)].copy_from_slice(&path.as_bytes()[..path.len().min(256)]);
    m.write_bytes(12, &buf);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return false;
    }

    m.get_u32(4) == 0
}

/// Remove a directory
fn do_rmdir(path: &str) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_RMDIR);
    m.set_u32(4, 1); // parent dir inode (root for now)
    m.set_u32(8, path.len() as u32);

    let mut buf = [0u8; 256];
    buf[..path.len().min(256)].copy_from_slice(&path.as_bytes()[..path.len().min(256)]);
    m.write_bytes(12, &buf);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return false;
    }

    let errno = m.get_u32(4) as i32;
    errno == 0
}

/// Remove a single directory
fn rmdir(path: &str) -> bool {
    if !exists(path) {
        write_str("rmdir: failed to remove '");
        write_str(path);
        write_line("': No such file or directory");
        return false;
    }

    if do_rmdir(path) {
        true
    } else {
        write_str("rmdir: failed to remove '");
        write_str(path);
        write_line("': Not a directory or not empty");
        false
    }
}

/// Remove directory and parents (mkdir -p)
fn rmdir_parents(path: &str) -> bool {
    // Split path into components and remove from deepest to shallowest
    let path_bytes = path.as_bytes();
    let mut components: Vec<&str> = Vec::new();

    let mut start = 0;
    for (i, &b) in path_bytes.iter().enumerate() {
        if b == b'/' {
            if i > start {
                components.push(&path[start..i]);
            }
            start = i + 1;
        }
    }
    if start < path_bytes.len() {
        components.push(&path[start..]);
    }

    let mut success = true;

    // Remove from deepest to shallowest
    for i in (0..components.len()).rev() {
        let mut partial = String::new();
        for j in 0..=i {
            if j > 0 {
                partial.push('/');
            }
            partial.push_str(components[j]);
        }

        if !partial.is_empty() && partial != "/" {
            if !do_rmdir(&partial) {
                // Directory might not be empty or doesn't exist
                // Don't fail for parent directories that don't exist
            }
        }
    }

    success
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (parents, dirs) = parse_args(&payload);

    if dirs.is_empty() {
        write_line("rmdir: missing operand");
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

    for dir in dirs {
        if parents {
            rmdir_parents(dir);
        } else {
            rmdir(dir);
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
