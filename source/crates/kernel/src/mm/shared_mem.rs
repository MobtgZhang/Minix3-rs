//! Shared memory management.
//!
//! This module implements System V style shared memory operations:
//! - shmget: Get shared memory segment
//! - shmat: Attach shared memory
//! - shmdt: Detach shared memory
//! - shmctl: Control shared memory
//!
//! Shared memory allows multiple processes to share memory regions
//! for efficient inter-process communication.

#![no_std]

use spin::Mutex;

/// Maximum number of shared memory segments
const MAX_SHM_SEGMENTS: usize = 128;

/// Maximum size of a shared memory segment (16 MB)
const MAX_SHM_SIZE: usize = 16 * 1024 * 1024;

/// Shared memory segment flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShmFlags {
    None,
    Create,     // IPC_CREAT - create if doesn't exist
    Exclusive,  // IPC_EXCL - fail if exists
    ReadOnly,   // SHM_RDONLY - attach as read-only
    NoRcv,      // SHM_RND - round address
}

/// Shared memory segment
#[derive(Debug)]
pub struct SharedMemory {
    pub id: i32,
    pub key: i32,
    pub size: usize,
    pub perm: u16,
    pub pages: Vec<usize>,
    pub refcount: usize,
    pub attached_pids: Vec<u32>,
    pub creator_pid: u32,
}

impl SharedMemory {
    pub fn new(id: i32, key: i32, size: usize, perm: u16, pid: u32) -> Self {
        Self {
            id,
            key,
            size: (size + 4095) & !4095, // Align to page
            perm,
            pages: Vec::new(),
            refcount: 0,
            attached_pids: Vec::new(),
            creator_pid: pid,
        }
    }

    pub fn page_count(&self) -> usize {
        (self.size + 4095) / 4096
    }
}

/// Shared memory statistics
#[derive(Debug, Default)]
pub struct ShmStats {
    pub total_segments: usize,
    pub total_pages: usize,
    pub total_size: usize,
    pub total_refs: usize,
}

/// Global shared memory table
static SHM_TABLE: Mutex<Option<ShmTable>> = Mutex::new(None);

/// Shared memory table
struct ShmTable {
    segments: [Option<SharedMemory>; MAX_SHM_SEGMENTS],
    next_id: i32,
    total_pages: usize,
}

impl ShmTable {
    fn new() -> Self {
        Self {
            segments: [const { None }; MAX_SHM_SEGMENTS],
            next_id: 0,
            total_pages: 0,
        }
    }

    fn alloc_segment(&mut self) -> Option<usize> {
        for i in 0..MAX_SHM_SEGMENTS {
            if self.segments[i].is_none() {
                return Some(i);
            }
        }
        None
    }

    fn find_by_key(&self, key: i32) -> Option<usize> {
        for i in 0..MAX_SHM_SEGMENTS {
            if let Some(ref seg) = self.segments[i] {
                if seg.key == key {
                    return Some(i);
                }
            }
        }
        None
    }

    fn find_by_id(&self, id: i32) -> Option<usize> {
        for i in 0..MAX_SHM_SEGMENTS {
            if let Some(ref seg) = self.segments[i] {
                if seg.id == id {
                    return Some(i);
                }
            }
        }
        None
    }

    fn alloc_id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn remove_segment(&mut self, index: usize) -> Option<SharedMemory> {
        self.segments[index].take()
    }
}

/// Initialize shared memory subsystem
pub fn init() {
    let table = ShmTable::new();
    *SHM_TABLE.lock() = Some(table);
    common::info!("shm: shared memory subsystem initialized");
}

