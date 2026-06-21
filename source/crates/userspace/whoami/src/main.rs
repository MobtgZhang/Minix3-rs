//! `whoami` – print effective user name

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
    info!("whoami: starting");
    
    let uid = geteuid();
    if uid == 0 {
        write_str("root\n");
    } else {
        write_str("unknown\n");
    }
    
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

fn geteuid() -> u32 {
    unsafe {
        let mut result: u32 = 0;
        core::arch::asm!(
            "mov eax, 200",
            "int 0x80",
            lateout("eax") result,
            options(nomem, nostack)
        );
        result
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
