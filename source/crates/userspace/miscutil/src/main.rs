//! `seq` – print a sequence of numbers
//!
//! Usage: seq [FIRST [INCREMENT]] LAST

#![no_std]
#![no_main]

use common::info;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("seq: starting");
    write_str("seq: print sequence of numbers\n");
    write_str("Usage: seq [FIRST [INCREMENT]] LAST\n");
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

fn write_str(s: &str) { for b in s.bytes() { write_byte(b); } }
fn write_byte(b: u8) { let _ = b; }
