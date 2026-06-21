//! x86_64 Paging.
//!
//! This module just defines the architecture's `PagingHandler`
//! implementation and provides a `try_new` wrapper around the
//! `page_table_multiarch` crate's `X64PageTable`. The kernel's
//! virtual-memory subsystem takes over from here.

use page_table_multiarch::x86_64::X64PageTable;
use page_table_multiarch::{PagingHandler, PageSize};
use memory_addr::{PhysAddr, VirtAddr};

use crate::current;

struct Handler;

impl PagingHandler for Handler {
    fn alloc_frame() -> Option<PhysAddr> {
        current::paging_alloc().map(PhysAddr::from)
    }

    fn alloc_frames(_num: usize, _align: usize) -> Option<PhysAddr> { None }

    fn dealloc_frame(_paddr: PhysAddr) {}

    fn dealloc_frames(_paddr: PhysAddr, _num: usize) {}

    fn phys_to_virt(paddr: PhysAddr) -> VirtAddr {
        VirtAddr::from(current::phys_to_virt(paddr.as_usize()))
    }
}

pub unsafe fn init() -> Result<(), ()> {
    let _pt = X64PageTable::<Handler>::try_new();
    common::info!("paging: x86_64 page table online");
    Ok(())
}

pub fn page_size() -> PageSize { PageSize::Size4K }
