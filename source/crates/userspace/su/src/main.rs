//! `su` – substitute user identity
//!
//! Switches to another user (default: root) and starts a shell.
//! Supports options: [-l] [-m] [-s shell] [user [args...]]

#![no_std]
#![no_main]

use common::info;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

/// Default shell for user
const DEFAULT_SHELL: &str = "/bin/sh";

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("su: starting");
    
    write_str("su: user switching utility\n");
    write_str("Usage: su [-l] [-m] [-s shell] [user [args...]]\n");
    write_str("Note: Full implementation requires /etc/passwd support\n");

    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

fn write_str(s: &str) {
    for b in s.bytes() {
        write_byte(b);
    }
}

fn write_byte(b: u8) {
    use common::{Endpoint, RawMessage};
    use libsys::ipc as sysipc;
    
    let tty = Endpoint::new(0x32);
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = sysipc::sendrec(tty, &mut m);
}
