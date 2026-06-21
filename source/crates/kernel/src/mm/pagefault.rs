//! Page fault handling for user processes.
//!
//! This module implements the core page fault handler that deals with:
//! - COW (Copy-on-Write) page handling
//! - Anonymous memory allocation (demand zero pages)
//! - File-backed memory loading
//! - Stack growth
//! - Heap expansion

#![no_std]

use crate::mm::pmap::{
    self, PteFlags, PAGE_SIZE, lookup_page, map_region, unmap_region,
    update_flags_region, flush_tlb,
};

/// Page fault error code (x86_64 format)
#[derive(Debug, Clone, Copy)]
pub struct PageFaultError {
    pub present: bool,    // 0: page not present, 1: protection violation
    pub write: bool,      // 0: read access, 1: write access
    pub user: bool,       // 0: kernel mode, 1: user mode
    pub reserved: bool,   // reserved bit violation
    pub instruction: bool, // 0: data access, 1: instruction fetch
}

impl PageFaultError {
    pub fn from_error_code(code: usize) -> Self {
        Self {
            present: (code & 0x1) != 0,
            write: (code & 0x2) != 0,
            user: (code & 0x4) != 0,
            reserved: (code & 0x8) != 0,
            instruction: (code & 0x10) != 0,
        }
    }
}

/// Page fault information
#[derive(Debug)]
pub struct PageFault {
    pub address: usize,
    pub error: PageFaultError,
}

impl PageFault {
    pub fn new(address: usize, error_code: usize) -> Self {
        Self {
            address,
            error: PageFaultError::from_error_code(error_code),
        }
    }

    /// Check if this is a write fault
    pub fn is_write(&self) -> bool {
        self.error.write
    }

    /// Check if this is a user fault
    pub fn is_user(&self) -> bool {
        self.error.user
    }

    /// Check if this is a present page (protection violation) vs non-present (demand load)
    pub fn is_protection(&self) -> bool {
        self.error.present
    }
}

/// Result of page fault handling
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFaultResult {
    Success,
    Handled,
    Failed,
    Retry,
}

/// Handle a page fault for a process
///
/// # Arguments
/// * `pt_root` - Physical address of the process's page table root
/// * `fault_addr` - The virtual address that caused the fault
/// * `error_code` - x86_64 page fault error code
///
/// # Returns
/// * `PageFaultResult::Success` - Fault was handled successfully
/// * `PageFaultResult::Failed` - Fault handling failed (e.g., OOM)
/// * `PageFaultResult::Retry` - Caller should retry the fault
pub fn handle_pagefault(pt_root: usize, fault_addr: usize, error_code: usize) -> PageFaultResult {
    let fault = PageFault::new(fault_addr, error_code);

    common::info!(
        "pagefault: addr={:#x} present={} write={} user={}",
        fault.address,
        fault.error.present,
        fault.error.write,
        fault.error.user
    );

    // Align fault address to page boundary
    let fault_page = fault_addr & !0xFFF;

    // Check if the address is in user space
    if !is_user_address(fault_page) {
        common::info!("pagefault: address {:#x} not in user space", fault_page);
        return PageFaultResult::Failed;
    }

    // Look up the current page table entry
    match lookup_page(pt_root, fault_page) {
        Some(result) => {
            // Page is present but protected (COW)
            if fault.error.present && !fault.error.write {
                // This is a COW page - handle copy-on-write
                return handle_cow_page(pt_root, fault_page, result.flags);
            }

            // Page is present but write access on non-writable page
            if fault.error.write && !result.flags.writable {
                // Could be COW that wasn't properly set up
                return handle_cow_page(pt_root, fault_page, result.flags);
            }

            common::info!("pagefault: unexpected present page at {:#x}", fault_page);
            PageFaultResult::Failed
        }
        None => {
            // Page is not present - needs to be allocated
            // For now, allocate a zero page
            handle_demand_zero(pt_root, fault_page, fault.error.user)
        }
    }
}

/// Check if an address is in user space
fn is_user_address(addr: usize) -> bool {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    return addr < 0x00007FFF_FFFF_F000 && addr >= 0x40000000;

    #[cfg(target_arch = "x86")]
    return addr < 0xBFFF_FFFF && addr >= 0x08000000;
}

