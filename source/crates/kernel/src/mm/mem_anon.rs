//! Anonymous memory management.
//!
//! This module implements anonymous memory handling, including:
//! - Zero-page optimization
//! - COW (Copy-on-Write) page handling for fork
//! - Anonymous page allocation on demand
//! - madvise support (MADV_DONTNEED, MADV_WILLNEED, etc.)



use crate::mm::pmap::{
    PteFlags, PAGE_SIZE, lookup_page, map_region, unmap_region,
    update_flags_region, flush_tlb,
};

/// Anonymous memory statistics
#[derive(Debug, Default, Clone, Copy)]
pub struct AnonStats {
    pub pages_allocated: usize,
    pub pages_cow: usize,
    pub pages_copied: usize,
    pub pages_freed: usize,
    pub zero_pages: usize,
}

/// Global anonymous memory statistics
static ANON_STATS: spin::Mutex<AnonStats> = spin::Mutex::new(AnonStats {
    pages_allocated: 0,
    pages_cow: 0,
    pages_copied: 0,
    pages_freed: 0,
    zero_pages: 0,
});

/// Zero page physical address (for copy-on-write zero optimization)
static ZERO_PAGE_FRAME: spin::Once<usize> = spin::Once::new();

/// Madvise advice values
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MadviseAdvice {
    Normal,       // MADV_NORMAL
    Random,       // MADV_RANDOM
    Sequential,   // MADV_SEQUENTIAL
    WillNeed,     // MADV_WILLNEED
    DontNeed,     // MADV_DONTNEED
    Remove,       // MADV_REMOVE
    DontFork,     // MADV_DONTFORK
    DoFork,       // MADV_DOFORK
    Mergeable,    // MADV_MERGEABLE
    Unmergeable,  // MADV_UNMERGEABLE
    HugeTable,    // MADV_HUGETLB
    NoHugeTable,  // MADV_NOHUGETLB
    DonTDump,     // MADV_DONTDUMP
    DoDump,       // MADV_DODUMP
}

impl MadviseAdvice {
    pub fn from_raw(value: i32) -> Self {
        match value {
            0 => MadviseAdvice::Normal,
            1 => MadviseAdvice::Random,
            2 => MadviseAdvice::Sequential,
            3 => MadviseAdvice::WillNeed,
            4 => MadviseAdvice::DontNeed,
            5 => MadviseAdvice::Remove,
            6 => MadviseAdvice::DontFork,
            7 => MadviseAdvice::DoFork,
            8 => MadviseAdvice::Mergeable,
            9 => MadviseAdvice::Unmergeable,
            10 => MadviseAdvice::HugeTable,
            11 => MadviseAdvice::NoHugeTable,
            12 => MadviseAdvice::DonTDump,
            13 => MadviseAdvice::DoDump,
            _ => MadviseAdvice::Normal,
        }
    }
}

/// Initialize anonymous memory subsystem
pub fn init() {
    // Allocate zero page frame
    if let Some(frame) = crate::mm::alloc_frame() {
        // Zero the page
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
        }
        ZERO_PAGE_FRAME.call_once(|| frame);
        common::info!("anon: initialized zero page at {:#x}", frame);
    }
    common::info!("anon: anonymous memory subsystem initialized");
}

/// Allocate an anonymous page for a virtual address
/// This is called on page fault for anonymous memory regions
pub fn alloc_anon_page(pt_root: usize, vaddr: usize, writable: bool) -> Result<usize, ()> {
    // Allocate a physical frame
    let frame = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => {
            // Try reserved pool
            if let Some(f) = crate::mm::phys::alloc_from_reserved() {
                f
            } else {
                common::info!("anon: out of memory");
                return Err(());
            }
        }
    };

    // Zero the page
    unsafe {
        core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
    }

    // Build protection flags
    let mut flags = PteFlags::new().with_present().with_user();
    if writable {
        flags = flags.with_writable();
    }

    // Map the page
    if map_region(pt_root, vaddr, frame, PAGE_SIZE, flags).is_err() {
        crate::mm::dealloc_frame(frame);
        return Err(());
    }

    // Update statistics
    {
        let mut stats = ANON_STATS.lock();
        stats.pages_allocated += 1;
    }

    flush_tlb(vaddr);
    Ok(frame)
}

/// Allocate a COW (Copy-on-Write) anonymous page
/// Used during fork to share pages between parent and child
pub fn alloc_cow_page(pt_root: usize, vaddr: usize) -> Result<(), ()> {
    // Allocate a physical frame
    let frame = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => {
            if let Some(f) = crate::mm::phys::alloc_from_reserved() {
                f
            } else {
                return Err(());
            }
        }
    };

    // Copy the content from the original page (which should be mapped)
    unsafe {
        core::ptr::copy_nonoverlapping(
            vaddr as *const u8,
            frame as *mut u8,
            PAGE_SIZE,
        );
    }

    // Map as COW (read-only, user-accessible)
    let flags = PteFlags::new()
        .with_present()
        .with_user();

    if map_region(pt_root, vaddr, frame, PAGE_SIZE, flags).is_err() {
        crate::mm::dealloc_frame(frame);
        return Err(());
    }

    // Update statistics
    {
        let mut stats = ANON_STATS.lock();
        stats.pages_cow += 1;
    }

    flush_tlb(vaddr);
    Ok(())
}

