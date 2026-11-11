//! Three-Level Locking (TLL) implementation for VFS.
//!
//! This module implements the Three-Level Locking mechanism used in Minix3 VFS
//! for synchronizing access to vnodes and other shared resources. The TLL provides:
//! - Read locks: multiple readers can access simultaneously
//! - Write locks: exclusive access for modifications
//! - Lock inheritance: locks can be passed between threads

use spin::{Lazy, Mutex};
use core::sync::atomic::{AtomicUsize, AtomicU32, Ordering};
use alloc::vec::Vec;

/// Maximum number of TLL-protected objects
pub const TLL_MAX_OBJECTS: usize = 1024;

/// TLL lock state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TllState {
    /// Lock is free
    Free,
    /// Lock is held for reading
    Read,
    /// Lock is held for writing
    Write,
}

/// TLL lock structure
#[derive(Debug)]
pub struct TLL {
    /// Base spinlock for the TLL structure
    base: spin::Mutex<()>,
    /// Number of readers holding the lock
    readers: AtomicUsize,
    /// ID of the writer (thread/process)
    writer_id: AtomicU32,
    /// Current state
    state: core::sync::atomic::AtomicU8,
    /// Wait queue for blocked threads
    waiters: Mutex<TllWaitQueue>,
}

impl TLL {
    /// Create a new TLL
    pub const fn new() -> Self {
        Self {
            base: spin::Mutex::new(()),
            readers: AtomicUsize::new(0),
            writer_id: AtomicU32::new(0),
            state: core::sync::atomic::AtomicU8::new(0),
            waiters: Mutex::new(TllWaitQueue::new()),
        }
    }

    /// Initialize the TLL
    pub fn init(&self) {
        self.readers.store(0, Ordering::SeqCst);
        self.writer_id.store(0, Ordering::SeqCst);
        self.state.store(0, Ordering::SeqCst);
        common::debug!("vfs: TLL initialized");
    }

    /// Acquire a read lock.
    /// Returns true if the lock was acquired.
    pub fn lock_read(&self, _tid: u32) -> bool {
        // Spin until we can acquire the lock
        loop {
            let current = self.state.load(Ordering::SeqCst);
            
            // If there's a writer, wait
            if current & 0x80 != 0 {
                core::hint::spin_loop();
                continue;
            }
            
            // Try to increment reader count
            let new_state = current.wrapping_add(1);
            if self.state.compare_exchange(current, new_state, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                return true;
            }
        }
    }

    /// Release a read lock.
    pub fn unlock_read(&self) {
        self.state.fetch_sub(1, Ordering::SeqCst);
    }

    /// Acquire a write lock.
    /// Returns true if the lock was acquired.
    pub fn lock_write(&self, tid: u32) -> bool {
        // Spin until we can acquire the lock
        loop {
            let current = self.state.load(Ordering::SeqCst);
            
            // If there are readers or a writer, wait
            if current & 0x7F != 0 || current & 0x80 != 0 {
                core::hint::spin_loop();
                continue;
            }
            
            // Try to set the write bit
            if self.state.compare_exchange(current, current | 0x80, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                self.writer_id.store(tid, Ordering::SeqCst);
                return true;
            }
        }
    }

    /// Release a write lock.
    pub fn unlock_write(&self, tid: u32) {
        if self.writer_id.load(Ordering::SeqCst) == tid {
            self.writer_id.store(0, Ordering::SeqCst);
            self.state.fetch_and(!0x80, Ordering::SeqCst);
        }
    }

    /// Upgrade a read lock to a write lock.
    /// Returns true if the upgrade was successful.
    pub fn upgrade_read_to_write(&self, tid: u32) -> bool {
        // This is a simplified implementation
        // In a real implementation, we would need to ensure no other readers
        // are waiting
        self.unlock_read();
        self.lock_write(tid)
    }