/// Handle a Copy-on-Write page fault
fn handle_cow_page(pt_root: usize, vaddr: usize, _flags: PteFlags) -> PageFaultResult {
    common::info!("pagefault: handling COW for {:#x}", vaddr);

    // 1. Allocate a new physical page
    let new_frame = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => {
            // Try reserved pool
            if let Some(f) = crate::mm::phys::alloc_from_reserved() {
                f
            } else {
                common::info!("pagefault: out of memory for COW");
                return PageFaultResult::Failed;
            }
        }
    };

    // 2. Copy the old page content to the new frame
    // The old frame is still mapped (read-only)
    unsafe {
        core::ptr::copy_nonoverlapping(
            vaddr as *const u8,
            new_frame as *mut u8,
            PAGE_SIZE,
        );
    }

    // 3. Unmap the old page
    let _ = unmap_region(pt_root, vaddr, PAGE_SIZE);

    // 4. Map the new page with writable permissions
    let prot = PteFlags::new()
        .with_present()
        .with_writable()
        .with_user();

    if map_region(pt_root, vaddr, new_frame, PAGE_SIZE, prot).is_err() {
        // Failed to map, free the frame
        crate::mm::dealloc_frame(new_frame);
        return PageFaultResult::Failed;
    }

    // 5. Flush TLB for this address
    flush_tlb(vaddr);

    common::info!("pagefault: COW handled for {:#x} -> new frame {:#x}", vaddr, new_frame);
    PageFaultResult::Success
}

/// Handle demand-zero page allocation
fn handle_demand_zero(pt_root: usize, vaddr: usize, user_mode: bool) -> PageFaultResult {
    common::info!("pagefault: demand zero for {:#x}", vaddr);

    // 1. Allocate a new zero page
    let frame = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => {
            // Try reserved pool
            if let Some(f) = crate::mm::phys::alloc_from_reserved() {
                f
            } else {
                common::info!("pagefault: out of memory");
                return PageFaultResult::Failed;
            }
        }
    };

    // 2. Zero the page
    unsafe {
        core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
    }

    // 3. Map the page with appropriate permissions
    let mut prot = PteFlags::new().with_present();
    if user_mode {
        prot = prot.with_user();
    }
    // Default to writable for anonymous memory
    prot = prot.with_writable();

    if map_region(pt_root, vaddr, frame, PAGE_SIZE, prot).is_err() {
        crate::mm::dealloc_frame(frame);
        return PageFaultResult::Failed;
    }

    // 4. Flush TLB
    flush_tlb(vaddr);

    common::info!("pagefault: demand zero handled for {:#x}", vaddr);
    PageFaultResult::Success
}

/// Handle stack growth on page fault
pub fn handle_stack_growth(pt_root: usize, fault_addr: usize, error_code: usize) -> PageFaultResult {
    let fault = PageFault::new(fault_addr, error_code);

    // Get current stack base
    let stack_base = crate::mm::vmspace::VmSpace::get_stack_base();
    let stack_top = crate::mm::vmspace::VmSpace::get_stack_top();

    // Check if fault is in the guard page or stack area
    let fault_page = fault_addr & !0xFFF;

    // Allow growth if fault is within reasonable distance below stack top
    let guard_page_size = PAGE_SIZE * 4; // 4 guard pages
    let max_growth = 8 * 1024 * 1024; // 8 MB max stack

    if fault_page >= stack_base && fault_page <= stack_top && fault_page < stack_top - max_growth {
        // Allocate a new page for the stack
        let frame = match crate::mm::alloc_frame() {
            Some(f) => f,
            None => return PageFaultResult::Failed,
        };

        // Zero the page
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
        }

        // Map it
        let prot = PteFlags::new()
            .with_present()
            .with_writable()
            .with_user();

        if map_region(pt_root, fault_page, frame, PAGE_SIZE, prot).is_err() {
            crate::mm::dealloc_frame(frame);
            return PageFaultResult::Failed;
        }

        flush_tlb(fault_page);
        common::info!("pagefault: stack growth at {:#x}", fault_page);
        return PageFaultResult::Success;
    }

    PageFaultResult::Failed
}

/// Handle heap expansion on page fault
pub fn handle_heap_growth(pt_root: usize, fault_addr: usize, error_code: usize) -> PageFaultResult {
    let fault = PageFault::new(fault_addr, error_code);

    // For heap, we just allocate demand zero pages
    // The brk() system call handles updating the heap region metadata
    handle_demand_zero(pt_root, fault_addr & !0xFFF, fault.error.user)
}

/// Check if a fault should trigger stack growth
pub fn is_stack_fault(fault_addr: usize) -> bool {
    let stack_base = crate::mm::vmspace::VmSpace::get_stack_base();
    let stack_top = crate::mm::vmspace::VmSpace::get_stack_top();

    fault_addr >= stack_base && fault_addr <= stack_top
}

/// Check if a fault should trigger heap expansion
pub fn is_heap_fault(fault_addr: usize) -> bool {
    // This would need to be integrated with the process's brk value
    // For now, assume addresses in the heap region should trigger heap growth
    let user_base = crate::mm::vmspace::VmSpace::get_user_base();
    fault_addr >= user_base && fault_addr < crate::mm::vmspace::VmSpace::get_stack_base()
}