/// shmget - Get shared memory segment
///
/// # Arguments
/// * `key` - IPC key (IPC_PRIVATE or ftok() result)
/// * `size` - Size in bytes
/// * `shmflg` - Flags (IPC_CREAT, IPC_EXCL, SHM_HUGETLB, mode)
///
/// # Returns
/// * `Ok(shmid)` - Shared memory ID on success
/// * `Err(errno)` - Error code
pub fn shmget(key: i32, size: usize, shmflg: i32) -> Result<i32, i32> {
    if size == 0 || size > MAX_SHM_SIZE {
        return Err(0x16); // EINVAL
    }

    let mut table_guard = SHM_TABLE.lock();
    let table = match &mut *table_guard {
        Some(t) => t,
        None => return Err(0x0D), // EIDRM or ENOMEM
    };

    // Check for existing segment
    if key != 0 { // Not IPC_PRIVATE
        if let Some(idx) = table.find_by_key(key) {
            let seg = table.segments[idx].as_ref().unwrap();

            // Check if requesting exclusive create
            if (shmflg & 0x800) != 0 { // IPC_EXCL
                return Err(0x0D); // EEXIST
            }

            // Check size
            if size > seg.size {
                return Err(0x16); // EINVAL
            }

            return Ok(seg.id);
        }
    }

    // Check if we should create
    if (shmflg & 0x100) == 0 { // Not IPC_CREAT
        return Err(0x02); // ENOENT
    }

    // Create new segment
    let seg_idx = table.alloc_segment().ok_or(0x0D)?; // ENOMEM

    let seg_id = table.alloc_id();

    // Allocate pages for the segment
    let page_count = (size + 4095) / 4096;
    let mut pages = Vec::with_capacity(page_count);

    for _ in 0..page_count {
        if let Some(frame) = crate::mm::alloc_frame() {
            pages.push(frame);
        } else {
            // Failed, roll back
            for frame in &pages {
                crate::mm::dealloc_frame(*frame);
            }
            return Err(0x0C); // ENOMEM
        }
    }

    let perm = (shmflg & 0x1FF) as u16; // Extract mode bits
    let creator_pid = 0; // Would come from process context

    let segment = SharedMemory::new(seg_id, key, size, perm, creator_pid);
    table.segments[seg_idx] = Some(segment);

    common::info!("shm: created segment id={} key={} size={}", seg_id, key, size);

    Ok(seg_id)
}

/// shmat - Attach shared memory segment
///
/// # Arguments
/// * `shmid` - Shared memory ID
/// * `shmaddr` - Desired address (NULL for automatic)
/// * `shmflg` - Flags (SHM_RDONLY, SHM_RND)
///
/// # Returns
/// * `Ok(addr)` - Attached address on success
/// * `Err(errno)` - Error code
pub fn shmat(shmid: i32, shmaddr: *mut u8, shmflg: i32) -> Result<*mut u8, i32> {
    let mut table_guard = SHM_TABLE.lock();
    let table = match &mut *table_guard {
        Some(t) => t,
        None => return Err(0x0D), // ENOMEM
    };

    let seg_idx = table.find_by_id(shmid).ok_or(0x02)?; // ENOENT
    let seg = table.segments[seg_idx].as_mut().unwrap();

    // Calculate attach address
    let attach_addr = if shmaddr.is_null() {
        // Automatic placement - would search for free address
        find_free_shm_addr(seg.page_count())?
    } else {
        if (shmflg & 0x200) == 0 { // Not SHM_RND
            shmaddr as usize
        } else {
            (shmaddr as usize) & !0xFFF
        }
    };

    // Check permissions
    let readonly = (shmflg & 0x1000) != 0; // SHM_RDONLY

    common::info!("shm: attaching segment {} at {:#x}", shmid, attach_addr);

    // Update segment metadata
    seg.refcount += 1;
    // In real implementation, would track attached PIDs

    // Return the address (actual mapping happens at page fault time)
    Ok(attach_addr as *mut u8)
}

