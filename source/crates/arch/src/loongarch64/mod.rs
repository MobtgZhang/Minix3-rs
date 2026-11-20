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
/// DMW1 (VSEG8) window base used by `phys_to_virt`.
pub const VIRT_BASE: usize = 0x8000_0000_0000_0000;

/// Physical address of the shared user/kernel page-table root (PGDL/PGDH).
/// The kernel itself runs through the DMW0 window and never walks the
/// tables; the root holds user (VSEG15) mappings plus the fixmap pages
/// (VSEG outside both DMW windows), which every process shares (same as
/// the other non-x86 ports).
static ROOT_PT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Program the MMU walk geometry and enable hardware page-table walking
/// (PTW).  Requires the vCPU to advertise CPUCFG2.HPTW (QEMU `-cpu
/// la464,ptw=on`); the `csrwr` helper silently forces HPTW_EN=0 otherwise,
/// so the read-back diagnostic in `init()` verifies the bit stuck.
///
/// Walk layout (QEMU cpu-csr.h / Linux loongarch.h), 4 KiB pages:
///   PWCL: PTBASE=12 PTWIDTH=9, DIR1=21/9 (PMD), DIR2=30/9 (PUD)
///   PWCH: DIR3=39/9 (PGD), DIR4 width 0 (skipped), HPTW_EN=1 (bit 24)
unsafe fn init_ptw(root_pa: u64) {
    let pwcl = (12u64 << 0)          // PTBASE
        | (9u64 << 5)                // PTWIDTH
        | (21u64 << 10)              // DIR1_BASE
        | (9u64 << 15)               // DIR1_WIDTH
        | (30u64 << 20)              // DIR2_BASE
        | (9u64 << 25);              // DIR2_WIDTH
    let pwch = (39u64 << 0)          // DIR3_BASE
        | (9u64 << 6);               // DIR3_WIDTH
    // DIR4_WIDTH stays 0: the loop skips levels with zero width.
    asm::write_pwcl(pwcl);
    asm::write_pwch(pwch);
    // Root for both halves: user VAs (VSEG15, bit63=1) walk PGDH; anything
    // the kernel ever maps at VSEG0 walks PGDL. One shared table.
    asm::write_pgdl(root_pa);
    asm::write_pgdh(root_pa);
    // Enable hardware page-table walking last.
    asm::write_pwch(pwch | (1u64 << 24));
}

/// Allocate and install the shared page-table root, then arm PTW.
/// Called from `init()` after the DMW windows are up (the kernel keeps
/// running through DMW0 while the tables are being built).
unsafe fn init_page_tables() {
    let frame = match crate::mm_phys_alloc() {
        Some(f) => f,
        None => 0,
    };
    if frame != 0 {
        // Zero the root table (identity-mapped via DMW0).
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        ROOT_PT.store(frame as u64, core::sync::atomic::Ordering::Relaxed);
        init_ptw(frame as u64);
        common::info!(
            "paging: PTW root at {:#x} (PWCH={:#x})",
            frame,
            asm::read_pwch()
        );
    } else {
        common::warn!("paging: no frame for PTW root; user mappings disabled");
    }
}

pub fn init() {
    // Bring-up diagnostics: dump the CSRs the firmware handed us. CSR
    // numbers are the real LoongArch64 ones (CRMD=0x0, PRMD=0x1, PGDL=0x19,
    // PGDH=0x1a, DMW0/1=0x180/0x181).
    let (crmd, prmd, pgdl, pgdh, dmw0, dmw1, pwcl, pwch): (u64, u64, u64, u64, u64, u64, u64, u64);
    unsafe {
        core::arch::asm!("csrrd {v}, 0x0", v = out(reg) crmd, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x1", v = out(reg) prmd, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x19", v = out(reg) pgdl, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x1a", v = out(reg) pgdh, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x180", v = out(reg) dmw0, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x181", v = out(reg) dmw1, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x1c", v = out(reg) pwcl, options(nomem, nostack, preserves_flags));
        core::arch::asm!("csrrd {v}, 0x1d", v = out(reg) pwch, options(nomem, nostack, preserves_flags));
    }
    common::info!(
        "arch: CRMD={:#x} PRMD={:#x} PGDL={:#x} PGDH={:#x} DMW0={:#x} DMW1={:#x} PWCL={:#x} PWCH={:#x}",
        crmd, prmd, pgdl, pgdh, dmw0, dmw1, pwcl, pwch
    );
    unsafe {
        // 1. Windows first: the kernel identity-maps through DMW0 from this
        //    point on, so every later access is deterministic even if the
        //    firmware's stale TLB entries get evicted.
        paging::init();
        // 2. Shared page-table root + hardware PTW for user VAs.
        init_page_tables();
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

pub fn enable_irqs() { unsafe { asm::enable_irqs() } }
pub fn disable_irqs() -> bool { unsafe { asm::save_and_disable_irqs() } }
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::enable_irqs() } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 {
    // Stable counter via rdcntvl.w/rdcntvh.w (LLVM's spelling; implicit
    // counter 0 — the QEMU `virt` machine's 100 MHz stable counter).
    // High word first so the low word can't wrap into a new high word
    // between the two reads.
    let lo: u32;
    let hi: u32;
    unsafe {
        core::arch::asm!("rdcntvh.w {v}", v = out(reg) hi,
                         options(nomem, nostack, preserves_flags));
        core::arch::asm!("rdcntvl.w {v}", v = out(reg) lo,
                         options(nomem, nostack, preserves_flags));
    }
    ((hi as u64) << 32) | lo as u64
}
pub fn delay_us(us: u64) {
    let start = read_timestamp();
    let freq = 100_000_000u64; // QEMU virt stable counter: 100 MHz
    let target = start + (freq / 1_000_000) * us;
    while read_timestamp() < target { core::hint::spin_loop(); }
}

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    // This must NOT be a plain Rust call to `switch_context`. LLVM compiles
    // a trivial wrapper like this as a *tail call* (`pcaddu18i $ra, x;
    // jirl $ra, $ra, y`), which clobbers $ra with the address of the
    // instruction after the pair -- i.e. inside this wrapper. Since
    // `switch_context` stores $ra as the outgoing task's resume address,
    // the resumed task would jump back into whatever function happens to
    // follow this wrapper in .text (observed: `arch::init`, producing an
    // infinite re-entry loop once the suspended boot-chain task is picked
    // again). An inline-asm `bl` is a plain call the compiler cannot turn
    // into a tail call, so `switch_context` is entered with $ra pointing
    // at this wrapper's continuation -- a valid resume point. With
    // `clobber_abi()` the wrapper also keeps a real frame that restores
    // the caller's $ra/callee-saved registers when the task is resumed.
    //
    // `switch_context` is a normal Rust function: its parameters arrive
    // in the ABI argument registers $a0 (prev) and $a1 (next) -- its own
    // inline asm then copies them into $t6/$t5.  `in(reg)` here would let
    // LLVM choose *any* registers for the staging, leaving $a0/$a1 stale;
    // the callee's entry copy would then re-stage $t6/$t5 from that
    // garbage (observed: save into a zeroed region, restore from zeros ->
    // `jr 0` with $sp=0).  So the arguments MUST be pinned to $a0/$a1.
    core::arch::asm!(
        "bl {sw}",
        in("$a0") prev,
        in("$a1") next,
        sw = sym asm::switch_context,
        clobber_abi("C"),
    );
}

