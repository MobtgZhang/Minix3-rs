//! [ command - equivalent to test

#![no_std]
#![no_main]

const EXIT_TRUE: i32 = 0;
const EXIT_FALSE: i32 = 1;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    exit(EXIT_FALSE)
}

fn exit(_code: i32) -> ! {
    // Use syscall exit
    unsafe {
        core::arch::asm!(
            "mov eax, 1",
            "xor ebx, ebx",
            "int 0x80",
            options(nomem, nostack)
        );
    }
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); } }
}
