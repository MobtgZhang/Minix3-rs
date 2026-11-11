//! Physical memory frame allocator backed by a bitmap.
//!
//! This module provides:
//! - Bitmap-based physical frame allocation
//! - Reserved page pool for emergency allocations
//! - Memory statistics tracking



use bitmap_allocator::BitAlloc;
use spin::Once;

use alloc::vec::Vec;
use crate::boot::BootInfo;
use common::consts::PAGE_SIZE;

const FRAME_SIZE: usize = PAGE_SIZE;

/// Total number of frames supported by the allocator
const MAX_FRAMES: usize = 1024 * 1024; // 4 GiB worth of 4 KiB frames

static ALLOC: Once<spin::Mutex<bitmap_allocator::BitAlloc1M>> = Once::new();

/// Memory statistics
static mut MEM_STATS: MemStats = MemStats::new();

/// Reserved page pool for emergency allocations (like page faults)
static RESERVED_POOL: spin::Once<ReservedPool> = spin::Once::new();

/// Memory statistics structure
#[derive(Debug, Default)]
struct MemStats {
    total_frames: usize,
    usable_frames: usize,
    reserved_frames: usize,
    used_frames: usize,
}

impl MemStats {
    const fn new() -> Self {
        Self {
            total_frames: 0,
            usable_frames: 0,
            reserved_frames: 0,
            used_frames: 0,
        }
    }
}

/// Reserved page pool for emergency allocations
/// Used when normal allocation fails (e.g., during page fault handling)
pub struct ReservedPool {
    pages: spin::Mutex<Vec<usize>>,
    capacity: usize,
}

impl ReservedPool {
    /// Create a new reserved pool with the given capacity
    pub fn new(capacity: usize) -> Self {
        Self {
            pages: spin::Mutex::new(Vec::with_capacity(capacity)),
            capacity,
        }
    }

    /// Pre-populate the pool with reserved frames
    pub fn fill(&self) {
        let mut pool = self.pages.lock();
        if pool.len() >= self.capacity {
            return;
        }
        for _ in 0..(self.capacity - pool.len()) {
            if let Some(frame) = alloc_frame_internal() {
                pool.push(frame);
            } else {
                break;
            }
        }
    }

    /// Allocate a frame from the reserved pool
    /// Returns None if pool is empty
    pub fn allocate(&self) -> Option<usize> {
        self.pages.lock().pop()
    }

    /// Return a frame to the reserved pool
    pub fn free(&self, frame: usize) {
        let mut pool = self.pages.lock();
        if pool.len() < self.capacity {
            pool.push(frame);
        }
    }

    /// Get the number of available frames in the pool
    pub fn available(&self) -> usize {
        self.pages.lock().len()
    }

    /// Get the total capacity of the pool
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Check if pool is empty
    pub fn is_empty(&self) -> bool {
        self.pages.lock().is_empty()
    }
}

/// Internal allocation without reserved pool fallback (used by reserved pool itself)
fn alloc_frame_internal() -> Option<usize> {
    let mut g = ALLOC.get()?.lock();
    let page = g.alloc()?;
    Some(page * FRAME_SIZE)
}

pub fn init(boot_info: &BootInfo, reserved_count: usize) {
    let mut alloc = bitmap_allocator::BitAlloc1M::default();
    let mut total_bytes = 0u64;
    let mut usable_bytes = 0u64;
    let mut usable_frames = 0usize;

    // Regions that must never be handed out to the kernel allocator:
    // the loaded kernel image, the bootloader scratch pool (kernel ELF +
    // initrd), the BootInfo page, and the graphical framebuffer.
    let fb_start = boot_info.fb.addr;
    let fb_end = fb_start + boot_info.fb.height as u64 * boot_info.fb.pitch as u64;
    let reserved: [(u64, u64); 5] = [
        (boot_info.kernel_load_start, boot_info.kernel_load_end),
        (boot_info.boot_pool_start, boot_info.boot_pool_end),
        (boot_info.bootinfo_start, boot_info.bootinfo_end),
        (boot_info.initrd_addr, boot_info.initrd_addr + boot_info.initrd_size),
        (fb_start, fb_end),
    ];

    let is_reserved = |addr: u64| -> bool {
        reserved.iter().any(|&(s, e)| s < e && addr >= s && addr < e)
    };

    for entry in &boot_info.memory_map[..boot_info.memory_map_len] {
        let start = entry.phys_start;
        let count = entry.page_count;
        let bytes = count * (FRAME_SIZE as u64);
        total_bytes += bytes;
        if matches!(entry.mem_type, 1 | 2 | 7 | 9) {
            let end = start + bytes;
            // Never expose the low 1 MiB (firmware/legacy) to the allocator.
            let s = start.max(1u64 << 20);
            if s >= end {
                continue;
            }
            let first = (s / (FRAME_SIZE as u64)) as usize;
            let last = first + ((end - s) / (FRAME_SIZE as u64)) as usize;
            for p in first..last {
                let addr = (p as u64) * (FRAME_SIZE as u64);
                if is_reserved(addr) {
                    continue;
                }
                alloc.dealloc(p);
                usable_frames += 1;
                usable_bytes += FRAME_SIZE as u64;
            }
        }
    }

    common::info!("phys: {} MiB usable, {} MiB total", usable_bytes >> 20, total_bytes >> 20);

    unsafe {
        MEM_STATS.total_frames = ((total_bytes / FRAME_SIZE as u64) as usize).min(MAX_FRAMES);
        MEM_STATS.usable_frames = usable_frames;
        MEM_STATS.reserved_frames = reserved_count;
    }

    ALLOC.call_once(|| spin::Mutex::new(alloc));

    let pool = ReservedPool::new(reserved_count);
    pool.fill();
    RESERVED_POOL.call_once(|| pool);

    common::info!("phys: reserved pool initialized with {} frames", reserved_count);
}