pub fn kernel_phys_base() -> usize { 0x100000 }
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

/// Switch the active address space by programming PGDL/PGDH (CSR 0x19/0x1a)
/// with the root table's physical address.  The kernel itself runs through
/// the DMW0 window, so this only affects user-mode (VSEG15) translations;
/// a flush is only needed when the root actually changes.
pub fn write_page_table_root(root: u64) {
    let cur = ROOT_PT.load(core::sync::atomic::Ordering::Relaxed);
    if root != 0 && root != cur {
        ROOT_PT.store(root, core::sync::atomic::Ordering::Relaxed);
        unsafe {
            asm::write_pgdl(root);
            asm::write_pgdh(root);
            // TLB entries tagged with the old root's translations must go;
            // the kernel keeps executing through DMW0, so a full flush is
            // safe at any point.
            asm::invtlb_all();
        }
    }
}

/// Set the kernel stack to use for exceptions arriving from PLV3.
pub fn set_kernel_stack(top: u64) {
    unsafe {
        core::arch::asm!("csrwr {top}, 0x30", top = inout(reg) top => _, options(nostack));
    }
}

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

/// Resume from the child's saved trap frame.
pub fn user_syscall_resume() -> u64 {
    usermode::trap_resume as *const () as u64
}

/// Seed a user context with the frame consumed by the common trap return.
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
    let frame = (top - core::mem::size_of::<usermode::TrapFrame>() as u64) as *mut usermode::TrapFrame;
    unsafe {
        frame.write(usermode::TrapFrame::user(entry, user_sp, argc, argv_base));
    }
    set_kernel_context(ctx, user_syscall_resume(), frame as u64);
}

/// Install one fixmap page: map `virt` → `phys` through the shared PTW
/// root. The fixmap VSEG is outside both DMW windows, so it must be
/// page-table mapped; the leaf is kernel-only writable
/// (`paging::KERNEL_RW_LEAF`).
pub fn fixmap_set(virt: usize, phys: usize) {
    unsafe {
        if let Err(e) = paging::map_region(virt, phys, 4096, paging::KERNEL_RW_LEAF) {
            common::warn!("fixmap: loongarch map failed at {:#x}: {}", virt, e);
        }
    }
}

/// Remove one fixmap page (zero the leaf; the PTW root tables stay).
pub fn fixmap_clear(virt: usize) {
    unsafe { paging::unmap_region(virt, 4096) }
}

/// Translate a physical address to its DMW1 direct-map virtual address.
pub fn phys_to_virt(p: usize) -> usize { paging::phys_to_virt(p) }
/// Translate a DMW1 direct-map virtual address back to its physical address.
pub fn virt_to_phys(v: usize) -> usize { paging::virt_to_phys(v) }

/// Get current page-table root from the PGDL CSR (lower-half root; both
/// halves always share the same root table on this port).
pub fn get_cr3() -> u64 {
    ROOT_PT.load(core::sync::atomic::Ordering::Relaxed)
}
/// Get kernel entry point address.
pub fn get_kernel_entry() -> u64 { 0 }

pub fn flush_tlb() {
    // User mappings live in real page tables, so mapping changes need a
    // genuine TLB invalidate.  The kernel keeps running through DMW0.
    unsafe { asm::invtlb_all() }
}

/// PCIe ECAM base on QEMU's `virt` machine (LoongArch).
/// QEMU places the ECAM at 0x20000000 (128 MiB, one MiB per bus); the
/// kernel reaches it through the DMW direct map (physical == virtual).
const PCI_ECAM_BASE: usize = 0x2000_0000;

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
