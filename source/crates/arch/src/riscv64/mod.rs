//! RISC-V (rv64) architecture implementation.
//!
//! Mirrors the public API of [`super::x86_64`]. All inline assembly
//! lives in [`asm`]; the SBI bridge in [`sbi`]; the PLIC driver in
//! [`plic`].


pub mod asm;
pub mod paging;
pub mod plic;
pub mod sbi;
pub mod serial;
pub mod syscall;
pub mod timer;
pub mod usermode;
pub mod userland;

pub const NAME: &str = "riscv64";
pub const WORD_SIZE: usize = 8;
pub const PAGE_SIZE: usize = 4096;
pub const VIRT_BASE: usize = 0xFFFF_FFC0_0000_0000;

pub fn init() {
    unsafe {
        // Install the supervisor trap vector BEFORE enabling the MMU, so
        // any exception after `csrw satp` (e.g. the first instruction fetch
        // with paging on) vectors to a valid handler instead of stvec == 0
        // (unmapped → triple fault). Reserve sscratch for the U-mode stack
        // switch; it remains zero while executing in S-mode.
        //
        // NOTE: medeleg/mideleg/sie are already programmed by OpenSBI
        // (see MIDELEG=0x1666, MEDELEG=0xf4b509 in the OpenSBI banner).
        // medeleg is M-mode-only — writing it from S-mode raises an
        // illegal-instruction exception.  We only install stvec/sscratch here.
        let trap_entry_ptr = usermode::trap_entry as unsafe extern "C" fn();
        asm::write_stvec(trap_entry_ptr as usize as u64);
        asm::write_sscratch(0);
        // sstatus.SUM (bit 18): allow S-mode to touch U-mode pages. The
        // kernel writes user buffers in kernel mode on every syscall path
        // (read/stat/getdents/...) and exec builds the argv stack through
        // user virtual addresses — on x86 the same is true because SMAP is
        // not enabled. Without SUM those stores would raise access faults.
        core::arch::asm!(
            "li {t}, {sum}",
            "csrs sstatus, {t}",
            t = out(reg) _,
            sum = const 1u64 << 18,
            options(nostack, preserves_flags)
        );
        // sstatus.FS (bits 14:13) = 0b11: enable the floating-point unit.
        // OpenSBI boots us with FS=Off, and the GPU console's font
        // renderer (fontlib scaling path) executes fcvt/fmv.w.x in
        // kernel mode — with FS=Off every such instruction raises an
        // illegal-instruction trap, which previously looped the console
        // renderer against the trap handler. Enable FP for both S and U
        // modes; .fprf is not requested from codegen (see build), but the
        // kernel itself compiles FP only for the fontlib path.
        core::arch::asm!(
            "li {t}, {fs}",
            "csrs sstatus, {t}",
            t = out(reg) _,
            fs = const 0b11 << 13,
            options(nostack, preserves_flags)
        );
        // sie: unmask the S-mode interrupt sources. OpenSBI delegates
        // SSIP/STIP/SEIP via mideleg, but never enables them in sie —
        // without STIE the SBI-armed timer interrupt never reaches us and
        // the idle task's `wfi` sleeps forever.
        core::arch::asm!(
            "li {t}, {bits}",
            "csrs sie, {t}",
            t = out(reg) _,
            bits = const (1 << 1) | (1 << 5) | (1 << 9), // SSIE|STIE|SEIE
            options(nostack, preserves_flags)
        );

        paging::init();
        <plic::Plic as crate::interrupt::InterruptController>::init();
        serial::init();
        timer::init();
        syscall::init();
    }
    common::info!("arch: riscv64 online");
}

pub fn halt() -> ! { sbi::shutdown() }

/// Wait for the next interrupt and return so the scheduler can re-check
/// the run queues.
pub fn idle() {
    asm::wfi()
}

pub fn enable_irqs() { unsafe { asm::enable_irqs() } }
pub fn disable_irqs() -> bool { unsafe { asm::save_and_disable_irqs() } }
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::enable_irqs() } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 { unsafe { asm::read_time() } }
pub fn delay_us(us: u64) {
    let freq = 10_000_000; // OpenSBI default 10 MHz tick – configurable later.
    let start = read_timestamp();
    let target = start + (freq / 1_000_000) * us;
    while read_timestamp() < target { core::hint::spin_loop(); }
}

