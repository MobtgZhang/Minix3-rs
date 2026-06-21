//! `false` – do nothing, unsuccessfully

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe { core::arch::asm!("mov eax, 1; mov ebx, 1; int 0x80", options(nomem, nostack)); }
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}
