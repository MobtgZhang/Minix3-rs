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
        // (unmapped → triple fault).  sscratch holds this hart's kernel sp
        // for the trap_entry sp/sscratch swap.
        //
        // NOTE: medeleg/mideleg/sie are already programmed by OpenSBI
        // (see MIDELEG=0x1666, MEDELEG=0xf4b509 in the OpenSBI banner).
        // medeleg is M-mode-only — writing it from S-mode raises an
        // illegal-instruction exception.  We only install stvec/sscratch here.
        let ksp: usize;
        core::arch::asm!("mv {ksp}, sp", ksp = out(reg) ksp, options(nostack, preserves_flags));
        asm::write_stvec(usermode::trap_entry as u64);
        asm::write_sscratch(ksp as u64);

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

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

pub fn kernel_phys_base() -> usize { 0x84000000 }
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

/// Switch the active address space. Sv48 `satp` stores the root physical
/// page number in its low bits; callers pass the raw root physical address.
pub fn write_page_table_root(root: u64) {
    unsafe {
        let satp = (8u64 << 60) | ((root >> 12) & ((1u64 << 44) - 1));
        core::arch::asm!("csrw satp, {v}", v = in(reg) satp,
                         options(nostack, preserves_flags));
        core::arch::asm!("sfence.vma", options(nostack, preserves_flags));
    }
}

/// RISC-V has no TSS; exception entry uses a saved supervisor stack.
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

/// Resume address for a forked child: enters `ecall_trampoline`, which builds
/// the user entry frame on the kernel stack and `sret`s to U-mode.
pub fn user_syscall_resume() -> u64 {
    usermode::ecall_trampoline as *const () as u64
}

/// Seed a user context. Builds a 9-qword user entry frame on the process
/// kernel stack: `[sepc, sstatus, usp, a0=0, a1=argc, a2=argv_base, a3..a5]`.
/// `context_switch` restores `sp` from this frame and `ret`s into
/// `ecall_trampoline`, which loads sepc/sstatus/sp and `sret`s to U-mode.
pub unsafe fn seed_user_context(
    ctx: &mut crate::context::Context,
    kstack: *mut u8,
    kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    let top = (kstack as u64 + kstack_size as u64) & !0xF_u64;
    let frame = (top - 9 * 8) as *mut u64;
    unsafe {
        *frame.add(0) = entry;      // sepc
        *frame.add(1) = 0;          // sstatus (SPP=0 → user mode)
        *frame.add(2) = user_sp;    // usp (user stack pointer)
        *frame.add(3) = 0;          // a0 = fork returns 0 in child
        *frame.add(4) = argc;       // a1 = argc
        *frame.add(5) = argv_base;  // a2 = argv_base
        *frame.add(6) = 0;          // a3
        *frame.add(7) = 0;          // a4
        *frame.add(8) = 0;          // a5
    }
    ctx.pc = usermode::ecall_trampoline as *const () as u64;
    ctx.sepc = entry;
    ctx.ra = usermode::ecall_trampoline as *const () as u64;
    ctx.sp = frame as u64;
    ctx.sstatus = 0;
    ctx.a0 = argc;
    ctx.a1 = argv_base;
}

/// Map one fixmap page.
pub fn fixmap_set(virt: usize, phys: usize) {
    unsafe {
        let flags = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 6); // V|R|W|A
        if paging::map_region(virt, phys, 4096, flags).is_err() {
            common::warn!("fixmap: riscv64 map failed at {:#x}", virt);
        }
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
