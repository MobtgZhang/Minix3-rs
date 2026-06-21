//! `netstat` – print network connections
//!
//! Usage: netstat [-a] [-n] [-r] [-i] [-p]

#![no_std]
#![no_main]

use common::info;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("netstat: starting");
    
    write_str("netstat: network statistics utility\n");
    write_str("Usage: netstat [-anri]\n");
    write_str("Options:\n");
    write_str("  -a  Show all sockets\n");
    write_str("  -n  Show numerical addresses\n");
    write_str("  -r  Show routing table\n");
    write_str("  -i  Show interface statistics\n");
    
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

fn write_str(s: &str) {
    for b in s.bytes() { write_byte(b); }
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
