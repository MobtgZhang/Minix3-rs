//! `man` – manual page viewer
//!
//! Usage: man [SECTION] COMMAND

#![no_std]
#![no_main]

use common::info;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("man: starting");
    write_str("man: manual page viewer\n");
    write_str("Usage: man [SECTION] COMMAND\n");
    write_str("Sections: 1 (commands), 2 (system calls), 3 (functions)\n");
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

fn write_str(s: &str) { for b in s.bytes() { write_byte(b); } }
fn write_byte(b: u8) { let _ = b; }
