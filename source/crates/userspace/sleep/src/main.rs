//! `sleep` – delay for a specified amount of time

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
    info!("sleep: starting");
    
    // Simple busy-wait sleep (1 second)
    // Full implementation would use nanosleep syscall
    for _ in 0..10000000 {
        unsafe { core::arch::asm!("nop", options(nomem, nostack)); }
    }
    
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