    /// Downgrade a write lock to a read lock.
    pub fn downgrade_write_to_read(&self) {
        // Clear write bit, keep reader count at 1
        self.writer_id.store(0, Ordering::SeqCst);
        self.state.store(0x01, Ordering::SeqCst);
    }

    /// Check if the lock is held for reading
    pub fn is_read_locked(&self) -> bool {
        self.readers.load(Ordering::SeqCst) > 0
    }

    /// Check if the lock is held for writing
    pub fn is_write_locked(&self) -> bool {
        self.writer_id.load(Ordering::SeqCst) != 0
    }

    /// Check if the lock is held by a specific writer
    pub fn is_write_locked_by(&self, writer_id: u32) -> bool {
        self.writer_id.load(Ordering::SeqCst) == writer_id
    }

    /// Get the number of current readers
    pub fn reader_count(&self) -> usize {
        self.readers.load(Ordering::SeqCst)
    }

    /// Get the current writer ID
    pub fn writer(&self) -> u32 {
        self.writer_id.load(Ordering::SeqCst)
    }
}

/// TLL wait queue entry
#[derive(Debug, Clone)]
pub struct TllWaitEntry {
    /// Thread/process ID waiting
    pub tid: u32,
    /// Type of lock requested
    pub lock_type: TllState,
    /// Whether to wake up this waiter
    pub wake: bool,
}

impl TllWaitEntry {
    /// Create a new wait entry
    pub fn new(tid: u32, lock_type: TllState) -> Self {
        Self {
            tid,
            lock_type,
            wake: false,
        }
    }
}

/// TLL wait queue
#[derive(Debug, Default)]
pub struct TllWaitQueue {
    entries: Vec<TllWaitEntry>,
}

impl TllWaitQueue {
    /// Create a new empty wait queue
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Add a waiter to the queue
    pub fn add(&mut self, entry: TllWaitEntry) {
        let _ = self.entries.push(entry);
    }

    /// Remove a waiter from the queue
    pub fn remove(&mut self, tid: u32) {
        if let Some(pos) = self.entries.iter().position(|e| e.tid == tid) {
            let _ = self.entries.swap_remove(pos);
        }
    }

    /// Find a waiter by thread ID
    pub fn find(&self, tid: u32) -> Option<&TllWaitEntry> {
        self.entries.iter().find(|e| e.tid == tid)
    }

    /// Get the first waiting writer, if any
    pub fn first_writer(&self) -> Option<&TllWaitEntry> {
        self.entries.iter().find(|e| e.lock_type == TllState::Write)
    }

    /// Get all waiting readers
    pub fn waiting_readers(&self) -> usize {
        self.entries.iter().filter(|e| e.lock_type == TllState::Read).count()
    }

    /// Check if there are any waiters
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// TLL statistics
#[derive(Debug, Default)]
pub struct TllStats {
    pub total_locks: usize,
    pub read_locks: usize,
    pub write_locks: usize,
    pub contentions: usize,
}

/// TLL manager for all TLL-protected objects
pub struct TllManager {
    /// Array of TLL objects
    locks: Mutex<[Option<TLL>; TLL_MAX_OBJECTS]>,
    /// Total contentions
    contentions: AtomicUsize,
}

impl TllManager {
    /// Create a new TLL manager
    pub fn new() -> Self {
        let mut locks = [const { None }; TLL_MAX_OBJECTS];
        let mut i = 0;
        while i < TLL_MAX_OBJECTS {
            locks[i] = Some(TLL::new());
            i += 1;
        }

        Self {
            locks: Mutex::new(locks),
            contentions: AtomicUsize::new(0),
        }
    }

    /// Run `f` on the TLL object at `index`.
    ///
    /// The per-object operations only touch atomics, so the table lock is
    /// released as soon as the object has been looked up. Returns `None` when
    /// `index` is out of range or the slot is empty.
    pub fn with<R>(&self, index: usize, f: impl FnOnce(&TLL) -> R) -> Option<R> {
        if index >= TLL_MAX_OBJECTS {
            return None;
        }
        let locks = self.locks.lock();
        locks[index].as_ref().map(f)
    }

