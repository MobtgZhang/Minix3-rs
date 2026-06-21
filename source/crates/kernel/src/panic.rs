//! Kernel panic.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Get panic location and message
    let (file, line) = if let Some(loc) = info.location() {
        (loc.file(), loc.line())
    } else {
        ("<unknown>", 0)
    };
    
    let message = info.message().as_str().unwrap_or("<no message>");
    
    // Generate a full crash dump with registers and stack trace
    crate::crashdump::generate_crash_dump(file, line, message);
    
    // This should never be reached
    loop {
        // Use inline asm for halt since we can't call arch functions here
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
