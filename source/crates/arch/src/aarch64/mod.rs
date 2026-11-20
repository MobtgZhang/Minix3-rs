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
        // Install the EL1 exception vector table. Without it every SVC,
        // IRQ and abort fell through to the (U)EFI firmware handler,
        // which just spun: the timer never ticked and the scheduler
        // starved in its `wfi` idle loop.
        asm::write_vbar(usermode::vector_table());
        asm::isb();
        // CPACR_EL1.FPEN = 0b11: explicitly enable the FP unit for EL0 and
        // EL1. The firmware (UEFI) happens to leave it enabled, but we must
        // not rely on that: the GPU console's fontlib scaling path executes
        // FP instructions in kernel mode, and FPEN=Off turns every one of
        // them into a trap (the riscv64 boot did exactly that until its
        // sstatus.FS was enabled explicitly).
        core::arch::asm!(
            "mrs {v}, cpacr_el1",
            "orr {v}, {v}, #0x300000", // FPEN bits [23:22] = 0b11
            "msr cpacr_el1, {v}",
            v = out(reg) _,
            options(nostack, preserves_flags)
        );
        core::arch::asm!("isb", options(nostack, preserves_flags));
    }
    common::info!("arch: aarch64 online");
}

/// Unrecoverable stop. This must never return and must never depend on
/// firmware cooperation: QEMU's `-no-shutdown` makes PSCI SYSTEM_OFF a
/// no-op that *returns* (the firmware logs the request and hands control
/// straight back), which used to turn every panic into an endless
/// fault-and-continue loop that walked the stack down through the kernel
/// image. Mask everything and spin in low power forever instead.
pub fn halt() -> ! {
    unsafe {
        asm::disable_irqs();
        loop {
            core::arch::asm!("wfi", options(nomem, nostack, preserves_flags));
        }
    }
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

// Naked tail jump into `asm::switch_context`, in assembly so it can never
// gain a prologue or be compiled as a non-tail `bl`.
//
// `switch_context` has no prologue and stores the LIVE x30 and sp into
// `*prev` as the task's resume point (the resumed task `ret`s to the saved
// x30 with the saved sp). The chain
// `schedule_inner -> context_switch -> switch_context` must therefore
// preserve the caller's x30 exactly like the riscv64 tail jump preserves
// `ra`: a plain Rust wrapper `bl`s `switch_context`, which clobbers x30
// with the wrapper's own resume address — and every context saved from
// then on resumed into whatever the linker placed right after the
// 8-byte wrapper (`arch::aarch64::init` in the current layout), looping
// arch::init forever and leaking a PGD per pass until the frame
// allocator ran dry. `b` writes nothing.
core::arch::global_asm!(
    ".text
    .globl minix_aarch64_ctxsw
minix_aarch64_ctxsw:
    b   {inner}
    ",
    inner = sym asm::switch_context,
);

extern "C" {
    #[link_name = "minix_aarch64_ctxsw"]
    // Tail jump into `switch_context` preserving x0/x1 (the argument
    // registers) and x30 (the outer caller's resume address, which
    // `switch_context` stores into `*prev` as the resume point). Declared
    // `extern "C"` so the compiler must emit a real call (setting x30 to
    // the caller's resume address) and can never inline a frame or a
    // non-tail `bl` into the chain. Call within `unsafe`.
    pub fn context_switch(
        prev: *mut crate::context::Context,
        next: *const crate::context::Context,
    );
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

pub fn user_syscall_resume() -> u64 {
    syscall::trap_resume as *const () as u64
}

/// Seed the register frame for the first return to EL0.
pub unsafe fn seed_user_context(
    ctx: &mut crate::context::Context,
    kstack: *mut u8,
    kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    let top = (kstack as usize + kstack_size) & !0xf;
    let frame = unsafe { syscall::TrapFrame::user(entry, user_sp, argc, argv_base).push(top) };
    set_kernel_context(ctx, user_syscall_resume(), frame);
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

/// Get the current process page-table root. Like x86_64's CR3, this is the
/// root the *user half* is mapped through — TTBR0_EL1 on AArch64. TTBR1
/// stays on the shared kernel root and only serves upper-half accesses.
pub fn get_cr3() -> u64 {
    let v: u64;
    unsafe {
        core::arch::asm!("mrs {v}, ttbr0_el1", v = out(reg) v,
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
/// With `highmem-ecam=off` the ECAM sits at 0x3f000000 (16 MiB, one MiB
/// per bus), just below the RAM window at 0x40000000.
const PCI_ECAM_BASE: usize = 0x3f00_0000;

/// Read a 32-bit PCI configuration register via ECAM MMIO.
pub fn pci_cfg_read(bus: u8, dev: u8, func: u8, reg: u16) -> u32 {
    let addr = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((dev as usize) << 15)
        + ((func as usize) << 12)
        + (reg as usize & 0xFFF);
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

/// Write a 32-bit value to a PCI configuration register via ECAM MMIO.
pub fn pci_cfg_write(bus: u8, dev: u8, func: u8, reg: u16, val: u32) {
    let addr = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((dev as usize) << 15)
        + ((func as usize) << 12)
        + (reg as usize & 0xFFF);
    unsafe { core::ptr::write_volatile(addr as *mut u32, val) }
}
