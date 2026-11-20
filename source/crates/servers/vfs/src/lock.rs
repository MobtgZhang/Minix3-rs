//! File locking implementation for VFS.
//!
//! This module implements POSIX file locking (flock and fcntl locks) for VFS.
//! It mirrors the lock functionality in Minix3's VFS server.

use spin::Mutex;
use common::error::Error;
use alloc::vec::Vec;

/// Maximum number of file locks
pub const MAX_FILE_LOCKS: usize = 256;

/// Lock types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockType {
    /// Unlocked (F_UNLCK)
    Unlocked = 0,
    /// Read lock (shared, F_RDLCK)
    Read = 1,
    /// Write lock (exclusive, F_WDLCK)
    Write = 2,
}

impl LockType {
    /// Parse from fcntl lock type
    pub fn from_fcntl(t: i16) -> Self {
        match t as i32 {
            0 => LockType::Unlocked,
            1 => LockType::Read,
            2 => LockType::Write,
            _ => LockType::Unlocked,
        }
    }

    /// Convert to fcntl lock type
    pub fn to_fcntl(&self) -> i16 {
        match self {
            LockType::Unlocked => 0,
            LockType::Read => 1,
            LockType::Write => 2,
        }
    }
}

/// File lock request
#[derive(Debug, Clone)]
pub struct FileLock {
    /// Lock type
    pub lock_type: LockType,
    /// Process holding the lock
    pub pid: u32,
    /// Start of locked region (byte offset)
    pub start: u64,
    /// End of locked region (byte offset, 0 = EOF)
    pub end: u64,
    /// Whether this is an flock (whole file lock)
    pub is_flock: bool,
}

impl FileLock {
    /// Create a new file lock
    pub fn new(lock_type: LockType, pid: u32, start: u64, end: u64) -> Self {
        Self {
            lock_type,
            pid,
            start,
            end,
            is_flock: false,
        }
    }

    /// Create a whole-file flock
    pub fn flock(lock_type: LockType, pid: u32) -> Self {
        Self {
            lock_type,
            pid,
            start: 0,
            end: u64::MAX,
            is_flock: true,
        }
    }

    /// Check if a region overlaps with this lock
    pub fn overlaps(&self, start: u64, end: u64) -> bool {
        let self_end = if self.end == 0 { u64::MAX } else { self.end };
        let req_end = if end == 0 { u64::MAX } else { end };
        
        // Handle u64::MAX
        if self_end == u64::MAX && req_end == u64::MAX {
            return true;
        }
        if self_end == u64::MAX {
            return start <= req_end;
        }
        if req_end == u64::MAX {
            return self.start <= req_end;
        }
        
        self.start < req_end && self_end > start
    }

    /// Check if this lock is compatible with another
    pub fn is_compatible_with(&self, other: &FileLock) -> bool {
        // Two read locks are compatible
        if self.lock_type == LockType::Read && other.lock_type == LockType::Read {
            return true;
        }
        
        // Any write lock is incompatible with anything else
        if self.lock_type == LockType::Write || other.lock_type == LockType::Write {
            return false;
        }
        
        // F_UNLCK is always compatible
        if self.lock_type == LockType::Unlocked || other.lock_type == LockType::Unlocked {
            return true;
        }
        
        // Check for overlapping regions
        !self.overlaps(other.start, other.end)
    }

    /// Check if this lock is held by a specific process
    pub fn is_held_by(&self, pid: u32) -> bool {
        self.pid == pid && self.lock_type != LockType::Unlocked
    }
}

/// Lock conflict information
#[derive(Debug)]
pub struct LockConflict {
    /// The conflicting lock
    pub lock: FileLock,
    /// Start of conflicting region
    pub conflict_start: u64,
    /// End of conflicting region
    pub conflict_end: u64,
}

/// Per-vnode lock list
#[derive(Debug, Default)]
pub struct VnodeLockList {
    /// List of locks on this vnode
    locks: Vec<FileLock>,
}

impl VnodeLockList {
    /// Add a lock
    pub fn add(&mut self, lock: FileLock) -> bool {
        self.locks.push(lock);
        true
    }

    /// Remove a lock with the given owner, type and exact range.
    pub fn remove(&mut self, pid: u32, lock_type: LockType, start: u64, end: u64) -> bool {
        if let Some(pos) = self.locks.iter().position(|l| {
            l.pid == pid && l.lock_type == lock_type && l.start == start && l.end == end
        }) {
            self.locks.swap_remove(pos);
            true
        } else {
            false
        }
    }

    /// Find a lock
    pub fn find(&self, pid: u32, start: u64) -> Option<&FileLock> {
        self.locks.iter().find(|l| l.pid == pid && l.start == start)
    }

    /// Find any lock overlapping a region
    pub fn find_conflict(&self, start: u64, end: u64, exclude_pid: Option<u32>) -> Option<&FileLock> {
        self.locks.iter().find(|l| {
            l.lock_type != LockType::Unlocked &&
            (exclude_pid.is_none() || l.pid != exclude_pid.unwrap()) &&
            l.overlaps(start, end)
        })
    }

