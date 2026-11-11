//! Process suspend/resume implementation for VFS.
//!
//! This module implements the mechanism for suspending and resuming processes
//! that are waiting for I/O operations. It mirrors the suspend/revive
//! functionality in Minix3's VFS server.

use spin::{Lazy, Mutex};
use common::error::Error;
use alloc::vec::Vec;

/// Maximum number of suspended processes
pub const MAX_SUSPENDED: usize = 64;

/// Suspend operation types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendOp {
    /// Waiting for data to be readable
    Read,
    /// Waiting for space to write
    Write,
    /// Waiting for select/poll
    Select,
    /// Waiting for file lock
    Lock,
    /// Waiting for directory entry
    Getdents,
    /// Waiting for device I/O
    DevIo,
    /// Waiting for socket operation
    Socket,
    /// Waiting for pipe
    Pipe,
}

/// Suspend entry for a process
#[derive(Debug)]
pub struct SuspendEntry {
    /// Process endpoint
    pub proc: u32,
    /// Process PID
    pub pid: u32,
    /// Vnode being waited on
    pub vnode: u16,
    /// File descriptor (for fd-based operations)
    pub fd: usize,
    /// Type of operation
    pub op: SuspendOp,
    /// Address for copy operations
    pub address: usize,
    /// Bytes requested
    pub bytes: usize,
    /// Timestamp when suspended
    pub suspend_time: u64,
    /// Next entry in chain
    pub next: Option<usize>,
}

impl SuspendEntry {
    /// Create a new suspend entry
    pub fn new(proc: u32, pid: u32, vnode: u16, fd: usize, op: SuspendOp) -> Self {
        Self {
            proc,
            pid,
            vnode,
            fd,
            op,
            address: 0,
            bytes: 0,
            suspend_time: 0,
            next: None,
        }
    }
}

/// Suspend table
pub struct SuspendTable {
    /// Suspend entries
    entries: Mutex<Vec<Option<SuspendEntry>>>,
    /// Head of wait queue
    head: Mutex<Option<usize>>,
    /// Free list
    free_list: Mutex<Option<usize>>,
}

impl SuspendTable {
    /// Create a new suspend table
    pub fn new() -> Self {
        let mut entries = Vec::new();
        for _ in 0..MAX_SUSPENDED {
            let _ = entries.push(None);
        }

        Self {
            entries: Mutex::new(entries),
            head: Mutex::new(None),
            free_list: Mutex::new(None),
        }
    }

    /// Initialize the suspend table
    pub fn init(&self) {
        // Build free list
        let mut free_list = self.free_list.lock();
        for i in 0..MAX_SUSPENDED {
            *free_list = Some(i);
        }
        drop(free_list);

        common::info!("vfs: suspend table initialized (max_suspended={})", MAX_SUSPENDED);
    }

    /// Allocate a new suspend entry
    fn alloc(&self) -> Option<usize> {
        let mut free = self.free_list.lock();
        if let Some(idx) = *free {
            // Remove from free list
            let entries = self.entries.lock();
            if let Some(ref entry) = entries[idx] {
                *free = entry.next;
            } else {
                *free = None;
            }
            Some(idx)
        } else {
            None
        }
    }

    /// Free a suspend entry
    fn free(&self, idx: usize) {
        if idx >= MAX_SUSPENDED {
            return;
        }
        
        let mut free = self.free_list.lock();
        let mut entries = self.entries.lock();
        
        // Clear the entry
        entries[idx] = None;
        
        // Add to free list
        entries[idx] = Some(SuspendEntry::new(0, 0, 0, 0, SuspendOp::Read));
        if let Some(ref mut entry) = entries[idx] {
            entry.next = *free;
        }
        *free = Some(idx);
    }

    /// Add a process to the wait queue
    pub fn suspend(&self, proc: u32, pid: u32, vnode: u16, fd: usize, op: SuspendOp) -> Result<usize, Error> {
        let idx = self.alloc().ok_or(Error::NoMem)?;
        
        let mut entry = SuspendEntry::new(proc, pid, vnode, fd, op);
        entry.suspend_time = 0; // Would use actual timestamp in real impl
        
        let mut entries = self.entries.lock();
        entries[idx] = Some(entry);
        
        // Add to head of queue
        let mut head = self.head.lock();
        if let Some(ref mut e) = entries[idx] {
            e.next = *head;
        }
        *head = Some(idx);
        
        common::debug!("vfs: process {} suspended for {:?} on vnode {}", pid, op, vnode);
        Ok(idx)
    }

    /// Wake up a specific process
    pub fn resume(&self, proc: u32) -> Result<(), Error> {
        let mut head = self.head.lock();
        let mut prev: Option<usize> = None;
        let mut curr = *head;
        
        while let Some(idx) = curr {
            let entries = self.entries.lock();
            if let Some(ref entry) = entries[idx] {
                if entry.proc == proc {
                    // Found the entry
                    let mut entries = self.entries.lock();
                    let next = if let Some(ref e) = entries[idx] {
                        e.next
                    } else {
                        None
                    };
                    
                    // Remove from list
                    if let Some(p) = prev {
                        if let Some(ref mut e) = entries[p] {
                            e.next = next;
                        }
                    } else {
                        *head = next;
                    }
                    
                    // Free the entry
                    drop(entries);
                    self.free(idx);
                    
                    common::debug!("vfs: process {} resumed", proc);
                    return Ok(());
                }
                
                prev = Some(idx);
                curr = entries[idx].as_ref().map(|e| e.next).flatten();
            } else {
                break;
            }
        }
        
        Err(Error::Srch) // Process not found
    }

