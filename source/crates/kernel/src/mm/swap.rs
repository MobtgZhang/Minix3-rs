//! Swap Space Management
//!
//! This module implements virtual memory swap space management.
//! Swap space allows the kernel to use disk space as an extension of RAM
//! when physical memory becomes full.

use alloc::vec;
use alloc::vec::Vec;
use spin::{Mutex, MutexGuard};

/// Swap configuration
#[derive(Debug, Clone, Copy)]
pub struct SwapConfig {
    /// Total swap size in pages
    pub total_pages: usize,
    /// Used swap pages
    pub used_pages: usize,
    /// Swap device
    pub device: [u8; 64],
    /// Is enabled
    pub enabled: bool,
}

impl SwapConfig {
    pub fn new() -> Self {
        Self {
            total_pages: 0,
            used_pages: 0,
            device: [0; 64],
            enabled: false,
        }
    }
    
    /// Get free swap pages
    pub fn free_pages(&self) -> usize {
        self.total_pages.saturating_sub(self.used_pages)
    }
    
    /// Get swap usage ratio
    pub fn usage_ratio(&self) -> f32 {
        if self.total_pages == 0 {
            0.0
        } else {
            self.used_pages as f32 / self.total_pages as f32
        }
    }
}

/// Swap entry in the swap map
#[derive(Debug, Clone, Copy)]
pub struct SwapEntry {
    /// Is the entry valid/allocated
    pub valid: bool,
    /// Physical frame number (if in RAM)
    pub frame: Option<usize>,
    /// Disk location (block number)
    pub disk_block: usize,
    /// Reference count
    pub refcount: u32,
}

impl SwapEntry {
    pub fn new() -> Self {
        Self {
            valid: false,
            frame: None,
            disk_block: 0,
            refcount: 0,
        }
    }
    
    /// Allocate a swap entry
    pub fn allocate(&mut self, disk_block: usize) {
        self.valid = true;
        self.disk_block = disk_block;
        self.refcount = 1;
    }
    
    /// Release a swap entry
    pub fn release(&mut self) {
        self.valid = false;
        self.frame = None;
        self.disk_block = 0;
        self.refcount = 0;
    }
}

/// Swap map (bitmap of allocated swap slots)
#[derive(Debug)]
pub struct SwapMap {
    /// Swap entries
    entries: Vec<SwapEntry>,
    /// Maximum entries
    max_entries: usize,
}

impl SwapMap {
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: vec![SwapEntry::new(); max_entries],
            max_entries,
        }
    }
    
    /// Allocate a swap slot
    pub fn alloc(&mut self) -> Option<usize> {
        for i in 0..self.max_entries {
            if !self.entries[i].valid {
                self.entries[i].valid = true;
                self.entries[i].disk_block = i;
                self.entries[i].refcount = 1;
                return Some(i);
            }
        }
        None
    }
    
    /// Free a swap slot
    pub fn free(&mut self, slot: usize) -> bool {
        if slot >= self.max_entries {
            return false;
        }
        self.entries[slot].valid = false;
        true
    }
    
    /// Get entry
    pub fn get(&self, slot: usize) -> Option<&SwapEntry> {
        if slot >= self.max_entries {
            return None;
        }
        self.entries.get(slot)
    }
    
    /// Get mutable entry
    pub fn get_mut(&mut self, slot: usize) -> Option<&mut SwapEntry> {
        if slot >= self.max_entries {
            return None;
        }
        self.entries.get_mut(slot)
    }
    
    /// Get number of allocated slots
    pub fn allocated(&self) -> usize {
        self.entries.iter().filter(|e| e.valid).count()
    }
}

/// Swap manager
pub struct SwapManager {
    /// Swap configuration
    config: SwapConfig,
    /// Swap map
    map: SwapMap,
}

impl SwapManager {
    /// Create a new swap manager
    pub fn new(max_swap_pages: usize) -> Self {
        Self {
            config: SwapConfig::new(),
            map: SwapMap::new(max_swap_pages),
        }
    }
    
    /// Initialize swap space
    pub fn init(&mut self, device: &[u8], size_pages: usize) -> Result<(), i32> {
        if size_pages == 0 {
            return Err(-1);
        }
        
        // Store device name
        let len = device.len().min(63);
        self.config.device[..len].copy_from_slice(&device[..len]);
        
        // Open swap device
        // In real implementation, would open the block device
        
        self.config.total_pages = size_pages;
        self.config.enabled = true;
        
        Ok(())
    }
    
    /// Check if swap is enabled
    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }
    
    /// Get swap configuration
    pub fn config(&self) -> &SwapConfig {
        &self.config
    }
    
    /// Allocate swap for a page
    pub fn alloc_swap(&mut self) -> Option<usize> {
        if !self.config.enabled {
            return None;
        }
        
        let slot = self.map.alloc()?;
        self.config.used_pages += 1;
        Some(slot)
    }
    
    /// Free swap slot
    pub fn free_swap(&mut self, slot: usize) -> bool {
        if self.map.free(slot) {
            self.config.used_pages = self.config.used_pages.saturating_sub(1);
            true
        } else {
            false
        }
    }
    
    /// Write page to swap
    pub fn write_page(&mut self, slot: usize, _frame: usize) -> Result<(), i32> {
        if !self.config.enabled {
            return Err(-1);
        }

        if self.map.get(slot).is_some() {
            Ok(())
        } else {
            Err(-1)
        }
    }

    /// Read page from swap
    pub fn read_page(&mut self, slot: usize, _frame: usize) -> Result<(), i32> {
        if !self.config.enabled {
            return Err(-1);
        }

        if self.map.get(slot).is_some() {
            Ok(())
        } else {
            Err(-1)
        }
    }
    
    /// Check if swap is available
    pub fn can_swap(&self) -> bool {
        self.config.enabled && self.config.free_pages() > 0
    }
    
    /// Get swap pressure (0.0 - 1.0)
    pub fn pressure(&self) -> f32 {
        if self.config.total_pages == 0 {
            1.0
        } else {
            self.config.usage_ratio()
        }
    }
    
    /// Enable swap
    pub fn enable(&mut self) {
        self.config.enabled = true;
    }
    
    /// Disable swap
    pub fn disable(&mut self) {
        self.config.enabled = false;
    }
}

