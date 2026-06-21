//! AArch64 architecture implementation.
//!
//! Mirrors the public API of [`super::x86_64`]. All inline assembly
//! lives in [`asm`]; the GICv2 driver in [`interrupt`]; the UART
//! driver in [`serial`].


pub mod asm;
pub mod gicv2;
pub mod paging;
pub mod psci;
pub mod serial;
pub mod smc;
pub mod syscall;
pub mod timer;
pub mod userland;

pub const NAME: &str = "aarch64";
pub const WORD_SIZE: usize = 8;
pub const PAGE_SIZE: usize = 4096;
pub const VIRT_BASE: usize = 0xFFFF_0000_0000_0000;

pub fn init() {
    unsafe {
        paging::init();
        <gicv2::GicV2 as crate::interrupt::InterruptController>::init();
        serial::init();
        timer::init();
        syscall::init();
    }
    common::info!("arch: aarch64 online");
}

pub fn halt() -> ! {
    psci::system_off()
}

pub fn idle() -> ! {
    loop { asm::wfi() }
}

pub fn enable_irqs() { unsafe { asm::enable_irqs() } }
pub fn disable_irqs() -> bool { unsafe { asm::save_and_disable_irqs() } }
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::enable_irqs() } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 { unsafe { asm::read_cntpct() } }
pub fn delay_us(us: u64) {
    let freq = unsafe { asm::read_cntfrq() } as u64;
    let start = read_timestamp();
    let target = start + (freq * us) / 1_000_000;
    while read_timestamp() < target { core::hint::spin_loop(); }
}

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

pub fn kernel_phys_base() -> usize { 0x4008_0000 }
pub fn paging_alloc() -> Option<usize> { crate::mm_phys_alloc() }
pub fn phys_to_virt(p: usize) -> usize { p + 0xFFFF_0000_0000_0000 }
pub fn virt_to_phys(v: usize) -> usize { v - 0xFFFF_0000_0000_0000 }
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}