/// Handle COW page fault - copy page on write
pub fn handle_cow_pagefault(pt_root: usize, vaddr: usize) -> Result<(), ()> {
    // Look up the current page
    let result = match lookup_page(pt_root, vaddr) {
        Some(r) => r,
        None => return Err(()),
    };

    // Check if this is actually a COW page (present but read-only)
    if result.flags.is_writable() || !result.flags.is_present() {
        common::info!("anon: not a COW page at {:#x}", vaddr);
        return Err(());
    }

    common::info!("anon: handling COW fault at {:#x}, frame {:#x}", vaddr, result.frame);

    // Allocate a new page
    let new_frame = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => {
            if let Some(f) = crate::mm::phys::alloc_from_reserved() {
                f
            } else {
                return Err(());
            }
        }
    };

    // Copy content from old page to new page
    unsafe {
        core::ptr::copy_nonoverlapping(
            vaddr as *const u8,
            new_frame as *mut u8,
            PAGE_SIZE,
        );
    }

    // Unmap the old page
    let _ = unmap_region(pt_root, vaddr, PAGE_SIZE);

    // Map new page as writable
    let flags = PteFlags::new()
        .with_present()
        .with_writable()
        .with_user();

    if map_region(pt_root, vaddr, new_frame, PAGE_SIZE, flags).is_err() {
        crate::mm::dealloc_frame(new_frame);
        return Err(());
    }

    // Update statistics
    {
        let mut stats = ANON_STATS.lock();
        stats.pages_copied += 1;
    }

    flush_tlb(vaddr);
    common::info!("anon: COW fault handled, {:#x} -> {:#x}", vaddr, new_frame);
    Ok(())
}

/// Set up COW mapping for a page (mark as read-only, share frame)
pub fn setup_cow_mapping(pt_root: usize, vaddr: usize) -> Result<(), ()> {
    // Look up the current page
    let result = match lookup_page(pt_root, vaddr) {
        Some(r) => r,
        None => return Err(()),
    };

    if !result.flags.is_present() {
        return Err(());
    }

    // Make the page read-only
    let new_flags = PteFlags::new()
        .with_present()
        .with_user();

    if update_flags_region(pt_root, vaddr, PAGE_SIZE, new_flags).is_err() {
        return Err(());
    }

    // Update statistics
    {
        let mut stats = ANON_STATS.lock();
        stats.pages_cow += 1;
    }

    flush_tlb(vaddr);
    Ok(())
}

/// Free an anonymous page
pub fn free_anon_page(pt_root: usize, vaddr: usize) -> Result<(), ()> {
    // Look up the page
    let result = match lookup_page(pt_root, vaddr) {
        Some(r) => r,
        None => return Ok(()), // Page not present, nothing to do
    };

    // Unmap the page
    let _ = unmap_region(pt_root, vaddr, PAGE_SIZE);

    // Free the frame
    crate::mm::dealloc_frame(result.frame);

    // Update statistics
    {
        let mut stats = ANON_STATS.lock();
        stats.pages_freed += 1;
    }

    flush_tlb(vaddr);
    Ok(())
}

/// Check if a page is a zero page (all zeros)
pub fn is_zero_page(frame: usize) -> bool {
    let ptr = frame as *const u64;
    let count = PAGE_SIZE / 8;

    for _i in 0..count {
        unsafe {
            if ptr.read_volatile() != 0 {
                return false;
            }
        }
    }
    true
}

/// Get the global zero page frame
pub fn get_zero_page() -> Option<usize> {
    ZERO_PAGE_FRAME.get().cloned()
}

/// Set up a page as a copy-on-write reference to zero page
pub fn setup_zero_page_cow(pt_root: usize, vaddr: usize) -> Result<(), ()> {
    let zero_frame = match get_zero_page() {
        Some(f) => f,
        None => {
            // Fall back to allocating a zero page
            let frame = match crate::mm::alloc_frame() {
                Some(f) => f,
                None => return Err(()),
            };
            unsafe {
                core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
            }
            ZERO_PAGE_FRAME.call_once(|| frame);
            frame
        }
    };

    // Map as COW (read-only)
    let flags = PteFlags::new()
        .with_present()
        .with_user();

    if map_region(pt_root, vaddr, zero_frame, PAGE_SIZE, flags).is_err() {
        return Err(());
    }

    {
        let mut stats = ANON_STATS.lock();
        stats.zero_pages += 1;
    }

    flush_tlb(vaddr);
    Ok(())
}

/// Handle madvise system call
pub fn madvise(vaddr: usize, length: usize, advice: MadviseAdvice) -> Result<(), i32> {
    let page_count = (length + PAGE_SIZE - 1) / PAGE_SIZE;

    match advice {
        MadviseAdvice::DontNeed => {
            // Discard pages in the range
            for i in 0..page_count {
                let page_addr = vaddr + i * PAGE_SIZE;
                let _ = free_anon_page(0, page_addr); // Would need PT root
            }
            common::info!("anon: madvise DONTNEED for {:#x}+{} pages", vaddr, page_count);
        }
        MadviseAdvice::WillNeed => {
            // Prefault pages into memory
            common::info!("anon: madvise WILLNEED for {:#x}+{} pages", vaddr, page_count);
            // In a full implementation, this would prefault pages
        }
        MadviseAdvice::Normal | MadviseAdvice::Sequential | MadviseAdvice::Random => {
            // No special handling needed
        }
        _ => {
            // Other advice values not implemented
        }
    }

    Ok(())
}

/// Get anonymous memory statistics
pub fn get_stats() -> AnonStats {
    ANON_STATS.lock().clone()
}

/// Dump anonymous memory statistics
pub fn dump_stats() {
    let stats = get_stats();
    common::info!(
        "anon stats: allocated={} COW={} copied={} freed={} zero_pages={}",
        stats.pages_allocated,
        stats.pages_cow,
        stats.pages_copied,
        stats.pages_freed,
        stats.zero_pages
    );
}