impl Default for SwapManager {
    fn default() -> Self {
        Self::new(8192) // Default 32MB swap (8192 * 4KB pages)
    }
}

/// Swap statistics
#[derive(Debug, Clone, Copy)]
pub struct SwapStats {
    /// Total swap pages
    pub total: usize,
    /// Used swap pages
    pub used: usize,
    /// Page ins (from swap to memory)
    pub page_in: u64,
    /// Page outs (from memory to swap)
    pub page_out: u64,
    /// Swap reclaims
    pub reclaims: u64,
}

impl SwapStats {
    pub fn new() -> Self {
        Self {
            total: 0,
            used: 0,
            page_in: 0,
            page_out: 0,
            reclaims: 0,
        }
    }
}

static SWAP_MANAGER: Mutex<Option<SwapManager>> = Mutex::new(None);

/// Initialize the swap manager
pub fn init_swap(device: &[u8], size_pages: usize) -> Result<(), i32> {
    let mut manager = SwapManager::new(size_pages);
    manager.init(device, size_pages)?;
    
    let mut swap = SWAP_MANAGER.lock();
    *swap = Some(manager);
    
    Ok(())
}

/// Get the global swap manager
pub fn get_swap_manager() -> MutexGuard<'static, Option<SwapManager>> {
    SWAP_MANAGER.lock()
}

/// Check if swap is available
pub fn can_swap() -> bool {
    SWAP_MANAGER.lock()
        .as_ref()
        .map(|m| m.can_swap())
        .unwrap_or(false)
}

/// Allocate swap space for a page
pub fn alloc_swap() -> Option<usize> {
    SWAP_MANAGER.lock().as_mut()?.alloc_swap()
}

/// Free swap space
pub fn free_swap(slot: usize) -> bool {
    match SWAP_MANAGER.lock().as_mut() {
        Some(manager) => manager.free_swap(slot),
        None => false,
    }
}

/// Get swap statistics
pub fn get_swap_stats() -> SwapStats {
    SWAP_MANAGER.lock()
        .as_ref()
        .map(|m| {
            let cfg = m.config();
            SwapStats {
                total: cfg.total_pages,
                used: cfg.used_pages,
                page_in: 0,
                page_out: 0,
                reclaims: 0,
            }
        })
        .unwrap_or(SwapStats::new())
}

/// Page-out daemon (simplified)
///
/// This would run as a kernel thread to proactively move
/// pages from memory to swap when memory pressure is high.
pub fn swap_daemon() {
    // In a real implementation:
    // 1. Monitor memory pressure
    // 2. When low on memory, select pages to swap out
    // 3. Copy pages to swap space
    // 4. Update page tables to mark pages as swapped
    // 5. Update swap map
}

/// Swap in a page
pub fn swap_in(_vaddr: usize, slot: usize) -> Result<(), i32> {
    // In real implementation:
    // 1. Allocate a physical frame
    // 2. Read the page from swap device
    // 3. Update the page table
    // 4. Free the swap slot
    // 5. Update statistics
    
    let mut manager = SWAP_MANAGER.lock();
    if let Some(ref mut m) = *manager {
        // Allocate frame (would call physical allocator)
        // let frame = alloc_phys_frame()?;
        
        // Read from swap
        // m.read_page(slot, frame)?;
        
        // Free swap slot
        m.free_swap(slot);
        
        Ok(())
    } else {
        Err(-1)
    }
}

/// Swap out a page
pub fn swap_out(vaddr: usize) -> Result<usize, i32> {
    // In real implementation:
    // 1. Find the page's physical frame
    // 2. Check if page is locked (mlock)
    // 3. Allocate a swap slot
    // 4. Write the page to swap device
    // 5. Update the page table to mark as swapped
    // 6. Free the physical frame
    // 7. Update statistics

    // Check if the page is locked
    if is_page_locked(vaddr) {
        common::debug!("swap: page at {:#x} is locked, skipping swap", vaddr);
        return Err(-12); // EACCES or similar - can't swap locked pages
    }

    let mut manager = SWAP_MANAGER.lock();
    if let Some(ref mut m) = *manager {
        if let Some(slot) = m.alloc_swap() {
            // Write to swap (would call physical page copier)
            // m.write_page(slot, frame)?;

            // Update page table entry
            // mark_page_swapped(vaddr, slot);

            Ok(slot)
        } else {
            Err(-1) // No swap space available
        }
    } else {
        Err(-1) // Swap not initialized
    }
}

/// Check if a page is locked (via mlock)
fn is_page_locked(vaddr: usize) -> bool {
    use crate::proc::procs_lock;

    let procs = procs_lock();
    for proc in procs.iter() {
        if let Some(p) = proc {
            // Calculate page offset from user base
            let user_base = 0x4000_0000;
            if vaddr >= user_base {
                let page_offset = (vaddr - user_base) / 4096;
                if page_offset < 64 * 16 && p.is_page_locked(page_offset) {
                    return true;
                }
            }
        }
    }
    false
}

/// Check if a page can be swapped out (not locked)
pub fn can_swap_out(vaddr: usize) -> bool {
    !is_page_locked(vaddr)
}
