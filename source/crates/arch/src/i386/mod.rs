//! i386 (IA-32) architecture implementation.
//!
//! Mirrors the public API of the x86_64 module. All inline assembly
//! lives in [`asm`]; all low-level driver code lives in the sibling
//! submodules.


pub mod asm;
pub mod gdt;
pub mod idt;
pub mod interrupt;
pub mod paging;
pub mod serial;
pub mod syscall;
pub mod timer;
pub mod userland;

pub const NAME: &str = "i386";
pub const WORD_SIZE: usize = 4;
pub const PAGE_SIZE: usize = 4096;
pub const VIRT_BASE: usize = 0xC000_0000;

pub fn init() {
    unsafe {
        gdt::init();
        idt::init();
        <interrupt::I386Pic as crate::interrupt::InterruptController>::init();
        paging::init();
        syscall::init();
        timer::init();
    }
    common::info!("arch: i386 online");
}

pub fn halt() -> ! {
    loop { unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) } }
}

pub fn idle() { asm::sti_hlt() }
pub fn enable_irqs() { unsafe { asm::sti() } }
pub fn disable_irqs() -> bool { unsafe { asm::save_and_cli() } }
pub fn restore_irqs(was_enabled: bool) { if was_enabled { unsafe { asm::sti() } } }
pub fn console_putc(b: u8) { unsafe { serial::putc(b) } }
pub fn read_timestamp() -> u64 { unsafe { asm::rdtsc() } }
pub fn delay_us(us: u64) {
    let t0 = read_timestamp();
    while read_timestamp().wrapping_sub(t0) < us { core::hint::spin_loop(); }
}

pub unsafe fn context_switch(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    asm::switch_context(prev, next)
}

pub fn kernel_phys_base() -> usize { 0x100000 }
pub fn paging_alloc() -> Option<usize> { unsafe { crate::mm_phys_alloc() } }

/// Switch the active address space (CR3).
pub fn write_page_table_root(root: u64) {
    unsafe { asm::write_cr3(root as u32) }
}

/// Keep the TSS ESP0 pointing at the incoming kernel stack.
pub fn set_kernel_stack(top: u64) {
    gdt::set_rsp0(top as u32)
}

/// Seed an idle/kernel context.
pub fn set_kernel_context(ctx: &mut crate::context::Context, entry: u64, stack_top: u64) {
    ctx.eip = entry as u32;
    ctx.esp_kernel = stack_top as u32;
    ctx.eflags = 0x202;
    ctx.ss = 0x10;
}

pub fn context_entry(ctx: &crate::context::Context) -> u64 {
    ctx.eip as u64
}

pub fn context_stack(ctx: &crate::context::Context) -> u64 {
    ctx.esp_kernel as u64
}

/// Resume address for a forked child (not wired for i386 user mode yet).
pub fn user_syscall_resume() -> u64 { 0 }

/// Seed a user context.
pub fn seed_user_context(
    ctx: &mut crate::context::Context,
    _kstack: *mut u8,
    _kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    ctx.eip = entry as u32;
    ctx.esp_user = user_sp as u32;
    ctx.eflags = 0x202;
    ctx.edi = argc as u32;
    ctx.esi = argv_base as u32;
}

/// Map one fixmap page in the 32-bit page directory.
pub fn fixmap_set(virt: usize, phys: usize) {
    unsafe {
        let cr3 = asm::read_cr3() as usize;
        let pd_idx = (virt >> 22) & 0x3FF;
        let pt_idx = (virt >> 12) & 0x3FF;
        let pd = cr3 as *mut u32;
        let pd_entry = *pd.add(pd_idx);
        if pd_entry & 1 == 0 {
            common::warn!("fixmap: i386 page directory entry not present");
            return;
        }
        let pt = (pd_entry & 0xFFFFF000) as *mut u32;
        *pt.add(pt_idx) = ((phys & 0xFFFFF000) as u32) | 0x7;
        asm::invlpg(virt as u32);
    }
}

/// Remove one fixmap page.
pub fn fixmap_clear(virt: usize) {
    unsafe {
        let cr3 = asm::read_cr3() as usize;
        let pd_idx = (virt >> 22) & 0x3FF;
        let pt_idx = (virt >> 12) & 0x3FF;
        let pd = cr3 as *mut u32;
        let pd_entry = *pd.add(pd_idx);
        if pd_entry & 1 == 0 {
            return;
        }
        let pt = (pd_entry & 0xFFFFF000) as *mut u32;
        *pt.add(pt_idx) = 0;
        asm::invlpg(virt as u32);
    }
}

/// Get current CR3 (page directory physical base).
pub fn get_cr3() -> u64 { unsafe { asm::read_cr3() as u64 } }
/// Get kernel entry point address.
pub fn get_kernel_entry() -> u64 { 0 }

pub fn phys_to_virt(p: usize) -> usize { p }
pub fn virt_to_phys(v: usize) -> usize { v }
pub fn flush_tlb() {
    unsafe { asm::flush_tlb() }
}
