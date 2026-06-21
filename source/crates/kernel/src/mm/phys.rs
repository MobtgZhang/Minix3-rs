//! Physical memory frame allocator backed by a bitmap.
//!
//! This module provides:
//! - Bitmap-based physical frame allocation
//! - Reserved page pool for emergency allocations
//! - Memory statistics tracking

#![no_std]

use bitmap_allocator::BitAlloc;
use spin::Once;

use crate::boot::BootInfo;
use common::consts::PAGE_SIZE;

const FRAME_SIZE: usize = PAGE_SIZE;

/// Total number of frames supported by the allocator
const MAX_FRAMES: usize = 1024 * 1024; // 4 GiB worth of 4 KiB frames

static ALLOC: Once<spin::Mutex<bitmap_allocator::BitAlloc1M>> = Once::new();

/// Memory statistics
static mut MEM_STATS: MemStats = MemStats::new();

/// Reserved page pool for emergency allocations (like page faults)
static mut RESERVED_POOL: Option<ReservedPool> = None;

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
    let g = ALLOC.get()?.lock();
    let page = g.alloc()?;
    Some(page * FRAME_SIZE)
}

pub fn init(boot_info: &BootInfo, reserved_count: usize) {
    let mut alloc = bitmap_allocator::BitAlloc1M::default();
    let mut total = 0u64;
    let mut usable = 0u64;

    for entry in &boot_info.memory_map[..boot_info.memory_map_len] {
        let start = entry.phys_start;
        let count = entry.page_count;
        total += count;
        if matches!(entry.mem_type, 1 | 2 | 7 | 9) {
            // Treat the bottom 1 MiB and the kernel's own region as reserved.
            let end = start + count * (FRAME_SIZE as u64);
            if end <= (1u64 << 20) {
                continue;
            }
            let s = start.max(0x100000);
            if s >= end {
                continue;
            }
            let page_count = (end - s) / (FRAME_SIZE as u64);
            let first = (s / (FRAME_SIZE as u64)) as usize;
            let last = first + page_count as usize;
            for p in first..last {
                alloc.dealloc(p);
            }
            usable += page_count * (FRAME_SIZE as u64);
        }
    }

    // Count usable frames
    let usable_frames = alloc.count_ones() as usize;

    common::info!("phys: {} MiB usable, {} MiB total", usable >> 20, total >> 20);

    // Update statistics
    unsafe {
        MEM_STATS.total_frames = (total as usize / FRAME_SIZE).min(MAX_FRAMES);
        MEM_STATS.usable_frames = usable_frames;
        MEM_STATS.reserved_frames = reserved_count;
    }

    ALLOC.call_once(|| spin::Mutex::new(alloc));

    // Initialize reserved pool
    let pool = ReservedPool::new(reserved_count);
    pool.fill();
    unsafe {
        RESERVED_POOL = Some(pool);
    }

    common::info!("phys: reserved pool initialized with {} frames", reserved_count);
}

pub fn alloc() -> Option<usize> {
    let mut g = ALLOC.get().expect("phys not initialised").lock();
    let page = g.alloc()?;
    unsafe {
        MEM_STATS.used_frames += 1;
    }
    Some(page * FRAME_SIZE)
}

/// Allocate a frame from the reserved pool
/// This is used when normal allocation fails (e.g., during page fault handling)
pub fn alloc_from_reserved() -> Option<usize> {
    unsafe {
        if let Some(ref pool) = RESERVED_POOL {
            let frame = pool.allocate();
            if frame.is_some() {
                MEM_STATS.used_frames += 1;
            }
            return frame;
        }
    }
    None
}

/// Return a frame to the reserved pool
pub fn free_to_reserved(addr: usize) {
    unsafe {
        if let Some(ref pool) = RESERVED_POOL {
            pool.free(addr);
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
    unsafe { RESERVED_POOL.as_ref().map_or(0, |p| p.capacity()) }
}

/// Get the number of available reserved frames
pub fn reserved_available() -> usize {
    unsafe { RESERVED_POOL.as_ref().map_or(0, |p| p.available()) }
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
        reserved_total: unsafe { RESERVED_POOL.as_ref().map_or(0, |p| p.capacity()) },
        reserved_available: unsafe { RESERVED_POOL.as_ref().map_or(0, |p| p.available()) },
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
