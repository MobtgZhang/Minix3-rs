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
pub mod usermode;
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

/// Wait for the next interrupt and return so the scheduler can re-check
/// the run queues.
pub fn idle() {
    unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) }
}

pub fn enable_irqs() { unsafe { core::arch::asm!("csrwr {v}, 0x4", v = in(reg) 0x4u32, options(nostack, preserves_flags)) } }
pub fn disable_irqs() -> bool {
    let prev: u32;
    unsafe { core::arch::asm!("csrrd {v}, 0x4", v = out(reg) prev, options(nostack, preserves_flags)) };
    unsafe { core::arch::asm!("csrwr {v}, 0x4", v = in(reg) 0x0u32, options(nostack, preserves_flags)) };
    (prev & 0x4) == 0
}
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { core::arch::asm!("csrwr {v}, 0x4", v = in(reg) 0x4u32, options(nostack, preserves_flags)) } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("csrrd {v}, 0x1", v = out(reg) v, options(nomem, nostack, preserves_flags)); }
    v
}
pub fn delay_us(us: u64) {
    let start = read_timestamp();
    let freq = 2_000_000_000 / 2;
    let target = start + (freq / 1_000_000) * us;
    while read_timestamp() < target { core::hint::spin_loop(); }
}

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

pub fn kernel_phys_base() -> usize { 0x100000 }
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

/// Switch the active address space by programming the PGDL/PGDH CSRs.
/// LoongArch uses a 4-level page table (PGDL→PGDH→PGDP→PGPTE) rooted at
/// the physical address in `root`.
pub fn write_page_table_root(root: u64) {
    unsafe {
        core::arch::asm!("csrwr {v}, 0x10", v = in(reg) (root as u32),
                         options(nostack, preserves_flags));
        core::arch::asm!("csrwr {v}, 0x11", v = in(reg) (root >> 32),
                         options(nostack, preserves_flags));
        core::arch::asm!("nop", options(nostack, preserves_flags));
    }
}

/// No TSS on LoongArch; trap stack state is held in the exception frame.
pub fn set_kernel_stack(_top: u64) {}

/// Seed an idle/kernel context.
pub fn set_kernel_context(ctx: &mut crate::context::Context, entry: u64, stack_top: u64) {
    ctx.era = entry;
    ctx.ra = entry;          // context_switch returns via `jr $ra`
    ctx.sp = stack_top;
    ctx.prmd = 0;
}

pub fn context_entry(ctx: &crate::context::Context) -> u64 {
    ctx.era
}

pub fn context_stack(ctx: &crate::context::Context) -> u64 {
    ctx.sp
}

/// Resume address for a forked child: enters `syscall_trampoline`, which
/// builds the user entry frame on the kernel stack and `ertn`s to U-mode.
pub fn user_syscall_resume() -> u64 {
    usermode::syscall_trampoline as *const () as u64
}

/// Seed a user context. Builds a 9-qword user entry frame on the process
/// kernel stack: `[era, prmd, usp, a0=0, a1=argc, a2=argv_base, a3..a5]`.
/// `context_switch` restores `sp` from this frame and `jr`s into
/// `syscall_trampoline`, which loads era/prmd/sp and `ertn`s to U-mode.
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
        *frame.add(0) = entry;      // era  → user PC
        *frame.add(1) = 0x1000;     // prmd → U-mode (PIE=1, PPL=0, ...)
        *frame.add(2) = user_sp;    // usp  → user stack pointer
        *frame.add(3) = 0;          // a0   → fork returns 0 in child
        *frame.add(4) = argc;       // a1   = argc
        *frame.add(5) = argv_base;  // a2   = argv_base
        *frame.add(6) = 0;          // a3
        *frame.add(7) = 0;          // a4
        *frame.add(8) = 0;          // a5
    }
    ctx.era = usermode::syscall_trampoline as *const () as u64;
    ctx.ra = usermode::syscall_trampoline as *const () as u64;
    ctx.sp = frame as u64;
    ctx.prmd = 0;
    ctx.a0 = argc;
    ctx.a1 = argv_base;
}

/// Map one fixmap page through the DMW direct map when possible.
pub fn fixmap_set(virt: usize, phys: usize) {
    if paging::translate(virt).is_some() {
        common::debug!("fixmap: loongarch direct-map entry at {:#x}", virt);
    } else {
        common::warn!("fixmap: loongarch page-table mapping not implemented for {:#x}", virt);
    }
    let _ = phys;
}

/// Remove a fixmap page (DMW mappings are structural and cannot be removed).
pub fn fixmap_clear(_virt: usize) {}

/// Translate a physical address to its DMW1 direct-map virtual address.
pub fn phys_to_virt(p: usize) -> usize { paging::phys_to_virt(p) }
/// Translate a DMW1 direct-map virtual address back to its physical address.
pub fn virt_to_phys(v: usize) -> usize { paging::virt_to_phys(v) }

/// Get current page-table root from PGDL/PGDH CSRs.
pub fn get_cr3() -> u64 {
    let lo: u64;
    let hi: u64;
    unsafe {
        core::arch::asm!("csrrd {v}, 0x10", v = out(reg) lo,
                         options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x11", v = out(reg) hi,
                         options(nomem, nostack, preserves_flags));
    }
    (hi << 32) | (lo & 0xFFFF_FFFF)
}
/// Get kernel entry point address.
pub fn get_kernel_entry() -> u64 { 0 }

pub fn flush_tlb() {
    unsafe { core::arch::asm!("nop", options(nostack, preserves_flags)) }
}

/// PCIe ECAM base on QEMU's `virt` machine (LoongArch).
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