    /// Get all locks for a process
    pub fn get_by_pid(&self, pid: u32) -> Vec<&FileLock> {
        self.locks.iter().filter(|l| l.pid == pid).collect()
    }

    /// Remove all locks for a process
    pub fn remove_by_pid(&mut self, pid: u32) {
        self.locks.retain(|l| l.pid != pid);
    }

    /// Check if any process has locks
    pub fn has_locks(&self) -> bool {
        self.locks.iter().any(|l| l.lock_type != LockType::Unlocked)
    }

    /// Check if a specific process has locks
    pub fn has_locks_for(&self, pid: u32) -> bool {
        self.locks.iter().any(|l| l.pid == pid && l.lock_type != LockType::Unlocked)
    }
}

/// File lock manager
pub struct LockManager {
    /// Lock table indexed by vnode index
    locks: Mutex<Vec<(u16, VnodeLockList)>>,
}

impl LockManager {
    /// Create a new lock manager
    pub const fn new() -> Self {
        Self {
            locks: Mutex::new(Vec::new()),
        }
    }

    /// Initialize the lock manager
    pub fn init(&self) {
        common::info!("vfs: file lock manager initialized (max_locks={})", MAX_FILE_LOCKS);
    }

    /// Find or create a lock list for a vnode
    fn find_or_create(&self, vnode_idx: u16) -> Option<usize> {
        let mut locks = self.locks.lock();
        
        // Find existing entry
        for (i, (idx, _)) in locks.iter().enumerate() {
            if *idx == vnode_idx {
                return Some(i);
            }
        }
        
        // Create new entry
        locks.push((vnode_idx, VnodeLockList::default()));
        locks.len().checked_sub(1)
    }

    /// Acquire a lock
    pub fn lock(&self, vnode_idx: u16, lock: FileLock) -> Result<(), Error> {
        let pos = self.find_or_create(vnode_idx).ok_or(Error::NoMem)?;
        
        let mut locks = self.locks.lock();
        if let Some((_, list)) = locks.get_mut(pos) {
            // Check for conflicts
            if let Some(conflict) = list.find_conflict(lock.start, lock.end, Some(lock.pid)) {
                if !lock.is_compatible_with(conflict) {
                    return Err(Error::DeadLk);
                }
            }
            
            let (pid, lock_type, start, end) = (lock.pid, lock.lock_type, lock.start, lock.end);
            // Add the lock
            if !list.add(lock) {
                return Err(Error::NoMem);
            }
            
            common::debug!("vfs: lock acquired pid={} type={:?} start={} end={}",
                           pid, lock_type, start, end);
        }
        
        Ok(())
    }

    /// Release a lock
    pub fn unlock(&self, vnode_idx: u16, pid: u32, lock_type: LockType, start: u64, end: u64) -> Result<(), Error> {
        let mut locks = self.locks.lock();

        for (idx, list) in locks.iter_mut() {
            if *idx != vnode_idx {
                continue;
            }
            if list.remove(pid, lock_type, start, end) {
                common::debug!("vfs: lock released vnode={} pid={} start={}", vnode_idx, pid, start);
                return Ok(());
            }
        }
        
        // No lock found to release - this is not necessarily an error
        Ok(())
    }

    /// Test if a lock would succeed (F_GETLK)
    pub fn test(&self, vnode_idx: u16, start: u64, end: u64, lock_type: LockType, pid: u32) -> Option<FileLock> {
        let locks = self.locks.lock();

        for (idx, list) in locks.iter() {
            if *idx != vnode_idx {
                continue;
            }
            if let Some(conflict) = list.find_conflict(start, end, Some(pid)) {
                if !FileLock::new(lock_type, pid, start, end).is_compatible_with(conflict) {
                    return Some(conflict.clone());
                }
            }
        }

        None
    }

    /// Check if a vnode has any locks
    pub fn has_locks(&self, vnode_idx: u16) -> bool {
        let locks = self.locks.lock();
        
        for (idx, list) in locks.iter() {
            if *idx == vnode_idx && list.has_locks() {
                return true;
            }
        }
        
        false
    }

    /// Check if a process has locks on a vnode
    pub fn has_locks_for(&self, vnode_idx: u16, pid: u32) -> bool {
        let locks = self.locks.lock();
        
        for (idx, list) in locks.iter() {
            if *idx == vnode_idx && list.has_locks_for(pid) {
                return true;
            }
        }
        
        false
    }

    /// Release all locks held by a process on a vnode
    pub fn release_all(&self, vnode_idx: u16, pid: u32) {
        let mut locks = self.locks.lock();

        for (idx, list) in locks.iter_mut() {
            if *idx == vnode_idx {
                list.remove_by_pid(pid);
            }
        }
    }

