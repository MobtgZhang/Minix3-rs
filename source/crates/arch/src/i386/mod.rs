//! i386 (IA-32) architecture implementation.
//!
//! Mirrors the public API of the x86_64 module. All inline assembly
//! lives in [`asm`]; all low-level driver code lives in the sibling
//! submodules.


pub mod asm;
pub mod gdt;
pub mod idt;
pub mod interrupt;
pub mod paging;
pub mod serial;
pub mod syscall;
pub mod timer;
pub mod userland;

pub const NAME: &str = "i386";
pub const WORD_SIZE: usize = 4;
pub const PAGE_SIZE: usize = 4096;
pub const VIRT_BASE: usize = 0xC000_0000;

pub fn init() {
    unsafe {
        gdt::init();
        idt::init();
        <interrupt::I386Pic as crate::interrupt::InterruptController>::init();
        paging::init();
        syscall::init();
        timer::init();
    }
    common::info!("arch: i386 online");
}

pub fn halt() -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) } }
}

pub fn idle() -> ! { loop { asm::sti_hlt() } }
pub fn enable_irqs() { unsafe { asm::sti() } }
pub fn disable_irqs() -> bool { unsafe { asm::save_and_cli() } }
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::sti() } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 { unsafe { asm::rdtsc() } }
pub fn delay_us(us: u64) {
    let t0 = read_timestamp();
    while read_timestamp().wrapping_sub(t0) < us { core::hint::spin_loop(); }
}

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

pub fn kernel_phys_base() -> usize { 0x100000 }
pub fn paging_alloc() -> Option<usize> { crate::mm_phys_alloc() }
pub fn phys_to_virt(p: usize) -> usize { p }
pub fn virt_to_phys(v: usize) -> usize { v }
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}
