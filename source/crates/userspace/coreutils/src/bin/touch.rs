//! `touch` – change file timestamps or create empty files.
//!
//! Creates files if they don't exist, or updates timestamps if they do.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

// VFS message types
const VFS_LOOKUP: u32 = 0x0009;
const VFS_CREATE: u32 = 0x002A;
const VFS_OPEN: u32 = 0x0003;
const VFS_CLOSE: u32 = 0x0004;
const VFS_UTIME: u32 = 0x0029;

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1); // fd = stdout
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
    write_str("touch: ");
    write_str(s);
}

/// Parse options from message payload
fn parse_args(payload: &[u8]) -> (bool, bool, bool, Vec<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut create_only = false;
    let mut no_create = false;
    let mut update_only = false;
    let mut files = Vec::new();

    for arg in s.split_whitespace() {
        match arg {
            "-c" | "--no-create" => no_create = true,
            "-a" => {} // atime only (not implemented)
            "-m" => {} // mtime only (not implemented)
            "-t" => {} // use specific time (not implemented)
            "-r" => {} // use specific file's time (not implemented)
            "-d" | "--date" => {} // use specific date (not implemented)
            _ if arg.starts_with('-') => {}
            _ => files.push(arg),
        }
    }

    (create_only, no_create, update_only, files)
}

/// Check if a file exists by looking it up
fn file_exists(path: &str) -> bool {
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

/// Create an empty file using VFS open with O_CREAT
fn create_file(path: &str) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_OPEN);
    m.set_u32(4, 1); // parent dir (root for now)
    m.set_u32(8, 0o644); // mode

    let mut buf = [0u8; 256];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(255);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(12, &buf);

    // Set flags: O_CREAT | O_WRONLY | O_TRUNC
    m.set_u32(48, 0o100 | 0o1 | 0o200); // O_CREAT | O_WRONLY | O_TRUNC
    m.set_u32(52, 0o644); // mode

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return false;
    }

    let errno = m.get_u32(4) as i32;
    errno == 0
}

/// Update file timestamps using utime
fn update_timestamps(path: &str) -> bool {
    // For now, just try to open the file
    let mut m = RawMessage::zeroed();
    m.set_m_type(VFS_UTIME);
    m.set_u32(4, 1); // root inode
    m.set_u32(8, path.len() as u32);

    let mut buf = [0u8; 256];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(255);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    m.write_bytes(12, &buf);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return false;
    }

    true
}

/// Touch a single file
fn touch_file(path: &str, no_create: bool) -> bool {
    if file_exists(path) {
        // File exists, update timestamps
        update_timestamps(path)
    } else if no_create {
        // File doesn't exist and -c specified
        write_err("cannot touch '");
        write_str(path);
        write_line("': no such file");
        false
    } else {
        // Create the file
        create_file(path)
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (_create_only, no_create, _update_only, files) = parse_args(&payload);

    if files.is_empty() {
        write_line("touch: missing file operand");
        loop {
            unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
        }
    }

    let mut failed = false;
    for file in files {
        if !touch_file(file, no_create) {
            failed = true;
        }
    }

    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
