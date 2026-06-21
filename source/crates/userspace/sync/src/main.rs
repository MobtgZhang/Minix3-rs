//! `sync` – flush filesystem buffers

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
    info!("sync: flushing filesystem buffers");
    
    unsafe {
        core::arch::asm!(
            "mov eax, 36",
            "int 0x80",
            options(nomem, nostack)
        );
    }

    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
