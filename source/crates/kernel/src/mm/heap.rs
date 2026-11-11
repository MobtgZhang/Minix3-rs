//! Kernel heap allocator using a linked-list bump allocator.

use linked_list_allocator::LockedHeap;
use spin::Once;

const HEAP_SIZE: usize = 4 * 1024 * 1024; // 4 MiB kernel heap

static HEAP: Once<LockedHeap> = Once::new();

#[repr(align(16))]
struct HeapMem([u8; HEAP_SIZE]);

static mut HEAP_MEM: HeapMem = HeapMem([0; HEAP_SIZE]);

pub fn init() {
    HEAP.call_once(|| unsafe {
        let h = LockedHeap::empty();
        h.lock().init((&raw mut HEAP_MEM.0).cast::<u8>(), HEAP_SIZE);
        h
    });
    common::info!("heap: {} KiB online", HEAP_SIZE / 1024);
}

#[global_allocator]
static ALLOCATOR: HeapBootstrap = HeapBootstrap;

/// The registered `GlobalAlloc`. It routes to the `LockedHeap` in
/// `HEAP` once `init()` has run; before that it fails cleanly instead
/// of operating on an uninitialized allocator.
struct HeapBootstrap;

unsafe impl core::alloc::GlobalAlloc for HeapBootstrap {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        if let Some(heap) = HEAP.get() {
            unsafe { heap.alloc(layout) }
        } else {
            core::ptr::null_mut()
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        if let Some(heap) = HEAP.get() {
            unsafe { heap.dealloc(ptr, layout) }
        }
    }
}
