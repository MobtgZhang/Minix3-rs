//! LoongArch64 paging.
//!
//! QEMU's `loongarch` virt board relies on two Direct Map Windows (DMW):
//!   DMW0: virtual 0x0 .. 0x8000_0000_0000_0000  maps physical 0x0 ..  (1:1)
//!   DMW1: virtual 0x8000_0000_0000_0000 ..       maps physical 0x0 ..  (1:1)
//! A physical address `P` is therefore reachable virtually as `P` (DMW0) or
//! as `P | 0x8000_0000_0000_0000` (DMW1). This module provides the pmap
//! helpers (`phys_to_virt`, `virt_to_phys`, `translate`) plus raw physical
//! memory access, mirroring the helpers of the other architectures.
//!
//! # Hardware assumptions (not verified on real silicon)
//!
//! * DMW0/DMW1 CSR addresses are assumed to be 0x18/0x19 and their enable
//!   bit is bit 63; the exact LoongArch DMW field encoding is
//!   architecture-documentation dependent, so `init()` programs conservative
//!   values and logs them.
//! * The kernel runs inside the DMW1 direct-mapped window.

use core::ptr;

use crate::current;

/// DMW CSR addresses (LoongArch64, assumed).
/// DMW register bit: enable the window.
const DMW_ENABLE: u64 = 1 << 63;
/// DMW register: segment size encoding for a 512 GiB window (assumed).
const DMW_SEGSIZE_512G: u64 = 0xF << 48;

/// DMW1 virtual base: physical memory direct-mapped here.
pub const DMW1_VBASE: usize = 0x8000_0000_0000_0000;
/// Size of each DMW window (512 GiB), assumed.
const DMW_WINDOW_SIZE: usize = 0x8000_0000_0000;

/// Build a DMW register value (field layout assumed per LoongArch spec).
fn dmw_value(vseg: u64, pseg: u64, enable: bool) -> u64 {
    DMW_ENABLE
        | DMW_SEGSIZE_512G
        | (vseg << 48)
        | (pseg << 32)
        | if enable { 1 } else { 0 }
}

/// Identity-map physical memory into the direct-map windows.
pub unsafe fn init() {
    // Program DMW0: virtual 0x0 == physical 0x0, all privilege levels.
    super::asm::write_dmw0(dmw_value(0x00, 0x00, true));
    // Program DMW1: virtual 0x8000_0000_0000_0000 == physical 0x0.
    super::asm::write_dmw1(dmw_value(0x80, 0x00, true));
    super::asm::flush_tlb();
    common::info!(
        "paging: loongarch64 DMW0=0x0 DMW1={:#x} (1:1 direct map, {} GiB window)",
        DMW1_VBASE,
        DMW_WINDOW_SIZE / 1024 / 1024 / 1024
    );
}

/// Page size in bytes.
pub fn page_size() -> usize {
    4096
}

/// Translate a physical address to its direct-map virtual address (DMW1).
pub fn phys_to_virt(p: usize) -> usize {
    p + DMW1_VBASE
}

/// Translate a direct-map virtual address back to its physical address.
pub fn virt_to_phys(v: usize) -> usize {
    v - DMW1_VBASE
}

/// Translate a virtual address lying in either direct-map window to its
/// physical address. Returns `None` outside both windows.
pub fn translate(v: usize) -> Option<usize> {
    if v >= DMW1_VBASE && v < DMW1_VBASE + DMW_WINDOW_SIZE {
        Some(v - DMW1_VBASE)
    } else if v < DMW_WINDOW_SIZE {
        Some(v)
    } else {
        None
    }
}

/// Read a 64-bit value from physical address `p` through the direct map.
pub unsafe fn read_phys64(p: usize) -> u64 {
    // Safety: `p` must be a valid, 8-byte-aligned physical address within
    // direct-mapped RAM.
    unsafe { ptr::read_volatile(phys_to_virt(p) as *const u64) }
}

/// Write a 64-bit value to physical address `p` through the direct map.
pub unsafe fn write_phys64(p: usize, val: u64) {
    // Safety: `p` must be a valid, 8-byte-aligned physical address within
    // direct-mapped RAM.
    unsafe { ptr::write_volatile(phys_to_virt(p) as *mut u64, val) }
}

/// "Walk" a virtual address: for a direct-mapped kernel this is just the
/// identity translation through the DMW windows.
pub fn walk(virt: usize) -> Option<usize> {
    translate(virt)
}

/// Allocate a physical page frame (delegates to the kernel allocator).
pub fn paging_alloc() -> Option<usize> {
    current::paging_alloc()
}
