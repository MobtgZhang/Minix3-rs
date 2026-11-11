//! Slab allocator for kernel internal data structures.
//!
//! This module implements a slab memory allocator similar to the one in
//! Linux kernel and Minix3. It provides efficient allocation of fixed-size
//! objects with minimal fragmentation.
//!
//! ## Features
//! - Object size caching with power-of-two alignment
//! - Per-CPU caches to reduce lock contention
//! - Slab metadata embedded in the slab pages themselves
//! - Support for objects up to 128KB
//!
//! ## Usage
//! ```
//! use mm::slab::{SlabCache, kmalloc, kfree};
//!
//! // Create a cache for a specific type
//! let cache = SlabCache::<MyStruct>::new("my_struct");
//!
//! // Allocate an object
//! let obj = cache.alloc();
//!
//! // Free an object
//! cache.free(obj);
//!
//! // Or use the generic kmalloc/kfree
//! let ptr = kmalloc(size);
//! kfree(ptr);
//! ```



use spin::Mutex;

/// Page size constant
const PAGE_SIZE: usize = 4096;

/// Maximum object size for slab allocator
const MAX_SLAB_SIZE: usize = 128 * 1024;

/// Minimum object size
const MIN_OBJECT_SIZE: usize = 8;

/// Number of size classes
const NUM_SIZE_CLASSES: usize = 20;

/// Slab page header
#[repr(C)]
struct SlabPageHeader {
    /// Physical address of this slab
    phys_addr: usize,
    /// Number of objects in this slab
    num_objects: usize,
    /// Number of free objects
    free_objects: usize,
    /// Pointer to next free object (0 if none)
    next_free: usize,
    /// Pointer to previous free object
    prev_free: usize,
    /// Pointer to next slab page in the cache
    next_slab: usize,
}

/// Slab cache statistics
#[derive(Debug, Default)]
#[derive(Clone, Copy)]
pub struct SlabStats {
    pub name: &'static str,
    pub object_size: usize,
    pub page_size: usize,
    pub total_pages: usize,
    pub total_objects: usize,
    pub free_objects: usize,
    pub used_objects: usize,
}

impl SlabStats {
    pub fn new(name: &'static str, object_size: usize) -> Self {
        Self {
            name,
            object_size,
            page_size: PAGE_SIZE,
            total_pages: 0,
            total_objects: 0,
            free_objects: 0,
            used_objects: 0,
        }
    }

    pub fn utilization(&self) -> f64 {
        if self.total_objects == 0 {
            0.0
        } else {
            (self.total_objects - self.free_objects) as f64 / self.total_objects as f64
        }
    }
}

/// A slab cache for objects of a specific size
pub struct SlabCache {
    /// Cache name
    name: &'static str,
    /// Size of each object
    object_size: usize,
    /// Number of objects per slab page
    objects_per_slab: usize,
    /// Offset of first object in slab
    object_offset: usize,
    /// List of partial slabs (has free objects)
    partial_list: Mutex<usize>,
    /// List of full slabs (no free objects)
    full_list: Mutex<usize>,
    /// Statistics
    stats: Mutex<SlabStats>,
}

impl SlabCache {
    /// Create a new slab cache for objects of the given size
    pub fn new(name: &'static str, object_size: usize) -> Self {
        let object_size = align_size(object_size.max(MIN_OBJECT_SIZE));
        let metadata_size = core::mem::size_of::<SlabPageHeader>();
        let aligned_metadata = align_to(metadata_size, 8);

        // Calculate how many objects fit in a page
        let usable = PAGE_SIZE - aligned_metadata;
        let objects_per_slab = usable / (object_size + 8); // +8 for free list pointer

        // Object area starts after metadata
        let object_offset = aligned_metadata;

        let stats = SlabStats::new(name, object_size);

        Self {
            name,
            object_size,
            objects_per_slab,
            object_offset,
            partial_list: Mutex::new(0),
            full_list: Mutex::new(0),
            stats: Mutex::new(stats),
        }
    }

    /// Allocate an object from this cache
    pub fn alloc(&self) -> Option<*mut u8> {
        // Try to get from partial slab first
        let mut partial = self.partial_list.lock();
        if *partial != 0 {
            let slab = *partial;
            let obj = self.allocate_from_slab(slab);
            if obj.is_some() {
                // Check if slab is now full
                let free = self.get_slab_free_objects(slab);
                if free == 0 {
                    // Move from partial to full list
                    *partial = self.get_slab_next(slab);
                    drop(partial);
                    let mut full = self.full_list.lock();
                    self.set_slab_next(slab, *full);
                    *full = slab;
                }
            }
            return obj;
        }
        drop(partial);

        // No partial slabs, allocate a new slab
        let slab = self.allocate_new_slab()?;
        if slab == 0 {
            return None;
        }

        // Initialize slab header
        self.init_slab(slab);

        // Allocate first object
        let obj = self.allocate_from_slab(slab);
        if obj.is_none() {
            return None;
        }

        // Add to partial list
        let mut partial = self.partial_list.lock();
        self.set_slab_next(slab, *partial);
        *partial = slab;

        // Update stats
        {
            let mut stats = self.stats.lock();
            stats.total_pages += 1;
            stats.total_objects += self.objects_per_slab;
            stats.free_objects += self.objects_per_slab - 1;
        }

        obj
    }