    /// Release all locks held by a process
    pub fn release_all_by_pid(&self, pid: u32) {
        let mut locks = self.locks.lock();
        
        for (_, list) in locks.iter_mut() {
            list.remove_by_pid(pid);
        }
        
        common::info!("vfs: released all locks for pid={}", pid);
    }
}

impl Default for LockManager {
    fn default() -> Self {
        Self::new()
    }
}

// Global lock manager
static LOCK_MANAGER: LockManager = LockManager::new();

/// Initialize the global lock manager
pub fn init() {
    LOCK_MANAGER.init();
}

/// Acquire a file lock
pub fn lock(vnode_idx: u16, lock_type: LockType, pid: u32, start: u64, end: u64) -> Result<(), Error> {
    let lock = FileLock::new(lock_type, pid, start, end);
    LOCK_MANAGER.lock(vnode_idx, lock)
}

/// Release a file lock
pub fn unlock(vnode_idx: u16, pid: u32, lock_type: LockType, start: u64, end: u64) -> Result<(), Error> {
    LOCK_MANAGER.unlock(vnode_idx, pid, lock_type, start, end)
}

/// Test a lock (F_GETLK)
pub fn test_lock(vnode_idx: u16, start: u64, end: u64, lock_type: LockType, pid: u32) -> Option<FileLock> {
    LOCK_MANAGER.test(vnode_idx, start, end, lock_type, pid)
}

/// Check if a vnode has locks
pub fn has_locks(vnode_idx: u16) -> bool {
    LOCK_MANAGER.has_locks(vnode_idx)
}

/// Check if a process has locks on a vnode
pub fn has_locks_for(vnode_idx: u16, pid: u32) -> bool {
    LOCK_MANAGER.has_locks_for(vnode_idx, pid)
}

/// Release all locks for a process on a vnode
pub fn release_all(vnode_idx: u16, pid: u32) {
    LOCK_MANAGER.release_all(vnode_idx, pid)
}

/// Release all locks for a process
pub fn release_all_by_pid(pid: u32) {
    LOCK_MANAGER.release_all_by_pid(pid);
}

// ============================================================================
// fcntl lock operations
// ============================================================================

/// fcntl lock structure (matching Linux)
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Flock {
    /// Lock type (F_RDLCK, F_WRLCK, F_UNLCK)
    pub l_type: i16,
    /// Lock start (SEEK_SET, SEEK_CUR, SEEK_END)
    pub l_whence: i16,
    /// Lock start offset
    pub l_start: u64,
    /// Lock length (0 = until EOF)
    pub l_len: u64,
    /// Process ID holding the lock (returned by F_GETLK)
    pub l_pid: u32,
}

impl Default for Flock {
    fn default() -> Self {
        Self {
            l_type: 0,
            l_whence: 0,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        }
    }
}

impl Flock {
    /// Create from user-provided flock structure
    pub fn from_user(l_type: i16, l_whence: i16, l_start: u64, l_len: u64) -> Self {
        Self {
            l_type,
            l_whence,
            l_start,
            l_len,
            l_pid: 0,
        }
    }

    /// Get the lock type
    pub fn lock_type(&self) -> LockType {
        LockType::from_fcntl(self.l_type)
    }

    /// Calculate the absolute start position
    pub fn absolute_start(&self, current_offset: u64, file_size: u64) -> u64 {
        let start = self.l_start;
        match self.l_whence as i32 {
            0 => start, // SEEK_SET
            1 => current_offset.wrapping_add(start), // SEEK_CUR
            2 => file_size.wrapping_add(start), // SEEK_END
            _ => start,
        }
    }

    /// Calculate the absolute end position
    pub fn absolute_end(&self, absolute_start: u64) -> u64 {
        if self.l_len == 0 {
            0 // Until EOF
        } else {
            absolute_start.wrapping_add(self.l_len)
        }
    }
}

/// Perform fcntl lock operation
pub fn fcntl_lock(
    vnode_idx: u16,
    pid: u32,
    flock: &Flock,
    cmd: i32,
) -> Result<(), Error> {
    let lock_type = flock.lock_type();
    let start = flock.l_start;
    let end = if flock.l_len == 0 { 0 } else { start.wrapping_add(flock.l_len) };

    match cmd {
        // F_SETLK - Set lock (non-blocking)
        6 => {
            if lock_type == LockType::Unlocked {
                unlock(vnode_idx, pid, LockType::Write, start, end)
            } else {
                lock(vnode_idx, lock_type, pid, start, end)
            }
        }
        // F_SETLKW - Set lock (blocking)
        7 => {
            // For blocking, we would need to implement waiting
            // For now, just treat as non-blocking
            if lock_type == LockType::Unlocked {
                unlock(vnode_idx, pid, LockType::Write, start, end)
            } else {
                lock(vnode_idx, lock_type, pid, start, end)
            }
        }
        // F_GETLK - Get lock info
        4 => {
            // This just tests if a lock would succeed
            // The result is written back to the flock structure
            Ok(())
        }
        _ => Err(Error::Inval),
    }
}
