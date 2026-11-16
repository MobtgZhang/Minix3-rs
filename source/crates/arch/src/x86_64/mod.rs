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
pub mod usermode;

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
        // The LAPIC init masks every 8259 line; re-open the ones the
        // kernel needs (there is no working sys_irqctl unmask path yet):
        //   IRQ0 — PIT timer (drives the preemptive scheduler tick),
        //   IRQ1 — PS/2 keyboard,
        //   IRQ2 — PIC cascade (required for any slave-line interrupts).
        <interrupt::Lapic as crate::interrupt::InterruptController>::enable(0);
        <interrupt::Lapic as crate::interrupt::InterruptController>::enable(1);
        <interrupt::Lapic as crate::interrupt::InterruptController>::enable(2);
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

/// Wait for the next interrupt, then return so the caller can re-check the
/// run queues. Must NOT loop internally: the scheduler's idle task relies on
/// `idle()` returning after every wakeup, otherwise a ready process would
/// never be picked up.
pub fn idle() {
    asm::sti_hlt()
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

/// Kernel physical load address (32 MiB, above firmware low memory).
pub fn kernel_phys_base() -> usize { 0x02000000 }

/// Allocate a physical page frame. The kernel owns the physical
/// allocator; the architecture crate just forwards the call.
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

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

/// Switch the active address space (CR3).
pub fn write_page_table_root(root: u64) {
    unsafe { asm::write_cr3(root) }
}

/// Keep TSS.rsp0 pointing at the incoming process's kernel stack.
pub fn set_kernel_stack(top: u64) {
    gdt::set_rsp0(top)
}

/// Seed the kernel/idle context (x86 iret-frame convention).
pub fn set_kernel_context(ctx: &mut crate::context::Context, entry: u64, stack_top: u64) {
    ctx.rip = entry;
    ctx.rsp = stack_top;
    ctx.rflags = 0x202;
    ctx.ss = 0x10;
}

pub fn context_entry(ctx: &crate::context::Context) -> u64 {
    ctx.rip
}

pub fn context_stack(ctx: &crate::context::Context) -> u64 {
    ctx.rsp
}

/// Resume address for a forked child: the stub that pops the saved frame.
pub fn user_syscall_resume() -> u64 {
    usermode::user_syscall_resume as *const () as u64
}

/// Seed a user context and iret frame.
pub fn seed_user_context(
    ctx: &mut crate::context::Context,
    kstack: *mut u8,
    kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    unsafe {
        usermode::seed_user_context(
            ctx as *mut crate::context::Context,
            kstack,
            kstack_size,
            entry,
            user_sp,
            argc,
            argv_base,
        );
    }
}

/// Install/update one 4 KiB page in the fixmap region.
pub fn fixmap_set(virt: usize, phys: usize) {
    // Safety: the fixmap region must already have an active PML4/PDPT/PD
    // path; callers map only reserved fixmap addresses.
    unsafe {
        let cr3 = asm::read_cr3() as usize;
        let pml4_idx = (virt >> 39) & 0x1FF;
        let pdpt_idx = (virt >> 30) & 0x1FF;
        let pd_idx = (virt >> 21) & 0x1FF;
        let pt_idx = (virt >> 12) & 0x1FF;

        let pml4_entry = *(cr3 as *const u64).add(pml4_idx);
        if pml4_entry & 1 == 0 {
            common::warn!("fixmap: PML4 entry not present");
            return;
        }
        let pdpt = (pml4_entry & 0x000F_FFFF_FFFF_F000u64) as *mut u64;
        let pdpt_entry = *pdpt.add(pdpt_idx);
        if pdpt_entry & 1 == 0 {
            common::warn!("fixmap: PDPT entry not present");
            return;
        }
        let pd = (pdpt_entry & 0x000F_FFFF_FFFF_F000u64) as *mut u64;
        let pd_entry = *pd.add(pd_idx);
        if pd_entry & 1 == 0 {
            common::warn!("fixmap: PD entry not present");
            return;
        }
        if pd_entry & (1 << 7) != 0 {
            let new_entry = ((phys as u64) & !0x1F_FFFF) | (pd_entry & 0x1F_FFFF) | 1;
            *pd.add(pd_idx) = new_entry;
        } else {
            let pt = (pd_entry & 0x000F_FFFF_FFFF_F000u64) as *mut u64;
            let new_entry = ((phys as u64) & !0xFFF) | 0x7;
            *pt.add(pt_idx) = new_entry;
        }
        asm::invlpg(virt as u64);
    }
}

/// Read a 32-bit PCI configuration register via legacy I/O ports (x86).
pub fn pci_cfg_read(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    unsafe {
        let enable: u32 = 0x8000_0000
            | ((bus as u32) << 16)
            | ((dev as u32 & 0x1F) << 11)
            | ((func as u32 & 0x07) << 8)
            | (reg as u32 & 0xFC);
        core::arch::asm!("outl %eax, %dx", in("eax") enable, in("dx") 0xCF8u16,
                         options(nostack, preserves_flags, nomem));
        let val: u32;
        core::arch::asm!("inl %dx, %eax", out("eax") val, in("dx") 0xCFCu16,
                         options(nostack, preserves_flags, nomem));
        val
    }
}

/// Write a 32-bit value to a PCI configuration register via legacy I/O ports (x86).
pub fn pci_cfg_write(bus: u8, dev: u8, func: u8, reg: u8, val: u32) {
    unsafe {
        let enable: u32 = 0x8000_0000
            | ((bus as u32) << 16)
            | ((dev as u32 & 0x1F) << 11)
            | ((func as u32 & 0x07) << 8)
            | (reg as u32 & 0xFC);
        core::arch::asm!("outl %eax, %dx", in("eax") enable, in("dx") 0xCF8u16,
                         options(nostack, preserves_flags, nomem));
        core::arch::asm!("outl %eax, %dx", in("eax") val, in("dx") 0xCFCu16,
                         options(nostack, preserves_flags, nomem));
    }
}

/// Remove one fixmap page.
pub fn fixmap_clear(virt: usize) {
    // Safety: see `fixmap_set`.
    unsafe {
        let cr3 = asm::read_cr3() as usize;
        let pml4_idx = (virt >> 39) & 0x1FF;
        let pdpt_idx = (virt >> 30) & 0x1FF;
        let pd_idx = (virt >> 21) & 0x1FF;
        let pt_idx = (virt >> 12) & 0x1FF;

        let pml4_entry = *(cr3 as *const u64).add(pml4_idx);
        if pml4_entry & 1 == 0 {
            return;
        }
        let pdpt = (pml4_entry & 0x000F_FFFF_FFFF_F000u64) as *mut u64;
        let pdpt_entry = *pdpt.add(pdpt_idx);
        if pdpt_entry & 1 == 0 {
            return;
        }
        let pd = (pdpt_entry & 0x000F_FFFF_FFFF_F000u64) as *mut u64;
        let pd_entry = *pd.add(pd_idx);
        if pd_entry & 1 == 0 {
            return;
        }
        if pd_entry & (1 << 7) != 0 {
            *pd.add(pd_idx) = 0;
        } else {
            let pt = (pd_entry & 0x000F_FFFF_FFFF_F000u64) as *mut u64;
            *pt.add(pt_idx) = 0;
        }
        asm::invlpg(virt as u64);
    }
}
