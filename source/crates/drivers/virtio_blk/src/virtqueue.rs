//! VirtIO Virtqueue Implementation
//!
//! Virtqueues are the primary mechanism for communication between
//! the driver and the VirtIO device. They consist of three parts:
//! - Descriptor Table: describes buffers
//! - Available Ring: buffers ready for device consumption
//! - Used Ring: buffers consumed by device
//!
//! This implementation includes DMA memory management for proper
//! physical address configuration.

use alloc::boxed::Box;

/// Virtqueue descriptor flags
const VIRTQ_DESC_F_NEXT: u16 = 0x01;     // Chained with another descriptor
const VIRTQ_DESC_F_WRITE: u16 = 0x02;    // Device writes to this buffer
const VIRTQ_DESC_F_INDIRECT: u16 = 0x04; // Buffer contains descriptors

/// Virtqueue available ring flags
const VIRTQ_AVAIL_F_NO_INTERRUPT: u16 = 0x01;

/// Virtqueue used ring flags
const VIRTQ_USED_F_NO_NOTIFY: u16 = 0x01;

/// Virtqueue notification capability
const VIRTIO_PCI_NOTIFY: usize = 0x10;

/// DMA alignment requirement (must be 16-byte aligned for descriptors)
const VIRTQ_ALIGN: usize = 16;

/// Maximum queue size
const MAX_QUEUE_SIZE: usize = 256;

/// Maximum number of buffers per queue
const MAX_BUFFER_COUNT: usize = 32;

/// Virtqueue descriptor - must be 16-byte aligned
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy)]
pub struct VirtqDesc {
    /// Physical address of the buffer
    pub addr: u64,
    /// Length of the buffer in bytes
    pub len: u32,
    /// Descriptor flags
    pub flags: u16,
    /// Index of the next descriptor in the chain (if VIRTQ_DESC_F_NEXT is set)
    pub next: u16,
}

impl VirtqDesc {
    /// Create a new descriptor
    pub fn new() -> Self {
        Self {
            addr: 0,
            len: 0,
            flags: 0,
            next: 0,
        }
    }

    /// Chain this descriptor to `next` (sets VIRTQ_DESC_F_NEXT).
    pub fn set_next(&mut self, next: u16) {
        self.next = next;
        self.flags |= VIRTQ_DESC_F_NEXT;
    }

    /// Set the buffer length.
    pub fn set_len(&mut self, len: u32) {
        self.len = len;
    }

    /// Reset the descriptor
    pub fn reset(&mut self) {
        self.addr = 0;
        self.len = 0;
        self.flags = 0;
        self.next = 0;
    }

    /// Check if this descriptor is valid (has been used)
    pub fn is_valid(&self) -> bool {
        self.addr != 0 || self.len != 0
    }
}

/// Virtqueue available ring entry
#[repr(C, align(2))]
#[derive(Debug, Clone, Copy)]
pub struct VirtqAvail {
    /// Flags
    pub flags: u16,
    /// Head of the available ring (writer index)
    pub idx: u16,
}

/// Virtqueue used ring entry
#[repr(C, align(4))]
#[derive(Debug, Clone, Copy)]
pub struct VirtqUsedElem {
    /// Index of the first descriptor in the chain
    pub id: u32,
    /// Total length of data that was written to the buffer
    pub len: u32,
}

impl VirtqUsedElem {
    pub fn new() -> Self {
        Self {
            id: 0,
            len: 0,
        }
    }
}

/// Virtqueue used ring header
#[repr(C, align(2))]
#[derive(Debug, Clone, Copy)]
pub struct VirtqUsed {
    /// Flags
    pub flags: u16,
    /// Head of the used ring (writer index)
    pub idx: u16,
}

/// DMA-capable memory region for virtqueue
#[repr(C, align(4096))]
#[derive(Debug)]
pub struct VirtqDmaRegion {
    /// The DMA region data
    pub data: [u8; 65536],
}

impl VirtqDmaRegion {
    /// Create a new DMA region
    pub fn new() -> Self {
        Self {
            data: [0; 65536],
        }
    }
}

/// DMA memory allocator for virtqueues
/// In a real system, this would use a proper DMA allocator
pub struct VirtqDmaAllocator {
    /// Pre-allocated DMA regions
    regions: [Option<VirtqDmaRegion>; 4],
    /// Region indices in use
    in_use: [bool; 4],
}

