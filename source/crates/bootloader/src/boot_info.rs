//! BootInfo helpers for the bootloader.
//!
//! Walks the UEFI memory map and copies the entries into the static
//! `memory_map` array in the `BootInfo` struct.

use uefi::boot::MemoryAttribute;
use uefi::mem::memory_map::MemoryMap;

use common::boot_info::{BootInfo, MemoryMapEntry};

const MAX_ENTRIES: usize = 256;

pub fn fill_memory_map_from<M: MemoryMap>(bootinfo: &mut BootInfo, map: &M) {
    let mut n = 0usize;
    for desc in map.entries() {
        if n >= MAX_ENTRIES {
            break;
        }
        bootinfo.memory_map[n] = to_entry(desc);
        n += 1;
    }
    bootinfo.memory_map_len = n;
}

fn to_entry(d: &uefi::boot::MemoryDescriptor) -> MemoryMapEntry {
    let mut attribute = 0u64;
    if d.att.contains(MemoryAttribute::UNCACHEABLE) {
        attribute |= 1 << 0;
    }
    if d.att.contains(MemoryAttribute::WRITE_COMBINE) {
        attribute |= 1 << 1;
    }
    if d.att.contains(MemoryAttribute::WRITE_THROUGH) {
        attribute |= 1 << 2;
    }
    if d.att.contains(MemoryAttribute::WRITE_BACK) {
        attribute |= 1 << 3;
    }
    if d.att.contains(MemoryAttribute::UNCACHABLE_EXPORTED) {
        attribute |= 1 << 4;
    }
    if d.att.contains(MemoryAttribute::WRITE_PROTECT) {
        attribute |= 1 << 5;
    }
    if d.att.contains(MemoryAttribute::READ_PROTECT) {
        attribute |= 1 << 6;
    }
    if d.att.contains(MemoryAttribute::EXECUTE_PROTECT) {
        attribute |= 1 << 7;
    }
    attribute |= 1 << 63; // mark as runtime-relevant
    MemoryMapEntry {
        phys_start: d.phys_start,
        page_count: d.page_count,
        mem_type: d.ty.0,
        attribute,
    }
}

// Backwards-compatible trait.
pub trait BootInfoExt {
    fn fill_memory_map(&mut self, _any: &());
}

impl BootInfoExt for BootInfo {
    fn fill_memory_map(&mut self, _any: &()) {}
}
