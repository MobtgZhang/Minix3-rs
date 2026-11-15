use common::boot_info::{allocatable_frames, BootInfo, MemoryMapEntry};

fn entry(start: u64, pages: u64, kind: u32) -> MemoryMapEntry {
    MemoryMapEntry {
        phys_start: start,
        page_count: pages,
        mem_type: kind,
        attribute: 0,
    }
}

#[test]
fn clips_memory_above_bitmap_capacity_and_below_low_memory() {
    assert_eq!(allocatable_frames(&entry(0, 1024, 7), 1024), 256..1024);
    assert_eq!(
        allocatable_frames(&entry(0xfffff000, 1024, 7), 1 << 20),
        0xfffff..0x100000
    );
    assert!(allocatable_frames(&entry(0x100000000, 512, 7), 1 << 20).is_empty());
}

#[test]
fn preserves_acpi_runtime_and_reserved_memory() {
    for kind in [0, 3, 4, 5, 6, 8, 9, 10, 11, 12] {
        assert!(allocatable_frames(&entry(0x100000, 1, kind), 1024).is_empty());
    }
    let mut runtime = entry(0x100000, 1, 7);
    runtime.attribute = 1 << 63;
    assert!(allocatable_frames(&runtime, 1024).is_empty());
}

#[test]
fn rejects_overflow_and_uses_only_whole_pages() {
    assert!(allocatable_frames(&entry(0x100000, u64::MAX, 7), 1024).is_empty());
    assert!(allocatable_frames(&entry(u64::MAX - 4095, 2, 7), 1024).is_empty());
    assert_eq!(allocatable_frames(&entry(0x100001, 2, 7), 1024), 257..258);
}

#[test]
fn malformed_map_length_cannot_panic_memory_total() {
    let mut boot = BootInfo::empty();
    boot.memory_map_len = usize::MAX;
    boot.memory_map[0] = entry(0x100000, 8, 7);
    assert_eq!(boot.total_memory(), 8 * 4096);
}