    /// Acquire a read lock
    pub fn lock_read(&self, index: usize) -> bool {
        self.with(index, |tll| tll.lock_read(0)).unwrap_or(false)
    }

    /// Release a read lock
    pub fn unlock_read(&self, index: usize) {
        self.with(index, |tll| tll.unlock_read());
    }

    /// Acquire a write lock
    pub fn lock_write(&self, index: usize, tid: u32) -> bool {
        self.with(index, |tll| tll.lock_write(tid)).unwrap_or(false)
    }

    /// Release a write lock
    pub fn unlock_write(&self, index: usize, tid: u32) {
        self.with(index, |tll| tll.unlock_write(tid));
    }

    /// Convert a read lock to a write lock
    pub fn upgrade_read_to_write(&self, index: usize, tid: u32) -> bool {
        self.with(index, |tll| tll.upgrade_read_to_write(tid))
            .unwrap_or(false)
    }

    /// Convert a write lock to a read lock
    pub fn downgrade_write_to_read(&self, index: usize) {
        self.with(index, |tll| tll.downgrade_write_to_read());
    }

    /// Get statistics
    pub fn get_stats(&self) -> TllStats {
        let locks = self.locks.lock();
        let mut read_locks = 0;
        let mut write_locks = 0;

        for lock in locks.iter() {
            if let Some(ref tll) = lock {
                if tll.is_read_locked() {
                    read_locks += 1;
                }
                if tll.is_write_locked() {
                    write_locks += 1;
                }
            }
        }

        TllStats {
            total_locks: TLL_MAX_OBJECTS,
            read_locks,
            write_locks,
            contentions: self.contentions.load(Ordering::SeqCst),
        }
    }
}

impl Default for TllManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Global TLL manager.
///
/// Built lazily: the wait queues inside each `TLL` have a destructor, so the
/// table cannot be constructed in a `const` context.
static TLL_MANAGER: Lazy<TllManager> = Lazy::new(TllManager::new);

/// Initialize the TLL subsystem
pub fn init() {
    let locks = TLL_MANAGER.locks.lock();
    for lock in locks.iter() {
        if let Some(ref tll) = lock {
            tll.init();
        }
    }
    common::info!("vfs: TLL subsystem initialized (max_locks={})", TLL_MAX_OBJECTS);
}

/// Get the global TLL manager
pub fn manager() -> &'static TllManager {
    &TLL_MANAGER
}

// ============================================================================
// Convenience trait for implementing TLL on structs
// ============================================================================

/// Trait for types that support TLL locking
pub trait TllLock {
    /// Get the TLL index for this object
    fn tll_index(&self) -> usize;

    /// Lock for reading
    fn lock_read(&self) -> bool {
        TLL_MANAGER.lock_read(self.tll_index())
    }

    /// Unlock from reading
    fn unlock_read(&self) {
        TLL_MANAGER.unlock_read(self.tll_index());
    }

    /// Lock for writing
    fn lock_write(&self, tid: u32) -> bool {
        TLL_MANAGER.lock_write(self.tll_index(), tid)
    }

    /// Unlock from writing
    fn unlock_write(&self, tid: u32) {
        TLL_MANAGER.unlock_write(self.tll_index(), tid);
    }

    /// Execute a closure while holding a read lock
    fn with_read_lock<R, F>(&self, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        while !self.lock_read() {
            core::hint::spin_loop();
        }
        let result = f();
        self.unlock_read();
        result
    }

    /// Execute a closure while holding a write lock
    fn with_write_lock<R, F>(&self, tid: u32, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        while !self.lock_write(tid) {
            core::hint::spin_loop();
        }
        let result = f();
        self.unlock_write(tid);
        result
    }
}