impl VirtqDmaAllocator {
    /// Create a new DMA allocator
    pub const fn new() -> Self {
        Self {
            regions: [None, None, None, None],
            in_use: [false; 4],
        }
    }

    /// Initialize the allocator
    pub fn init(&mut self) {
        for i in 0..4 {
            self.regions[i] = Some(VirtqDmaRegion::new());
            self.in_use[i] = false;
        }
    }

    /// Allocate a DMA region for a virtqueue
    /// Returns virtual address, physical address, and size
    pub fn alloc_virtqueue(&mut self, queue_size: usize) -> Option<(usize, usize, usize)> {
        // Calculate required size
        // Descriptor table: 16 bytes * queue_size
        // Available ring: 6 bytes + 2 * queue_size bytes
        // Used ring: 6 bytes + 8 * queue_size bytes
        let desc_size = 16 * queue_size;
        let avail_size = (6 + 2 * queue_size + 2) & !2; // 2-byte aligned
        let used_size = (6 + 8 * queue_size + 4) & !4; // 4-byte aligned
        let total_size = (desc_size + avail_size + used_size + 4095) & !4095;

        // Find a free region
        for i in 0..4 {
            if !self.in_use[i] {
                self.in_use[i] = true;
                let region = self.regions[i].as_mut().unwrap();
                let vaddr = region.data.as_ptr() as usize;
                let paddr = virt_to_phys(vaddr);
                return Some((vaddr, paddr, total_size.min(65536)));
            }
        }
        None
    }

    /// Free a DMA region
    pub fn free(&mut self, vaddr: usize) {
        for i in 0..4 {
            if let Some(ref region) = self.regions[i] {
                if region.data.as_ptr() as usize == vaddr {
                    self.in_use[i] = false;
                    return;
                }
            }
        }
    }

    /// Allocate a DMA buffer for I/O operations
    pub fn alloc_buffer(&mut self, size: usize) -> Option<(usize, usize)> {
        // Align size to 512 bytes (sector size)
        let aligned_size = (size + 511) & !511;

        for i in 0..4 {
            if !self.in_use[i] {
                if aligned_size <= 16384 {
                    self.in_use[i] = true;
                    let region = self.regions[i].as_mut().unwrap();
                    let vaddr = region.data.as_ptr() as usize;
                    let paddr = virt_to_phys(vaddr);
                    return Some((vaddr, paddr));
                }
            }
        }
        None
    }

    /// Free a buffer
    pub fn free_buffer(&mut self, vaddr: usize) {
        self.free(vaddr);
    }
}

/// Convert virtual address to physical address
/// In a flat memory model (like a simple kernel), this is a identity mapping
/// In a real system with paging, this would use page table lookup
#[inline(always)]
pub fn virt_to_phys(vaddr: usize) -> usize {
    // For simplicity, assume identity mapping in the lower 4GB
    // In real VirtIO implementations, the hypervisor handles the mapping
    vaddr
}

/// Convert physical address to virtual address
#[inline(always)]
pub fn phys_to_virt(paddr: usize) -> usize {
    // Identity mapping
    paddr
}

/// Virtqueue structure with DMA support
pub struct Virtqueue {
    /// Size of the virtqueue
    size: usize,
    /// Queue number
    queue_num: u16,
    /// DMA region virtual address
    dma_vaddr: usize,
    /// DMA region physical address
    dma_paddr: usize,
    /// Descriptor table pointer
    desc: *mut VirtqDesc,
    /// Available ring pointer
    avail: *mut VirtqAvail,
    /// Used ring pointer
    used: *mut VirtqUsed,
    /// Buffer tracking
    buffers: [*mut u8; MAX_BUFFER_COUNT],
    /// Buffer count
    buffer_count: usize,
    /// Last seen used index
    last_used_idx: u16,
    /// Free descriptor list head
    free_head: u16,
    /// Number of free descriptors
    num_free: usize,
    /// Is initialized
    initialized: bool,
}

