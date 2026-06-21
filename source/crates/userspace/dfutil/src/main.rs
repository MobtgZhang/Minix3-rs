//! `df` – report filesystem disk space usage

#![no_std]
#![no_main]

use common::info;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("df: starting");
    write_str("df: report filesystem disk space usage\n");
    write_str("Usage: df [-h] [FILESYSTEM...]\n");
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

fn write_str(s: &str) { for b in s.bytes() { write_byte(b); } }
fn write_byte(b: u8) { let _ = b; }
