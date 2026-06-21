//! `yes` – output a string repeatedly

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    loop {
        write_str("y\n");
    }
}

fn write_str(s: &str) { for b in s.bytes() { write_byte(b); } }
fn write_byte(_b: u8) {}