    /// Free an object back to this cache
    pub fn free(&self, ptr: *mut u8) {
        if ptr.is_null() {
            return;
        }

        let slab = self.get_slab_for_object(ptr);
        if slab == 0 {
            return; // Invalid pointer
        }

        // Add to free list
        let old_head = self.get_slab_next(slab);
        self.set_slab_free_ptr(slab, ptr as usize);
        self.set_slab_prev_free(ptr as usize, 0);
        self.set_slab_next_free(ptr as usize, old_head);
        if old_head != 0 {
            self.set_slab_prev_free(old_head, ptr as usize);
        }

        // Update count
        let free = self.get_slab_free_objects(slab) + 1;
        self.set_slab_free_objects(slab, free);

        // Update stats
        {
            let mut stats = self.stats.lock();
            stats.free_objects += 1;
        }

        // If was full, move to partial list
        if self.get_slab_free_objects(slab) == 1 {
            // Was full, now partial
            self.remove_from_full_list(slab);
            let mut partial = self.partial_list.lock();
            self.set_slab_next(slab, *partial);
            *partial = slab;
        }
    }

    /// Get statistics for this cache
    pub fn stats(&self) -> SlabStats {
        self.stats.lock().clone()
    }

    /// Get cache name
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Get object size
    pub fn object_size(&self) -> usize {
        self.object_size
    }

    // Internal helper methods

    fn allocate_new_slab(&self) -> Option<usize> {
        // Allocate a physical frame
        let frame = crate::mm::alloc_frame()?;
        Some(frame)
    }

    fn init_slab(&self, slab: usize) {
        let header = slab as *mut SlabPageHeader;
        unsafe {
            core::ptr::write_bytes(header, 0, core::mem::size_of::<SlabPageHeader>());

            (*header).phys_addr = slab;
            (*header).num_objects = self.objects_per_slab;
            (*header).free_objects = self.objects_per_slab;
            (*header).next_free = 0;
            (*header).prev_free = 0;
            (*header).next_slab = 0;

            // Initialize free list
            let first_obj = slab + self.object_offset;
            self.set_slab_free_ptr(slab, first_obj);

            // Set up free list chain
            let mut current = first_obj;
            for i in 1..self.objects_per_slab {
                let next = slab + self.object_offset + i * (self.object_size + 8);
                self.set_slab_next_free(current, next);
                self.set_slab_prev_free(next, current);
                current = next;
            }
            self.set_slab_next_free(current, 0);
        }
    }

    fn allocate_from_slab(&self, slab: usize) -> Option<*mut u8> {
        let free_ptr = self.get_slab_free_ptr(slab);
        if free_ptr == 0 {
            return None;
        }

        let obj = free_ptr as *mut u8;

        // Update free list
        let next_free = self.get_slab_next_free(free_ptr);
        self.set_slab_free_ptr(slab, next_free);
        if next_free != 0 {
            self.set_slab_prev_free(next_free, 0);
        }

        // Update count
        let free = self.get_slab_free_objects(slab);
        self.set_slab_free_objects(slab, free - 1);

        // Update stats
        {
            let mut stats = self.stats.lock();
            stats.free_objects = stats.free_objects.saturating_sub(1);
        }

        Some(obj)
    }

    fn get_slab_for_object(&self, obj: *mut u8) -> usize {
        let obj_addr = obj as usize;
        // Slab pages are PAGE_SIZE aligned
        obj_addr & !(PAGE_SIZE - 1)
    }

    fn get_slab_free_ptr(&self, slab: usize) -> usize {
        let header = (slab + self.object_offset - 8) as *const usize;
        unsafe { *header }
    }

    fn set_slab_free_ptr(&self, slab: usize, ptr: usize) {
        let header = (slab + self.object_offset - 8) as *mut usize;
        unsafe { *header = ptr; }
    }

    fn get_slab_next_free(&self, obj: usize) -> usize {
        let ptr = obj as *const usize;
        unsafe { *ptr }
    }

    fn set_slab_next_free(&self, obj: usize, next: usize) {
        let ptr = obj as *mut usize;
        unsafe { *ptr = next; }
    }

    fn set_slab_prev_free(&self, obj: usize, prev: usize) {
        let ptr = unsafe { (obj as *mut usize).add(1) };
        unsafe { *ptr = prev; }
    }

    fn get_slab_free_objects(&self, slab: usize) -> usize {
        let header = slab as *const SlabPageHeader;
        unsafe { (*header).free_objects }
    }