// Naked tail jump into `asm::switch_context`, in assembly so it can never
// gain a prologue or be compiled as a `jalr`.
//
// `switch_context` has no prologue and stores the LIVE `ra` and `sp` into
// `*prev` as the task's resume point (the resumed task `ret`s to the saved
// `ra` with the saved `sp`). The chain
// `schedule_inner -> context_switch -> switch_context` must therefore
// preserve the caller's return address and stack pointer exactly like the
// aarch64 tail call does (a plain `b` never touches x30). A RISC-V `jalr`
// always writes `ra`, so both a compiler-emitted tail call and any Rust
// wrapper that "calls" the switch poisoned every resumed task's
// `Context.ra` with the address of whatever the linker placed after the
// call site — resumed tasks jumped into `fixmap_set` and `ret`-looped
// there until the timer preempted them (the `fixmap: riscv64 map failed`
// spam). `jr` writes nothing; `la` only uses `t0`, a caller-saved
// register no resumption depends on.
core::arch::global_asm!(
    ".text
    .globl minix_riscv_ctxsw
minix_riscv_ctxsw:
    la  t0, {inner}
    jr  t0
    ",
    inner = sym asm::switch_context,
);

extern "C" {
    #[link_name = "minix_riscv_ctxsw"]
    // Jump to `switch_context` preserving `ra`/`sp`. Declared `extern "C"`
    // so the compiler must emit a real call (setting `ra` to the caller's
    // resume address) and can never inline a frame or a tail-call `jalr`
    // into the chain. Call within `unsafe`.
    pub fn context_switch(
        prev: *mut crate::context::Context,
        next: *const crate::context::Context,
    );
}

pub fn kernel_phys_base() -> usize { 0x84000000 }
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

/// Switch the active address space. Sv48 `satp` stores the root physical
/// page number in its low bits; callers pass the raw root physical address.
pub fn write_page_table_root(root: u64) {
    unsafe {
        // MODE 9 = Sv48 — the same format `paging::init` builds. Mode 8
        // (Sv39) would make the MMU walk a completely different tree.
        let satp = (9u64 << 60) | ((root >> 12) & ((1u64 << 44) - 1));
        core::arch::asm!("csrw satp, {v}", v = in(reg) satp,
                         options(nostack, preserves_flags));
        core::arch::asm!("sfence.vma", options(nostack, preserves_flags));
    }
}

pub fn set_kernel_stack(_top: u64) {}

/// Seed an idle/kernel context.
pub fn set_kernel_context(ctx: &mut crate::context::Context, entry: u64, stack_top: u64) {
    ctx.pc = entry;
    ctx.sepc = entry;
    ctx.ra = entry;          // context_switch returns via `ret` to `ra`
    ctx.sp = stack_top;
    ctx.sstatus = 0;
}

pub fn context_entry(ctx: &crate::context::Context) -> u64 {
    ctx.pc
}

pub fn context_stack(ctx: &crate::context::Context) -> u64 {
    ctx.sp
}

/// Resume from a saved user trap frame.
pub fn user_syscall_resume() -> u64 {
    usermode::trap_resume_entry as *const () as u64
}

/// Seed the register frame for the first return to U-mode.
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
    let frame = unsafe { usermode::user_frame(top, entry, user_sp, argc, argv_base) };
    set_kernel_context(ctx, user_syscall_resume(), frame);
}

/// Map one fixmap page.
pub fn fixmap_set(virt: usize, phys: usize) {
    unsafe {
        let flags = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 6); // V|R|W|A
        let _ = paging::map_region(virt, phys, 4096, flags);
    }
}

/// Remove one fixmap page.
pub fn fixmap_clear(virt: usize) {
    unsafe { paging::unmap_region(virt, 4096) }
}

/// Get the current page-table root as a physical address.
pub fn get_cr3() -> u64 {
    let v: u64;
    unsafe {
        core::arch::asm!("csrr {v}, satp", v = out(reg) v,
                         options(nomem, nostack, preserves_flags));
    }
    // satp.ppn occupies bits 0..43; the root frame address is ppn << 12.
    (v & ((1u64 << 44) - 1)) << 12
}
/// Get kernel entry point address.
pub fn get_kernel_entry() -> u64 { 0 }

pub fn phys_to_virt(p: usize) -> usize { p + 0xFFFF_FFC0_0000_0000 }
pub fn virt_to_phys(v: usize) -> usize { v - 0xFFFF_FFC0_0000_0000 }
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}

/// PCIe ECAM base on QEMU's `virt` machine (RISC-V).
const PCI_ECAM_BASE: usize = 0x3000_0000;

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
