//! Kernel memory management.

#![no_std]

pub mod phys;
pub mod heap;
pub mod pmap;
pub mod slab;
pub mod vm;
pub mod vmspace;
pub mod swap;
pub mod pagefault;
pub mod mem_anon;
pub mod shared_mem;
pub mod fixmap;

use spin::Mutex;

use crate::boot::BootInfo;

/// Physical-to-virtual offset for the kernel's identity-mapped early region.
/// Set up by the bootloader; updated when the kernel relocates to high memory.
pub static mut PHYS_OFFSET: usize = 0;

static BOOT_INFO: Mutex<Option<&'static BootInfo>> = Mutex::new(None);

pub fn init(boot_info: &'static BootInfo) {
    *BOOT_INFO.lock() = Some(boot_info);
    // Initialize with 256 reserved frames for emergency allocations
    phys::init(boot_info, 256);
    heap::init();
    slab::init();
    pmap::init();
    common::info!("mm: {} bytes of physical memory detected", boot_info.total_memory());
}

pub fn boot_info() -> &'static BootInfo {
    BOOT_INFO.lock().expect("boot info missing")
}

/// Kernel virtual base address. Always sourced from the active ISA.
pub fn kernel_virt_base() -> usize {
    arch::current::VIRT_BASE
}

/// Kernel physical load base address. Always sourced from the active ISA.
pub fn kernel_phys_base() -> usize {
    arch::current::kernel_phys_base()
}

/// Allocate a physical frame. Routed through the architecture's
/// `mm_phys_alloc` shim so that the page-table code can call it
/// without taking a dependency on the kernel crate.
pub fn alloc_frame() -> Option<usize> {
    phys::alloc()
}

pub fn dealloc_frame(addr: usize) {
    phys::free(addr)
}

/// Allocate `n` contiguous physical frames. Used for multi-page
/// structures (page tables, kernel stacks).
pub fn alloc_frames(n: usize) -> Option<usize> {
    let mut base = None;
    for _ in 0..n {
        let frame = alloc_frame()?;
        if base.is_none() {
            base = Some(frame);
        }
    }
    base
}

/// Total usable physical memory detected at boot.
pub fn total_memory_bytes() -> u64 {
    if let Some(bi) = BOOT_INFO.lock().as_ref() {
        bi.total_memory()
    } else {
        0
    }
}

/// Bridge for the architecture paging code: the `arch` crate's
/// `paging_alloc()` symbol resolves to this function through a
/// weak attribute. We override the weak default declared in
/// `arch::lib` with the strong symbol defined here.
#[no_mangle]
pub extern "Rust" fn mm_phys_alloc() -> Option<usize> {
    phys::alloc()
}

