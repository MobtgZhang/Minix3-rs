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
pub mod usermode;
pub mod userland;

pub const NAME: &str = "aarch64";
pub const WORD_SIZE: usize = 8;
pub const PAGE_SIZE: usize = 4096;
// TTBR1 covers the upper half selected by TCR_EL1.T1SZ = 16.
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

/// Wait for the next interrupt and return so the scheduler can re-check
/// the run queues.
pub fn idle() {
    asm::wfi()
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

pub fn kernel_phys_base() -> usize { 0x40000000 }
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

/// Switch the user address space by writing TTBR0_EL1. TTBR1_EL1 remains
/// the kernel page table, so kernel mappings stay reachable.
pub fn write_page_table_root(root: u64) {
    unsafe {
        core::arch::asm!("msr ttbr0_el1, {v}", v = in(reg) root,
                         options(nostack, preserves_flags));
        core::arch::asm!("tlbi vmalle1is", options(nomem, nostack, preserves_flags));
        core::arch::asm!("isb", options(nostack, preserves_flags));
    }
}

/// AArch64 hardware does not use a TSS for the trap stack. The SP used on
/// exception entry is architecture-controlled, so this is intentionally a
/// no-op kept for the generic scheduler API.
pub fn set_kernel_stack(_top: u64) {}

/// Seed an idle/kernel context.
pub fn set_kernel_context(ctx: &mut crate::context::Context, entry: u64, stack_top: u64) {
    ctx.pc = entry;
    ctx.elr = entry;
    ctx.lr = entry;
    ctx.sp = stack_top;
    ctx.spsr = 0;
}

pub fn context_entry(ctx: &crate::context::Context) -> u64 {
    ctx.pc
}

pub fn context_stack(ctx: &crate::context::Context) -> u64 {
    ctx.sp
}

/// Resume address for a forked child: enters `svc_trampoline`, which builds
/// the user entry frame on the kernel stack and `eret`s to EL0.
pub fn user_syscall_resume() -> u64 {
    usermode::svc_trampoline as *const () as u64
}

/// Seed a user context. Builds a 5-qword user entry frame on the process
/// kernel stack: `[elr, spsr, usp, argc, argv]`. `context_switch` restores
/// `sp` from this frame and `ret`s into `svc_trampoline`, which loads
/// ELR_EL1/SPSR_EL1/SP_EL0 and `eret`s to EL0 at `entry`.
pub unsafe fn seed_user_context(
    ctx: &mut crate::context::Context,
    kstack: *mut u8,
    kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    // Stack grows down: place the 5-qword user entry frame at the top.
    let top = (kstack as u64 + kstack_size as u64) & !0xF_u64;
    let frame = (top - 5 * 8) as *mut u64;
    unsafe {
        *frame.add(0) = entry;      // elr  → ELR_EL1 (user PC)
        *frame.add(1) = 0x400;      // spsr → SPSR_EL1 (EL0t)
        *frame.add(2) = user_sp;    // usp  → SP_EL0  (user stack)
        *frame.add(3) = argc;       // x0   → argc
        *frame.add(4) = argv_base;  // x1   → argv
    }
    ctx.pc = usermode::svc_trampoline as *const () as u64;
    ctx.lr = usermode::svc_trampoline as *const () as u64;
    ctx.sp = frame as u64;
    ctx.elr = entry;
    ctx.spsr = 0x400;
    ctx.gpr[0] = argc;
    ctx.gpr[1] = argv_base;
}

/// Map one fixmap page into the kernel TTBR1 tree.
pub fn fixmap_set(virt: usize, phys: usize) {
    unsafe {
        if paging::map_region(virt, phys, 4096, 0).is_err() {
            common::warn!("fixmap: aarch64 map failed at {:#x}", virt);
        }
    }
}

/// Remove one fixmap page.
pub fn fixmap_clear(virt: usize) {
    unsafe { paging::unmap_region(virt, 4096) }
}

/// Get current TTBR1_EL1 (page table root).
pub fn get_cr3() -> u64 {
    let v: u64;
    unsafe {
        core::arch::asm!("mrs {v}, ttbr1_el1", v = out(reg) v,
                         options(nomem, nostack, preserves_flags));
    }
    v & 0xFFFF_FFFF_F000
}
/// Get kernel entry point address (used by the bootloader `_start` stub).
pub fn get_kernel_entry() -> u64 { 0 }

pub fn phys_to_virt(p: usize) -> usize { p + 0xFFFF_0000_0000_0000 }
pub fn virt_to_phys(v: usize) -> usize { v - 0xFFFF_0000_0000_0000 }
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}

/// PCIe ECAM base on QEMU's `virt` machine (AArch64).
const PCI_ECAM_BASE: usize = 0x3000_0000;

/// Read a 32-bit PCI configuration register via ECAM MMIO.
pub fn pci_cfg_read(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let addr = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((dev as usize) << 15)
        + ((func as usize) << 12)
        + (reg as usize & 0xFFF);
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

/// Write a 32-bit value to a PCI configuration register via ECAM MMIO.
pub fn pci_cfg_write(bus: u8, dev: u8, func: u8, reg: u8, val: u32) {
    let addr = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((dev as usize) << 15)
        + ((func as usize) << 12)
        + (reg as usize & 0xFFF);
    unsafe { core::ptr::write_volatile(addr as *mut u32, val) }
}