impl Virtqueue {
    /// Create a new virtqueue with DMA memory
    pub fn new(size: usize, queue_num: u16) -> Option<Self> {
        let size = size.min(MAX_QUEUE_SIZE);

        // Calculate memory layout
        let desc_size = 16 * size;
        let avail_size = (6 + 2 * size + 2) & !2;
        let used_size = (6 + 8 * size + 4) & !4;
        let total_size = desc_size + avail_size + used_size;

        if total_size > 65536 {
            return None;
        }

        // Allocate DMA memory
        // In a real system, use a proper DMA allocator
        static mut DMA_REGION: [u8; 65536] = [0; 65536];

        unsafe {
            let base = (&raw mut DMA_REGION).cast::<u8>() as usize;

            // Align base address
            let aligned_base = base.next_multiple_of(VIRTQ_ALIGN);
            if aligned_base - base + total_size > 65536 {
                return None;
            }

            let desc = aligned_base as *mut VirtqDesc;
            let avail = (aligned_base + desc_size) as *mut VirtqAvail;
            let used = (aligned_base + desc_size + avail_size) as *mut VirtqUsed;

            // Initialize descriptor table
            for i in 0..size {
                (*desc.add(i)).reset();
            }

            // Initialize available ring
            (*avail).flags = 0;
            (*avail).idx = 0;

            // Initialize used ring
            (*used).flags = 0;
            (*used).idx = 0;

            let phys_base = virt_to_phys(aligned_base);

            Some(Self {
                size,
                queue_num,
                dma_vaddr: aligned_base,
                dma_paddr: phys_base,
                desc,
                avail,
                used,
                buffers: [core::ptr::null_mut(); MAX_BUFFER_COUNT],
                buffer_count: 0,
                last_used_idx: 0,
                free_head: 0,
                num_free: size,
                initialized: true,
            })
        }
    }

    /// Get the physical address of the descriptor table
    pub fn desc_phys_addr(&self) -> usize {
        self.dma_paddr
    }

    /// Get the physical address of the available ring
    pub fn avail_phys_addr(&self) -> usize {
        self.dma_paddr + 16 * self.size
    }

    /// Get the physical address of the used ring
    pub fn used_phys_addr(&self) -> usize {
        let avail_size = (6 + 2 * self.size + 2) & !2;
        self.dma_paddr + 16 * self.size + avail_size
    }

    /// Get queue size
    pub fn size(&self) -> usize {
        self.size
    }

    /// Get queue number
    pub fn queue_num(&self) -> u16 {
        self.queue_num
    }

    /// Check if the queue is initialized
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Add a buffer to the queue for sending to device
    /// Returns the descriptor index
    pub fn add_buffer(&mut self, addr: u64, len: u32, is_write: bool) -> Option<u16> {
        if self.num_free == 0 {
            return None;
        }

        let desc_idx = self.free_head;
        let desc = unsafe { &mut *self.desc.add(desc_idx as usize) };

        desc.addr = addr;
        desc.len = len;
        desc.flags = 0;
        if is_write {
            desc.flags |= VIRTQ_DESC_F_WRITE;
        }

        // Find next free descriptor
        let mut current = desc_idx;
        while self.num_free > 0 {
            let next = (current + 1) % self.size as u16;
            if unsafe { (*self.desc.add(next as usize)).addr == 0 } {
                self.free_head = next;
                break;
            }
            current = next;
        }

        self.num_free -= 1;

        // Store buffer for tracking
        if self.buffer_count < MAX_BUFFER_COUNT {
            self.buffers[self.buffer_count] = addr as *mut u8;
            self.buffer_count += 1;
        }

        Some(desc_idx)
    }