pub fn alloc() -> Option<usize> {
    // Graceful before init: the arch page-table code probes the handler
    // during `arch::init()`, which runs before `phys::init()`. Returning
    // None keeps that probe harmless (matching the old weak-default).
    let mut g = ALLOC.get()?.lock();
    let page = g.alloc()?;
    unsafe {
        MEM_STATS.used_frames += 1;
    }
    Some(page * FRAME_SIZE)
}

/// Allocate a frame from the reserved pool
/// This is used when normal allocation fails (e.g., during page fault handling)
pub fn alloc_from_reserved() -> Option<usize> {
    if let Some(pool) = RESERVED_POOL.get() {
        let frame = pool.allocate();
        if frame.is_some() {
            unsafe {
                MEM_STATS.used_frames += 1;
            }
        }
        return frame;
    }
    None
}

/// Return a frame to the reserved pool
pub fn free_to_reserved(addr: usize) {
    if let Some(pool) = RESERVED_POOL.get() {
        pool.free(addr);
        unsafe {
            MEM_STATS.used_frames = MEM_STATS.used_frames.saturating_sub(1);
        }
    }
}

pub fn free(addr: usize) {
    if addr == 0 {
        return;
    }
    let page = addr / FRAME_SIZE;
    if let Some(alloc) = ALLOC.get() {
        alloc.lock().dealloc(page);
        unsafe {
            MEM_STATS.used_frames = MEM_STATS.used_frames.saturating_sub(1);
        }
    }
}

/// Get the number of used (allocated) frames
pub fn used() -> usize {
    unsafe { MEM_STATS.used_frames }
}

/// Get the total number of usable frames
pub fn total() -> usize {
    unsafe { MEM_STATS.usable_frames }
}

/// Get the number of free (available) frames
pub fn free_count() -> usize {
    unsafe { MEM_STATS.usable_frames - MEM_STATS.used_frames }
}

/// Get the number of reserved frames
pub fn reserved_count() -> usize {
    RESERVED_POOL.get().map_or(0, |p| p.capacity())
}

/// Get the number of available reserved frames
pub fn reserved_available() -> usize {
    RESERVED_POOL.get().map_or(0, |p| p.available())
}

/// Get total memory in bytes
pub fn total_bytes() -> usize {
    unsafe { MEM_STATS.total_frames * FRAME_SIZE }
}

/// Get used memory in bytes
pub fn used_bytes() -> usize {
    unsafe { MEM_STATS.used_frames * FRAME_SIZE }
}

/// Get free memory in bytes
pub fn free_bytes() -> usize {
    unsafe { (MEM_STATS.usable_frames - MEM_STATS.used_frames) * FRAME_SIZE }
}

/// Memory statistics for debugging
pub fn stats() -> MemStatsSnapshot {
    MemStatsSnapshot {
        total_frames: unsafe { MEM_STATS.total_frames },
        usable_frames: unsafe { MEM_STATS.usable_frames },
        used_frames: unsafe { MEM_STATS.used_frames },
        free_frames: unsafe { MEM_STATS.usable_frames - MEM_STATS.used_frames },
        reserved_total: RESERVED_POOL.get().map_or(0, |p| p.capacity()),
        reserved_available: RESERVED_POOL.get().map_or(0, |p| p.available()),
        total_bytes: unsafe { MEM_STATS.total_frames * FRAME_SIZE },
        used_bytes: unsafe { MEM_STATS.used_frames * FRAME_SIZE },
        free_bytes: unsafe { (MEM_STATS.usable_frames - MEM_STATS.used_frames) * FRAME_SIZE },
    }
}

/// Snapshot of memory statistics
#[derive(Debug, Clone)]
pub struct MemStatsSnapshot {
    pub total_frames: usize,
    pub usable_frames: usize,
    pub used_frames: usize,
    pub free_frames: usize,
    pub reserved_total: usize,
    pub reserved_available: usize,
    pub total_bytes: usize,
    pub used_bytes: usize,
    pub free_bytes: usize,
}
