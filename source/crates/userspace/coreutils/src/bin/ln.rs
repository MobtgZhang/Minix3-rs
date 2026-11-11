//! `ln` – make links between files.
//!
//! Creates hard links and symbolic links.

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
use alloc::vec::Vec;

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const VFS_LINK: u32 = 0x0013;
const VFS_SYMLINK: u32 = 0x001A;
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

/// Parse arguments for ln
/// Syntax: ln [-s] source [dest]
///         ln [-s] source... dir
fn parse_args(payload: &[u8]) -> (bool, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut symbolic = false;
    let mut files = Vec::new();

    for arg in s.split_whitespace() {
        if arg == "-s" || arg == "--symbolic" {
            symbolic = true;
        } else if arg == "-f" || arg == "--force" {
            // Force: remove existing destination
        } else if arg == "-n" || arg == "--no-dereference" {
            // No dereference
        } else if !arg.starts_with('-') {
            files.push(arg);
        }
    }

    (symbolic, files)
}

/// Check if target exists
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

/// Create a hard link
/// In Minix, this sends VFS_LINK with old and new paths
fn do_link(old_path: &str, new_path: &str) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_LINK);
    m.set_u32(4, 1); // old dir inode
    m.set_u32(8, old_path.len() as u32);
    m.set_u32(12, 1); // new dir inode
    m.set_u32(16, new_path.len() as u32);

    let mut buf = [0u8; 512];
    let old_bytes = old_path.as_bytes();
    let new_bytes = new_path.as_bytes();
    let old_len = old_bytes.len().min(255);
    let new_len = new_bytes.len().min(255);

    buf[..old_len].copy_from_slice(&old_bytes[..old_len]);
    buf[256..256 + new_len].copy_from_slice(&new_bytes[..new_len]);
    m.write_bytes(20, &buf);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return false;
    }

    let errno = m.get_u32(4) as i32;
    errno == 0
}

/// Create a symbolic link
fn do_symlink(target: &str, link_path: &str) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_SYMLINK);
    m.set_u32(4, 1); // parent dir inode
    m.set_u32(8, link_path.len() as u32);
    m.set_u32(12, target.len() as u32); // link target length

    let mut buf = [0u8; 512];
    let target_bytes = target.as_bytes();
    let link_bytes = link_path.as_bytes();
    let target_len = target_bytes.len().min(255);
    let link_len = link_bytes.len().min(255);

    // Write link path first
    buf[..link_len].copy_from_slice(&link_bytes[..link_len]);
    // Then target path
    buf[256..256 + target_len].copy_from_slice(&target_bytes[..target_len]);
    m.write_bytes(20, &buf);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return false;
    }

    let errno = m.get_u32(4) as i32;
    errno == 0
}

/// Create a hard link
fn link(source: &str, dest: &str) -> bool {
    if !exists(source) {
        write_str("ln: ");
        write_str(source);
        write_line(": No such file");
        return false;
    }

    if do_link(source, dest) {
        true
    } else {
        write_str("ln: failed to create link '");
        write_str(dest);
        write_line("'");
        false
    }
}

/// Create a symbolic link
fn symlink(target: &str, link_path: &str) -> bool {
    if do_symlink(target, link_path) {
        true
    } else {
        write_str("ln: failed to create symbolic link '");
        write_str(link_path);
        write_line("'");
        false
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (symbolic, files) = parse_args(&payload);

    if files.len() < 2 {
        write_line("ln: missing operand");
        write_line("Usage: ln [-s] source... dest");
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

    let source = files[0];
    let dest = files[1];

    let success = if symbolic {
        symlink(source, dest)
    } else {
        link(source, dest)
    };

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
