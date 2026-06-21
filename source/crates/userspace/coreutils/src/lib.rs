//! Shared coreutils helpers.

#![no_std]

use common::{Endpoint, RawMessage};
use libsys::ipc as sysipc;

pub const VFS: Endpoint = Endpoint::new(0x14);
pub const TTY: Endpoint = Endpoint::new(0x32);

pub fn write_str(s: &str) {
    for b in s.bytes() {
        write_byte(b);
    }
}

pub fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = sysipc::sendrec(TTY, &mut m);
}

pub fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

pub fn print(s: &str) {
    write_str(s);
}
