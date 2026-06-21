//! VM Region management module.
//!
//! This module provides region-based memory management.

use common::Endpoint;

/// Maximum regions
pub const MAX_REGIONS: usize = 64;

/// AVL tree node for regions
#[derive(Debug, Clone, Copy)]
pub struct AvlNode {
    pub start: usize,
    pub end: usize,
    pub height: i32,
    pub left: Option<usize>,
    pub right: Option<usize>,
}

impl AvlNode {
    pub const fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            height: 1,
            left: None,
            right: None,
        }
    }
}

/// Memory type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemType {
    Anonymous,
    Shared,
    MappedFile,
}

/// Region structure
#[derive(Debug, Clone, Copy)]
pub struct VmRegion {
    pub start: usize,
    pub end: usize,
    pub mem_type: MemType,
    pub flags: u32,
    pub offset: u64,
    pub vnode: u32,
    pub ref_count: u32,
    pub cow: bool,
}

impl VmRegion {
    pub const fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            mem_type: MemType::Anonymous,
            flags: 0,
            offset: 0,
            vnode: 0,
            ref_count: 1,
            cow: false,
        }
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn contains(&self, addr: usize) -> bool {
        addr >= self.start && addr < self.end
    }

    pub fn overlaps(&self, start: usize, end: usize) -> bool {
        self.start < end && self.end > start
    }
}

/// Region table
pub static mut REGIONS: [Option<VmRegion>; MAX_REGIONS] = [None; MAX_REGIONS];
static mut AVL_ROOT: Option<usize> = None;

/// Find free region slot.
pub fn alloc_region() -> Option<usize> {
    unsafe {
        for (i, r) in REGIONS.iter_mut().enumerate() {
            if r.is_none() {
                return Some(i);
            }
        }
    }
    None
}

/// Free region slot.
pub fn free_region(idx: usize) {
    if idx < MAX_REGIONS {
        unsafe {
            REGIONS[idx] = None;
        }
    }
}

/// Get region by index.
pub fn get_region(idx: usize) -> Option<&'static VmRegion> {
    if idx < MAX_REGIONS {
        unsafe { REGIONS[idx].as_ref() }
    } else {
        None
    }
}

/// Get mutable region by index.
pub fn get_region_mut(idx: usize) -> Option<&'static mut VmRegion> {
    if idx < MAX_REGIONS {
        unsafe { REGIONS[idx].as_mut() }
    } else {
        None
    }
}

/// Find region containing address.
pub fn find_region_containing(addr: usize) -> Option<usize> {
    unsafe {
        for (i, r) in REGIONS.iter().enumerate() {
            if let Some(ref region) = r {
                if region.contains(addr) {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Find region at exact address.
pub fn find_region_at(addr: usize) -> Option<usize> {
    unsafe {
        for (i, r) in REGIONS.iter().enumerate() {
            if let Some(ref region) = r {
                if region.start == addr {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Count active regions.
pub fn count_regions() -> usize {
    unsafe {
        REGIONS.iter().filter(|r| r.is_some()).count()
    }
}

/// Clear all regions.
pub fn clear_all_regions() {
    unsafe {
        for r in REGIONS.iter_mut() {
            *r = None;
        }
        AVL_ROOT = None;
    }
}

/// Physical region for tracking physical memory blocks
#[derive(Debug, Clone, Copy)]
pub struct PhysRegion {
    pub base: usize,
    pub size: usize,
    pub ref_count: u32,
}

impl PhysRegion {
    pub const fn new(base: usize, size: usize) -> Self {
        Self {
            base,
            size,
            ref_count: 1,
        }
    }
}

/// Physical memory tracking
const MAX_PHYS_REGIONS: usize = 256;
static mut PHYS_REGIONS: [Option<PhysRegion>; MAX_PHYS_REGIONS] = [None; MAX_PHYS_REGIONS];

/// Allocate physical region.
pub fn alloc_phys_region(base: usize, size: usize) -> Option<usize> {
    unsafe {
        for (i, r) in PHYS_REGIONS.iter_mut().enumerate() {
            if r.is_none() {
                *r = Some(PhysRegion::new(base, size));
                return Some(i);
            }
        }
    }
    None
}

/// Get reference count.
pub fn get_phys_ref(idx: usize) -> Option<u32> {
    if idx < MAX_PHYS_REGIONS {
        unsafe { PHYS_REGIONS[idx].map(|r| r.ref_count) }
    } else {
        None
    }
}

/// Increment reference count.
pub fn inc_phys_ref(idx: usize) {
    if idx < MAX_PHYS_REGIONS {
        unsafe {
            if let Some(ref mut r) = PHYS_REGIONS[idx] {
                r.ref_count += 1;
            }
        }
    }
}

/// Decrement reference count.
pub fn dec_phys_ref(idx: usize) -> bool {
    if idx < MAX_PHYS_REGIONS {
        unsafe {
            if let Some(ref mut r) = PHYS_REGIONS[idx] {
                r.ref_count = r.ref_count.saturating_sub(1);
                return r.ref_count == 0;
            }
        }
    }
    false
}
