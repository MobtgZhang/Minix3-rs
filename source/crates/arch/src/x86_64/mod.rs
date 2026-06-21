//! x86_64 architecture implementation.
//!
//! This module exposes a uniform set of entry points used by the
//! rest of the kernel. All raw inline assembly lives in
//! [`asm`]; all low-level driver code lives in the sibling submodules
//! (`gdt`, `idt`, `paging`, `serial`, `timer`, `interrupt`).
//!
//! Other crates access these functions through `arch::current` and
//! `arch::current::NAME`; they never need to know which ISA they
//! are running on.


pub mod asm;
pub mod gdt;
pub mod idt;
pub mod interrupt;
pub mod paging;
pub mod serial;
pub mod syscall;
pub mod timer;
pub mod userland;

pub const NAME: &str = "x86_64";
pub const WORD_SIZE: usize = 8;
pub const PAGE_SIZE: usize = 4096;
pub const VIRT_BASE: usize = 0xFFFF_8000_0000_0000;

/// First architecture entry point: install GDT, IDT, paging, syscall.
pub fn init() {
    unsafe {
        gdt::init();
        idt::init();
        <interrupt::Lapic as crate::interrupt::InterruptController>::init();
        let _ = paging::init();
        syscall::init();
        timer::init();
    }
    common::info!("arch: x86_64 online (GDT/IDT/paging/syscalls/timer)");
}

/// Halt forever.
pub fn halt() -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) } }
}

/// Wait for the next interrupt.
pub fn idle() -> ! {
    loop { asm::sti_hlt() }
}

/// Re-enable hardware interrupts.
pub fn enable_irqs() { unsafe { asm::sti() } }

/// Disable hardware interrupts and return the previous IF state.
pub fn disable_irqs() -> bool { unsafe { asm::save_and_cli() } }

/// Restore the previous IRQ state.
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::sti() } } }

/// Print one byte to COM1.
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }

/// Read the TSC.
pub fn read_timestamp() -> u64 { unsafe { asm::rdtsc() } }

/// Spin-wait using a calibrated TSC delta.
pub fn delay_us(us: u64) {
    let start = read_timestamp();
    let per_us = asm::tsc_per_us();
    let target = start + per_us.saturating_mul(us);
    while read_timestamp() < target {
        core::hint::spin_loop();
    }
}

/// Low-level context switch. Saves the outgoing context into `*prev`
/// and loads the incoming context from `*next`.
///
/// # Safety
/// `prev` and `next` must be valid, aligned pointers to a `Context`.
pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

/// Kernel physical load address (defaults to 1 MiB, overridable).
pub fn kernel_phys_base() -> usize { 0x100000 }

/// Allocate a physical page frame. The kernel owns the physical
/// allocator; the architecture crate just forwards the call.
pub fn paging_alloc() -> Option<usize> { crate::mm_phys_alloc() }

/// Identity map: virtual = physical.
pub fn phys_to_virt(p: usize) -> usize { p }
pub fn virt_to_phys(v: usize) -> usize { v }

/// Flush the TLB.
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}

/// Get current CR3 value (page table root)
pub fn get_cr3() -> u64 {
    unsafe { asm::read_cr3() }
}

/// Get kernel entry point address
/// 
/// Returns the address where the kernel entry point is located.
/// This is architecture-specific and typically points to _start.
pub fn get_kernel_entry() -> u64 {
    // This should be set by the linker or bootloader
    // For now, return 0 - the actual value should come from
    // the boot information or linker script
    0
}
