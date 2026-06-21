//! `poweroff` – power down the system

#![no_std]
#![no_main]

const RB_POWEROFF: u32 = 0x0E45ABCD;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // Sync
    unsafe {
        core::arch::asm!(
            "mov eax, 36",
            "int 0x80",
            options(nomem, nostack)
        );
    }
    
    // Power off
    unsafe {
        core::arch::asm!(
            "mov eax, 169",
            "mov ebx, 0xfee1dead",
            "mov ecx, 0x28121969",
            "mov edx, {0}",
            "int 0x80",
            in(reg) RB_POWEROFF,
            options(nomem, nostack)
        );
    }
    
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
