//! Panic handler shared by every user-mode binary.
//!
//! In a real Minix3 system the panic message would be routed through KLOG
//! (the kernel log driver), but for now we simply abort the task so the
//! user-mode scheduler can reap it.

#[panic_handler]
pub fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }
}