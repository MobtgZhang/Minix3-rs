//! Kernel heap allocator using a linked-list bump allocator.
//!
//! The backing storage is a 4 MiB static array (`HEAP_MEM`) in `.bss`. That
//! makes the heap's neighbours critical kernel statics (e.g. `pmap::
//! FRAME_REFS` sits immediately after it), so the `HeapBootstrap` wrapper
//! below enforces bounds on every allocation: a pointer outside
//! `HEAP_MEM` means the allocator's free-list metadata has been corrupted
//! (heap overrun or double free) and the block must not be handed out —
//! returning it would silently smash adjacent `.bss` data. Such requests
//! fail cleanly (OOM) and are reported.

use linked_list_allocator::LockedHeap;
use spin::Once;

const HEAP_SIZE: usize = 4 * 1024 * 1024; // 4 MiB kernel heap

static HEAP: Once<LockedHeap> = Once::new();

#[repr(align(16))]
struct HeapMem([u8; HEAP_SIZE]);

static mut HEAP_MEM: HeapMem = HeapMem([0; HEAP_SIZE]);

/// Inclusive start and exclusive end of the heap backing storage.
pub fn heap_bounds() -> (usize, usize) {
    let lo = unsafe { (&raw const HEAP_MEM.0).cast::<u8>() as usize };
    (lo, lo + HEAP_SIZE)
}

pub fn init() {
    let (lo, hi) = heap_bounds();
    HEAP.call_once(|| unsafe {
        let h = LockedHeap::empty();
        h.lock().init((&raw mut HEAP_MEM.0).cast::<u8>(), HEAP_SIZE);
        h
    });
    common::info!(
        "heap: {} KiB online at {:#x}..{:#x}",
        HEAP_SIZE / 1024,
        lo,
        hi
    );
}

#[global_allocator]
static ALLOCATOR: HeapBootstrap = HeapBootstrap;

/// The registered `GlobalAlloc`. It routes to the `LockedHeap` in `HEAP`
/// once `init()` has run; before that it fails cleanly instead of
/// operating on an uninitialized allocator. Both directions are bounds
/// checked: allocations outside `HEAP_MEM` are refused (they would
/// overwrite the .bss statics adjacent to the heap), and frees of
/// out-of-range pointers are ignored (they would graft phantom blocks
/// onto the free list and corrupt subsequent allocations).
struct HeapBootstrap;

unsafe impl core::alloc::GlobalAlloc for HeapBootstrap {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        if let Some(heap) = HEAP.get() {
            let p = unsafe { heap.alloc(layout) };
            if !p.is_null() {
                let (lo, hi) = heap_bounds();
                let start = p as usize;
                let end = start.checked_add(layout.size()).unwrap_or(hi);
                if start < lo || end > hi {
                    common::warn!(
                        "heap: OOB alloc ptr={:#x} size={} align={} — refusing (free-list corruption)",
                        start,
                        layout.size(),
                        layout.align()
                    );
                    return core::ptr::null_mut();
                }
            }
            p
        } else {
            core::ptr::null_mut()
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        if let Some(heap) = HEAP.get() {
            let (lo, hi) = heap_bounds();
            let start = ptr as usize;
            let end = start.checked_add(layout.size()).unwrap_or(hi + 1);
            if start < lo || end > hi {
                common::warn!(
                    "heap: OOB free ptr={:#x} size={} — ignoring",
                    start,
                    layout.size()
                );
                return;
            }
            unsafe { heap.dealloc(ptr, layout) }
        }
    }
}