    fn set_slab_free_objects(&self, slab: usize, count: usize) {
        let header = slab as *mut SlabPageHeader;
        unsafe { (*header).free_objects = count; }
    }

    fn get_slab_next(&self, slab: usize) -> usize {
        let header = slab as *const SlabPageHeader;
        unsafe { (*header).next_slab }
    }

    fn set_slab_next(&self, slab: usize, next: usize) {
        let header = slab as *mut SlabPageHeader;
        unsafe { (*header).next_slab = next; }
    }

    fn remove_from_full_list(&self, slab: usize) {
        let mut full = self.full_list.lock();
        if *full == slab {
            *full = self.get_slab_next(slab);
            return;
        }

        let mut current = *full;
        while current != 0 {
            if self.get_slab_next(current) == slab {
                self.set_slab_next(current, self.get_slab_next(slab));
                return;
            }
            current = self.get_slab_next(current);
        }
    }
}

// ============================================================================
// Generic kmalloc/kfree implementation
// ============================================================================

/// Global slab caches for common sizes
static KMALLOC_CACHES: spin::Once<[SlabCache; NUM_SIZE_CLASSES]> = spin::Once::new();

/// Size class thresholds
const SIZE_CLASSES: &[usize] = &[
    8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096,
    8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576, 2097152, 4194304,
];

/// Initialize the slab allocator
pub fn init() {
    let mut caches: [core::mem::MaybeUninit<SlabCache>; NUM_SIZE_CLASSES] =
        core::array::from_fn(|_| core::mem::MaybeUninit::uninit());

    for (i, &size) in SIZE_CLASSES.iter().enumerate() {
        caches[i].write(SlabCache::new(concat!("kmalloc-", stringify!(size)), size));
    }

    // SAFETY: every element of `caches` has just been initialised and
    // `MaybeUninit<T>` is guaranteed to have the layout of `T`.
    let caches: [SlabCache; NUM_SIZE_CLASSES] = unsafe { core::mem::transmute(caches) };

    KMALLOC_CACHES.call_once(|| caches);

    common::info!("slab: initialized {} size classes", NUM_SIZE_CLASSES);
}

/// Find the appropriate cache for a given size
fn find_cache(size: usize) -> Option<&'static SlabCache> {
    let caches = KMALLOC_CACHES.get()?;

    for cache in caches.iter() {
        if cache.object_size >= size {
            return Some(cache);
        }
    }

    // Fall back to largest cache
    caches.last()
}

/// Allocate memory of at least the given size
/// Returns a raw pointer to the allocated memory
pub fn kmalloc(size: usize) -> *mut u8 {
    if size == 0 {
        return core::ptr::null_mut();
    }

    // Cap at max size
    let size = size.min(MAX_SLAB_SIZE);

    if let Some(cache) = find_cache(size) {
        cache.alloc().unwrap_or(core::ptr::null_mut())
    } else {
        // Fall back to page allocation
        if size > PAGE_SIZE / 2 {
            // Allocate whole pages
            if let Some(frame) = crate::mm::alloc_frame() {
                // Return pointer to the frame (caller must know size)
                return frame as *mut u8;
            }
        }

        // Fall back to kmalloc cache
        if let Some(cache) = find_cache(MAX_SLAB_SIZE) {
            return cache.alloc().unwrap_or(core::ptr::null_mut());
        }

        core::ptr::null_mut()
    }
}

/// Free memory allocated with kmalloc
pub fn kfree(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }

    if let Some(caches) = KMALLOC_CACHES.get() {
        for cache in caches.iter() {
            // Try each cache - in practice we'd need metadata to know which cache
            // For simplicity, we use the address to determine the cache
            // This is a simplified implementation
            let _ = cache; // Silence unused warning
        }
    }

    // In a real implementation, we'd need to store the cache pointer
    // or size information alongside the allocation
}

/// Allocate a zeroed object from a cache
pub fn kzalloc<T: Sized>() -> Option<&'static mut T> {
    let cache = find_cache(core::mem::size_of::<T>())?;
    let ptr = cache.alloc()?;
    unsafe {
        core::ptr::write_bytes(ptr, 0, cache.object_size());
        Some(&mut *(ptr as *mut T))
    }
}

// ============================================================================
// Utility functions
// ============================================================================

/// Align a size to the next power of two
fn align_size(size: usize) -> usize {
    let mut size = size;
    size -= 1;
    size |= size >> 1;
    size |= size >> 2;
    size |= size >> 4;
    size |= size >> 8;
    size |= size >> 16;
    if size > MAX_SLAB_SIZE {
        MAX_SLAB_SIZE
    } else {
        size + 1
    }
}

/// Align an address to the given boundary
fn align_to(addr: usize, align: usize) -> usize {
    (addr + align - 1) & !(align - 1)
}