    /// Add a descriptor chain to the available ring and notify the device
    pub fn kick(&mut self, desc_idx: u16) {
        unsafe {
            // Memory barrier to ensure descriptor is written
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);

            // Add to available ring
            let slot = (*self.avail).idx as usize % self.size;
            *self.avail.cast::<u16>().add(2 + slot) = desc_idx;

            // Increment available index
            (*self.avail).idx = (*self.avail).idx.wrapping_add(1);

            // Another memory barrier
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Check if there are completed descriptors
    pub fn get_completed(&mut self) -> Option<(u16, u32)> {
        unsafe {
            // Load acquire to see latest updates from device
            let used_idx = (*self.used).idx;

            if used_idx == self.last_used_idx {
                return None;
            }

            let slot = self.last_used_idx as usize % self.size;
            let elem = &*self.used.cast::<VirtqUsedElem>().add(slot);

            self.last_used_idx = self.last_used_idx.wrapping_add(1);

            Some((elem.id as u16, elem.len))
        }
    }

    /// Check if the used ring has new entries
    pub fn has_completed(&self) -> bool {
        unsafe {
            (*self.used).idx != self.last_used_idx
        }
    }

    /// Wait for completion with timeout
    pub fn wait_completion(&mut self, timeout: usize) -> Option<(u16, u32)> {
        for _ in 0..timeout {
            if let Some(result) = self.get_completed() {
                return Some(result);
            }
            // Yield to other processing
            unsafe {
                core::arch::asm!("pause", options(nomem, nostack, preserves_flags));
            }
        }
        None
    }

    /// Get descriptor at index
    pub fn get_descriptor(&self, idx: u16) -> Option<&VirtqDesc> {
        if idx as usize >= self.size {
            return None;
        }
        unsafe {
            Some(&*self.desc.add(idx as usize))
        }
    }

    /// Get descriptor mut at index
    pub fn get_descriptor_mut(&mut self, idx: u16) -> Option<&mut VirtqDesc> {
        if idx as usize >= self.size {
            return None;
        }
        unsafe {
            Some(&mut *self.desc.add(idx as usize))
        }
    }

    /// Reset the virtqueue
    pub fn reset(&mut self) {
        unsafe {
            // Clear all descriptors
            for i in 0..self.size {
                (*self.desc.add(i)).reset();
            }

            // Reset rings
            (*self.avail).flags = 0;
            (*self.avail).idx = 0;
            (*self.used).flags = 0;
            (*self.used).idx = 0;

            // Reset state
            self.last_used_idx = 0;
            self.free_head = 0;
            self.num_free = self.size;
            self.buffer_count = 0;

            // Clear buffer tracking
            for buf in &mut self.buffers {
                *buf = core::ptr::null_mut();
            }
        }
    }

    /// Get current available index
    pub fn avail_idx(&self) -> u16 {
        unsafe { (*self.avail).idx }
    }

    /// Get current used index
    pub fn used_idx(&self) -> u16 {
        unsafe { (*self.used).idx }
    }
}

impl Drop for Virtqueue {
    fn drop(&mut self) {
        self.reset();
    }
}

/// Virtqueue manager for managing multiple queues
pub struct VirtqueueManager {
    /// Virtqueue array
    queues: [Option<Box<Virtqueue>>; 16],
    /// DMA allocator
    dma: VirtqDmaAllocator,
}

impl VirtqueueManager {
    /// Create a new manager
    pub fn new() -> Self {
        Self {
            queues: [None, None, None, None, None, None, None, None,
                    None, None, None, None, None, None, None, None],
            dma: VirtqDmaAllocator::new(),
        }
    }

    /// Initialize the manager
    pub fn init(&mut self) {
        self.dma.init();
    }

    /// Create a new queue
    pub fn create_queue(&mut self, queue_num: usize, size: usize) -> Option<&mut Virtqueue> {
        if queue_num >= 16 {
            return None;
        }

        let queue = Virtqueue::new(size, queue_num as u16)?;
        self.queues[queue_num] = Some(Box::new(queue));
        self.queues[queue_num].as_mut().map(|q| &mut **q)
    }

    /// Get a queue
    pub fn queue(&mut self, queue_num: usize) -> Option<&mut Virtqueue> {
        if queue_num >= 16 {
            return None;
        }
        self.queues[queue_num].as_mut().map(|q| &mut **q)
    }

    /// Destroy a queue
    pub fn destroy_queue(&mut self, queue_num: usize) {
        if queue_num >= 16 {
            return;
        }
        self.queues[queue_num] = None;
    }

    /// Check if a queue exists
    pub fn has_queue(&self, queue_num: usize) -> bool {
        if queue_num >= 16 {
            return false;
        }
        self.queues[queue_num].is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_virtqueue_creation() {
        let mut manager = VirtqueueManager::new();
        manager.init();

        let queue = manager.create_queue(0, 32);
        assert!(queue.is_some());

        let q = queue.unwrap();
        assert_eq!(q.size(), 32);
        assert_eq!(q.queue_num(), 0);
        assert!(q.is_initialized());
    }

    #[test]
    fn test_descriptor_allocation() {
        let mut queue = Virtqueue::new(8, 0).unwrap();

        // Allocate descriptor
        let desc_idx = queue.add_buffer(0x1000, 512, false);
        assert!(desc_idx.is_some());
        assert_eq!(desc_idx.unwrap(), 0);
    }

    #[test]
    fn test_completion() {
        let mut queue = Virtqueue::new(8, 0).unwrap();

        // Initially no completions
        assert!(!queue.has_completed());
        assert!(queue.get_completed().is_none());
    }
}