/// shmdt - Detach shared memory segment
///
/// # Arguments
/// * `shmaddr` - Address returned by shmat
///
/// # Returns
/// * `Ok(0)` - Success
/// * `Err(errno)` - Error code
pub fn shmdt(shmaddr: *mut u8) -> Result<i32, i32> {
    // In real implementation, would look up the segment by address
    // and decrement refcount
    common::info!("shm: detaching at {:#x}", shmaddr as usize);
    Ok(0)
}

/// shmctl - Shared memory control operation
///
/// # Arguments
/// * `shmid` - Shared memory ID
/// * `cmd` - Command (IPC_STAT, IPC_SET, IPC_RMID, SHM_LOCK, SHM_UNLOCK)
/// * `buf` - Buffer for IPC_STAT
///
/// # Returns
/// * `Ok(0)` - Success for most commands
/// * `Err(errno)` - Error code
pub fn shmctl(shmid: i32, cmd: i32, _buf: usize) -> Result<i32, i32> {
    let mut table_guard = SHM_TABLE.lock();
    let table = match &mut *table_guard {
        Some(t) => t,
        None => return Err(0x0D),
    };

    let seg_idx = table.find_by_id(shmid).ok_or(0x02)?; // ENOENT
    let seg = table.segments[seg_idx].as_mut().unwrap();

    match cmd {
        0 => { // IPC_STAT - not implemented here
            Err(0x15) // EFAULT
        }
        1 => { // IPC_SET - not implemented here
            Err(0x15) // EFAULT
        }
        2 => { // IPC_RMID - Mark for removal
            if seg.refcount == 0 {
                // Free the pages
                for frame in &seg.pages {
                    crate::mm::dealloc_frame(*frame);
                }
                table.remove_segment(seg_idx);
                common::info!("shm: removed segment {}", shmid);
            } else {
                // Mark as destroyed, will be removed when refcount reaches 0
                seg.key = -1;
            }
            Ok(0)
        }
        3 => { // SHM_LOCK - Lock segment in memory
            // Not implemented - would use mlock
            Ok(0)
        }
        4 => { // SHM_UNLOCK - Unlock segment
            Ok(0)
        }
        11 => { // SHM_STAT - Get status
            Ok(0)
        }
        12 => { // SHM_INFO - Get info
            Ok(0)
        }
        13 => { // SHM_STAT_ANY - Get status (any permission)
            Ok(0)
        }
        14 => { // SHM_DEST - Mark segment for destruction
            seg.key = -1;
            Ok(0)
        }
        15 => { // SHM_LOCK | SHM_LARGE_PAGE | SHM_HUGETLB
            Ok(0)
        }
        16 => { // SHM_HUGE_2MB
            Ok(0)
        }
        17 => { // SHM_HUGE_1GB
            Ok(0)
        }
        _ => Err(0x16), // EINVAL
    }
}

/// Find a free address range for shared memory
fn find_free_shm_addr(page_count: usize) -> Result<usize, i32> {
    // Would search user address space for a gap
    // For now, return a fixed range
    let base = 0x70000000;
    let size = page_count * 4096;

    // In real implementation, would check against existing mappings
    // and VMAs
    Ok(base)
}

/// Get shared memory statistics
pub fn get_stats() -> ShmStats {
    let guard = SHM_TABLE.lock();
    match &*guard {
        Some(table) => {
            let mut total_segments = 0;
            let mut total_pages = 0;
            let mut total_size = 0;
            let mut total_refs = 0;

            for seg in &table.segments {
                if let Some(s) = seg {
                    total_segments += 1;
                    total_pages += s.page_count();
                    total_size += s.size;
                    total_refs += s.refcount;
                }
            }

            ShmStats {
                total_segments,
                total_pages,
                total_size,
                total_refs,
            }
        }
        None => ShmStats::default(),
    }
}

/// Dump shared memory statistics
pub fn dump_stats() {
    let stats = get_stats();
    common::info!(
        "shm stats: segments={} pages={} size={} bytes refs={}",
        stats.total_segments,
        stats.total_pages,
        stats.total_size,
        stats.total_refs
    );
}
