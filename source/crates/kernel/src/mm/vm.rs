//! Process virtual address space.
//!
//! In the scaffold we keep a single shared virtual address space: the
//! kernel half is identity-mapped (or remapped to high memory for
//! higher-half kernels), and every user process shares the same linear
//! range. A future iteration adds proper fork-time address space cloning.

#![no_std]

/// Top of the user address space. On 64-bit ISAs this is 0x7FFF_FFFF_F000;
/// on i386 the canonical top is 0xC000_0000 - 0x1000.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
pub const USER_TOP: usize = 0x0000_7FFF_FFFF_F000;
#[cfg(target_arch = "x86")]
pub const USER_TOP: usize = 0xC000_0000 - 0x1000;
/// Default stack top for user processes.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
pub const USER_STACK_TOP: usize = 0x0000_7FFF_FF00_0000;
#[cfg(target_arch = "x86")]
pub const USER_STACK_TOP: usize = 0xBFFF_FF00;
/// Default initial stack size.
pub const USER_STACK_SIZE: usize = 1 * 1024 * 1024;
/// Where the kernel is mapped in higher-half kernels.
pub const KERNEL_BASE: usize = arch::current::VIRT_BASE;

pub fn init() {
    common::info!(
        "vm: virtual address space manager online (kernel base {:#x}, user top {:#x})",
        KERNEL_BASE, USER_TOP
    );
}

/// Reserve a region of the user address space for a new mapping.
/// In the scaffold this is a deterministic bump allocator; real code
/// would consult an AVL tree of VM areas.
pub fn alloc_user_range(size: usize, _align: usize) -> Option<usize> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    static mut NEXT: usize = 0x0000_4000_0000_0000;
    #[cfg(target_arch = "x86")]
    static mut NEXT: usize = 0x4000_0000;
    unsafe {
        let base = NEXT;
        NEXT = NEXT.saturating_add(size);
        if NEXT > USER_TOP {
            return None;
        }
        Some(base)
    }
}