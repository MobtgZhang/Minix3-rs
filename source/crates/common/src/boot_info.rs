//! Boot information passed from the UEFI bootloader to the kernel.
//!
//! This structure is shared between the bootloader (which writes it)
//! and the kernel (which reads it). Defining it in `common` avoids
//! the need for the bootloader to depend on the kernel crate, and
//! the kernel to depend on the bootloader.

/// One entry from the UEFI memory map.
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct MemoryMapEntry {
    /// Physical start address.
    pub phys_start: u64,
    /// Number of bytes (page-aligned).
    pub page_count: u64,
    /// Memory type (matches UEFI spec values).
    pub mem_type: u32,
    /// Attribute bits (UC/WC/WT/WB/...).
    pub attribute: u64,
}

/// Framebuffer description.
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct FramebufferInfo {
    pub addr: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u8,
}

/// Boot information shared between the bootloader and the kernel.
///
/// The bootloader stores this at a well-known physical address (or
/// in a pre-allocated area), and the kernel's `_start` entry receives
/// a reference to it. Fields are read-only after boot.
#[repr(C)]
pub struct BootInfo {
    /// Magic value to identify the structure.
    pub magic: u32,
    /// Kernel version (bumped when layout changes).
    pub version: u32,
    /// Virtual address of the kernel entry point.
    pub kernel_entry: u64,
    /// First byte past the loaded kernel image.
    pub kernel_load_end: u64,
    /// First byte of the loaded kernel image (physically reserved, executable).
    pub kernel_load_start: u64,
    /// Pointer to the start of the initrd (cpio archive) if any.
    pub initrd_addr: u64,
    /// Size of the initrd in bytes.
    pub initrd_size: u64,
    /// Number of valid entries in `memory_map`.
    pub memory_map_len: usize,
    /// Static memory map copied from UEFI.
    pub memory_map: [MemoryMapEntry; 256],
    /// Framebuffer description (if any).
    pub fb: FramebufferInfo,
    /// ACPI RSDP physical address.
    pub rsdp_addr: u64,
    /// Kernel command line as a UTF-8 string in low memory.
    pub cmdline_addr: u64,
    /// Reserved area the kernel may use for its own allocations.
    pub kernel_free_start: u64,
    pub kernel_free_end: u64,
    /// Bootloader scratch pool holding the kernel ELF and initrd.
    pub boot_pool_start: u64,
    pub boot_pool_end: u64,
    /// BootInfo structure allocation (must not be reused by the kernel allocator).
    pub bootinfo_start: u64,
    pub bootinfo_end: u64,
}

impl BootInfo {
    pub const MAGIC: u32 = 0x4D4B4E42; // "MKNB"
    pub const VERSION: u32 = 1;

    pub const fn empty() -> Self {
        Self {
            magic: Self::MAGIC,
            version: Self::VERSION,
            kernel_entry: 0,
            kernel_load_end: 0,
            kernel_load_start: 0,
            initrd_addr: 0,
            initrd_size: 0,
            memory_map_len: 0,
            memory_map: [MemoryMapEntry {
                phys_start: 0,
                page_count: 0,
                mem_type: 0,
                attribute: 0,
            }; 256],
            fb: FramebufferInfo {
                addr: 0,
                width: 0,
                height: 0,
                pitch: 0,
                bpp: 0,
            },
            rsdp_addr: 0,
            cmdline_addr: 0,
            kernel_free_start: 0,
            kernel_free_end: 0,
            boot_pool_start: 0,
            boot_pool_end: 0,
            bootinfo_start: 0,
            bootinfo_end: 0,
        }
    }

    /// Total usable memory in bytes.
    pub fn total_memory(&self) -> u64 {
        let mut total = 0u64;
        for entry in &self.memory_map[..self.memory_map_len.min(self.memory_map.len())] {
            if is_usable(entry.mem_type) {
                total = total.saturating_add(entry.page_count.saturating_mul(PAGE_SIZE as u64));
            }
        }
        total
    }
}

const PAGE_SIZE: usize = 4096;

fn is_usable(mem_type: u32) -> bool {
    matches!(mem_type, 1 | 2 | 7)
}

/// Frame indices available after firmware handoff, clipped to allocator capacity.
/// ACPI reclaim/NVS and runtime memory stay reserved until their owners release
/// them. Only whole pages are returned, even for malformed unaligned entries.
pub fn allocatable_frames(entry: &MemoryMapEntry, max_frames: usize) -> core::ops::Range<usize> {
    const PAGE: u64 = PAGE_SIZE as u64;
    if !is_usable(entry.mem_type) || entry.attribute & (1u64 << 63) != 0 {
        return 0..0;
    }
    let Some(bytes) = entry.page_count.checked_mul(PAGE) else {
        return 0..0;
    };
    let Some(end) = entry.phys_start.checked_add(bytes) else {
        return 0..0;
    };
    let first = entry
        .phys_start
        .max(1 << 20)
        .div_ceil(PAGE)
        .min(max_frames as u64) as usize;
    let last = (end / PAGE).min(max_frames as u64) as usize;
    first..last.max(first)
}
