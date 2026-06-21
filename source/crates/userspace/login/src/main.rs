//! `ulogin` – minimal login prompt.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

use common::{Endpoint, RawMessage};
use libsys::ipc as sysipc;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // Print a prompt, then exec the shell.
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004); // TTY write
    m.set_u32(4, 0);
    m.set_u32(8, 8);
    m.write_bytes(16, b"login: ");
    let _ = sysipc::sendrec(Endpoint::new(0x32), &mut m);
    spawn_shell()
}

fn spawn_shell() -> ! {
    // Reuse PM_EXEC to exec /sbin/ush.
    let mut m = RawMessage::zeroed();
    m.set_m_type(common::message::callnr::PM_EXEC);
    let p = b"/sbin/ush\0";
    m.write_bytes(16, p);
    let _ = sysipc::sendrec(Endpoint::new(0x12), &mut m);
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

fn write_str(s: &str) {
    for b in s.bytes() {
        write_byte(b);
    }
}

fn write_bytes(b: &[u8]) {
    for &c in b {
        write_byte(c);
    }
}

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = sysipc::sendrec(Endpoint::new(0x32), &mut m);
}

fn read_byte() -> u8 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0003);
    m.set_u32(4, 0);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    if sysipc::sendrec(Endpoint::new(0x32), &mut m).is_ok() {
        m.get_u8(16)
    } else {
        0
    }
}