    /// Resume all processes waiting on a vnode
    pub fn resume_vnode(&self, vnode: u16) -> usize {
        let mut count = 0;
        let mut head = self.head.lock();
        let mut prev: Option<usize> = None;
        let mut curr = *head;
        
        while let Some(idx) = curr {
            let mut entries = self.entries.lock();
            if let Some(ref entry) = entries[idx] {
                if entry.vnode == vnode {
                    // Found entry waiting on this vnode
                    let next = entry.next;
                    
                    // Remove from list
                    if let Some(p) = prev {
                        if let Some(ref mut e) = entries[p] {
                            e.next = next;
                        }
                    } else {
                        *head = next;
                    }
                    
                    // Free and count
                    drop(entries);
                    self.free(idx);
                    count += 1;
                    
                    curr = next;
                    // Don't update prev since we removed current
                    continue;
                }
                
                prev = Some(idx);
                curr = entry.next;
            } else {
                break;
            }
        }
        
        if count > 0 {
            common::debug!("vfs: resumed {} processes waiting on vnode {}", count, vnode);
        }
        count
    }

    /// Resume all processes waiting on a file descriptor
    pub fn resume_fd(&self, fd: usize) -> usize {
        let mut count = 0;
        let mut head = self.head.lock();
        let mut prev: Option<usize> = None;
        let mut curr = *head;
        
        while let Some(idx) = curr {
            let mut entries = self.entries.lock();
            if let Some(ref entry) = entries[idx] {
                if entry.fd == fd {
                    let next = entry.next;
                    
                    // Remove from list
                    if let Some(p) = prev {
                        if let Some(ref mut e) = entries[p] {
                            e.next = next;
                        }
                    } else {
                        *head = next;
                    }
                    
                    drop(entries);
                    self.free(idx);
                    count += 1;
                    
                    curr = next;
                    continue;
                }
                
                prev = Some(idx);
                curr = entry.next;
            } else {
                break;
            }
        }
        
        count
    }

    /// Resume all processes
    pub fn resume_all(&self) -> usize {
        let mut head = self.head.lock();
        let mut count = 0;
        
        while let Some(idx) = *head {
            let entries = self.entries.lock();
            let next = entries[idx].as_ref().map(|e| e.next).flatten();
            drop(entries);
            self.free(idx);
            *head = next;
            count += 1;
        }
        
        common::info!("vfs: resumed all {} suspended processes", count);
        count
    }

    /// Get the number of suspended processes
    pub fn count(&self) -> usize {
        let entries = self.entries.lock();
        entries.iter().filter(|e| e.is_some()).count()
    }

    /// Check if any process is suspended on a vnode
    pub fn has_waiter(&self, vnode: u16) -> bool {
        let head = self.head.lock();
        let entries = self.entries.lock();
        let mut curr = *head;
        
        while let Some(idx) = curr {
            if let Some(ref entry) = entries[idx] {
                if entry.vnode == vnode {
                    return true;
                }
                curr = entry.next;
            } else {
                break;
            }
        }
        
        false
    }

    /// Get all suspended entries for a vnode
    pub fn get_waiters(&self, vnode: u16) -> Vec<u32> {
        let mut result = Vec::new();
        let head = self.head.lock();
        let entries = self.entries.lock();
        let mut curr = *head;
        
        while let Some(idx) = curr {
            if let Some(ref entry) = entries[idx] {
                if entry.vnode == vnode {
                    let _ = result.push(entry.proc);
                }
                curr = entry.next;
            } else {
                break;
            }
        }
        
        result
    }
}

impl Default for SuspendTable {
    fn default() -> Self {
        Self::new()
    }
}

// Global suspend table.
//
// Built lazily: the entry list is a `heapless` vector, whose destructor cannot
// run in a `const` context.
static SUSPEND_TABLE: Lazy<SuspendTable> = Lazy::new(SuspendTable::new);

/// Initialize the global suspend table
pub fn init() {
    SUSPEND_TABLE.init();
}

/// Suspend a process
pub fn suspend(proc: u32, pid: u32, vnode: u16, fd: usize, op: SuspendOp) -> Result<usize, Error> {
    SUSPEND_TABLE.suspend(proc, pid, vnode, fd, op)
}

/// Resume a specific process
pub fn resume(proc: u32) -> Result<(), Error> {
    SUSPEND_TABLE.resume(proc)
}

/// Resume all processes waiting on a vnode
pub fn resume_vnode(vnode: u16) -> usize {
    SUSPEND_TABLE.resume_vnode(vnode)
}

/// Resume all processes waiting on a file descriptor
pub fn resume_fd(fd: usize) -> usize {
    SUSPEND_TABLE.resume_fd(fd)
}

/// Resume all suspended processes
pub fn resume_all() -> usize {
    SUSPEND_TABLE.resume_all()
}

/// Get the number of suspended processes
pub fn count() -> usize {
    SUSPEND_TABLE.count()
}

/// Check if any process is waiting on a vnode
pub fn has_waiter(vnode: u16) -> bool {
    SUSPEND_TABLE.has_waiter(vnode)
}
