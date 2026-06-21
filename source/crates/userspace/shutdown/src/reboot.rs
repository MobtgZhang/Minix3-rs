//! `reboot` – restart the system

#![no_std]
#![no_main]

use common::info;

const RB_REBOOT: u32 = 0x01234567;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("reboot: starting");
    
    // Sync first
    unsafe {
        core::arch::asm!(
            "mov eax, 36",
            "int 0x80",
            options(nomem, nostack)
        );
    }
    
    // Reboot
    unsafe {
        core::arch::asm!(
            "mov eax, 169",
            "mov ebx, 0xfee1dead",
            "mov ecx, 0x28121969",
            "mov edx, {0}",
            "int 0x80",
            in(reg) RB_REBOOT,
            options(nomem, nostack)
        );
    }
    
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
