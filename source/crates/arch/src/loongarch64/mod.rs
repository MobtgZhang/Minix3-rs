//! LoongArch64 architecture implementation.
//!
//! Mirrors the public API of [`super::x86_64`]. All inline assembly
//! lives in [`asm`]; the IPI/EXTIOI driver in [`ls7a`].


pub mod asm;
pub mod ls7a;
pub mod paging;
pub mod serial;
pub mod syscall;
pub mod timer;
pub mod userland;

pub const NAME: &str = "loongarch64";
pub const WORD_SIZE: usize = 8;
pub const PAGE_SIZE: usize = 4096;
pub const VIRT_BASE: usize = 0x9000_0000_0000_0000;

pub fn init() {
    unsafe {
        paging::init();
        <ls7a::Ls7a as crate::interrupt::InterruptController>::init();
        serial::init();
        timer::init();
        syscall::init();
    }
    common::info!("arch: loongarch64 online");
}

pub fn halt() -> ! {
    ls7a::shutdown()
}

pub fn idle() -> ! {
    loop { asm::idle() }
}

pub fn enable_irqs() { unsafe { asm::enable_irqs() } }
pub fn disable_irqs() -> bool { unsafe { asm::save_and_disable_irqs() } }
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::enable_irqs() } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 { unsafe { asm::read_tcfg() } }
pub fn delay_us(us: u64) {
    let start = read_timestamp();
    let freq = asm::cpufreq() as u64;
    let target = start + (freq / 1_000_000) * us;
    while read_timestamp() < target { core::hint::spin_loop(); }
}

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

pub fn kernel_phys_base() -> usize { 0x9000_0000_2000_0000 }
pub fn paging_alloc() -> Option<usize> { crate::mm_phys_alloc() }
pub fn phys_to_virt(p: usize) -> usize { p + 0x9000_0000_0000_0000 }
pub fn virt_to_phys(v: usize) -> usize { v - 0x9000_0000_0000_0000 }
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}
