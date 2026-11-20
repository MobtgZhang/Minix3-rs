//! Shared coreutils helpers.

#![no_std]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicUsize, Ordering};

use common::{Endpoint, RawMessage};
use libsys::ipc as sysipc;

#[cfg(test)]
mod gzip;

pub const VFS: Endpoint = Endpoint::new(0x14);
pub const TTY: Endpoint = Endpoint::new(0x32);

// A very small bump allocator so `alloc` (Vec/String/format!) works in
// freestanding userland binaries. Memory is never freed; that is fine for
// short-lived utilities.
const HEAP_SIZE: usize = 128 * 1024;
static mut HEAP: [u8; HEAP_SIZE] = [0; HEAP_SIZE];
static HEAP_PTR: AtomicUsize = AtomicUsize::new(0);

pub struct BumpAllocator;

unsafe impl GlobalAlloc for BumpAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = layout.size();
        let align = layout.align();
        let mut ptr = HEAP_PTR.load(Ordering::Relaxed);
        ptr = (ptr.wrapping_add(align.wrapping_sub(1))) & !(align - 1);
        let end = ptr.wrapping_add(size);
        if end > HEAP_SIZE {
            return core::ptr::null_mut();
        }
        HEAP_PTR.store(end, Ordering::Relaxed);
        // `addr_of_mut!` avoids creating a mutable reference to the static
        // (which would be UB-prone); the subsequent `.add()` stays inside an
        // explicit unsafe block as required by `unsafe_op_in_unsafe_fn`.
        let base = core::ptr::addr_of_mut!(HEAP) as *mut u8;
        unsafe { base.add(ptr) }
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
}

#[cfg(target_os = "none")]
#[global_allocator]
static ALLOC: BumpAllocator = BumpAllocator;

pub fn write_str(s: &str) {
    for b in s.bytes() {
        write_byte(b);
    }
}

pub fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = sysipc::sendrec(TTY, &mut m);
}

pub fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

pub fn print(s: &str) {
    write_str(s);
}
