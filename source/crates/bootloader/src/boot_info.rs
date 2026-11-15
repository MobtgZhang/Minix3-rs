//! BootInfo helpers for the bootloader.
//!
//! Walks the UEFI memory map and copies the entries into the static
//! `memory_map` array in the `BootInfo` struct.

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
    MemoryMapEntry {
        phys_start: d.phys_start,
        page_count: d.page_count,
        mem_type: d.ty.0,
        attribute: d.att.bits(),
    }
}
