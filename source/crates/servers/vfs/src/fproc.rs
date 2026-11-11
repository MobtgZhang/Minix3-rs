//! Process table (fproc) implementation for VFS.
//!
//! This module implements the process table used by VFS to track information
//! about processes that have open files. It mirrors the fproc structure in
//! Minix3's VFS server.

use spin::Mutex;
use common::error::Error;

/// Maximum number of processes supported
pub const NR_PROCS: usize = 64;

/// Maximum number of supplementary groups
pub const NGROUPS_MAX: usize = 32;

/// Maximum path length for cwd
pub const PATH_MAX: usize = 256;

/// Process flags (matching Minix3)
pub const FP_NOCHECK: u32 = 0x01;       // Skip permission checks
pub const FP_SRV: u32 = 0x02;           // System service process
pub const FP_EXITING: u32 = 0x04;       // Process is exiting
pub const FP_DONTUSE: u32 = 0x08;      // Slot not in use
pub const FP_SUSPENDED: u32 = 0x10;     // Process is suspended
pub const FP_LOCKED: u32 = 0x20;        // Process has locked files

/// File descriptor table entry
#[derive(Debug, Clone, Copy, Default)]
pub struct FdEntry {
    /// File descriptor number
    pub fd: u16,
    /// Vnode index
    pub vnode_idx: u16,
    /// File offset (low 32 bits)
    pub offset_low: u32,
    /// File offset (high 32 bits)
    pub offset_high: u32,
    /// File mode/flags
    pub mode: u32,
    /// Reference count
    pub refcount: u16,
}

impl FdEntry {
    /// A free table slot. `const` so that fd tables can be built statically;
    /// `Default` alone cannot be used in a `const` item.
    pub const fn empty() -> Self {
        Self {
            fd: 0,
            vnode_idx: 0,
            offset_low: 0,
            offset_high: 0,
            mode: 0,
            refcount: 0,
        }
    }

    /// Create a new fd entry
    pub const fn new(fd: u16, vnode_idx: u16) -> Self {
        Self {
            fd,
            vnode_idx,
            offset_low: 0,
            offset_high: 0,
            mode: 0,
            refcount: 1,
        }
    }

    /// Get the full 64-bit offset
    pub fn offset(&self) -> u64 {
        ((self.offset_high as u64) << 32) | (self.offset_low as u64)
    }

    /// Set the full 64-bit offset
    pub fn set_offset(&mut self, off: u64) {
        self.offset_low = (off & 0xFFFFFFFF) as u32;
        self.offset_high = (off >> 32) as u32;
    }
}

impl FdEntry {
    /// Check if fd entry is in use
    pub fn is_used(&self) -> bool {
        self.refcount > 0 && self.vnode_idx != u16::MAX
    }
}

/// File descriptor table for a process
#[derive(Debug, Default)]
pub struct FdTable {
    /// File descriptors (indexed by fd number)
    entries: [FdEntry; 16],
    /// Number of open file descriptors
    pub count: u16,
}

impl FdTable {
    /// Create a new empty fd table
    pub const fn new() -> Self {
        Self {
            entries: [const { FdEntry::empty() }; 16],
            count: 0,
        }
    }

    /// Allocate a file descriptor for a vnode
    pub fn alloc_fd(&mut self, vnode_idx: u16) -> Option<usize> {
        for fd in 0..16 {
            if self.entries[fd].refcount == 0 {
                self.entries[fd] = FdEntry::new(fd as u16, vnode_idx);
                self.count += 1;
                return Some(fd);
            }
        }
        None
    }

    /// Free a file descriptor
    pub fn free_fd(&mut self, fd: usize) -> bool {
        if fd < 16 && self.entries[fd].refcount > 0 {
            self.entries[fd].refcount = 0;
            self.entries[fd].vnode_idx = u16::MAX;
            self.count -= 1;
            return true;
        }
        false
    }

    /// Get an fd entry
    pub fn get(&self, fd: usize) -> Option<&FdEntry> {
        if fd < 16 && self.entries[fd].refcount > 0 {
            Some(&self.entries[fd])
        } else {
            None
        }
    }

    /// Get a mutable fd entry
    pub fn get_mut(&mut self, fd: usize) -> Option<&mut FdEntry> {
        if fd < 16 && self.entries[fd].refcount > 0 {
            Some(&mut self.entries[fd])
        } else {
            None
        }
    }

    /// Check if fd is valid
    pub fn is_valid(&self, fd: usize) -> bool {
        fd < 16 && self.entries[fd].refcount > 0
    }

    /// Increment reference count
    pub fn dup(&mut self, fd: usize) -> Option<usize> {
        if fd < 16 && self.entries[fd].refcount > 0 {
            // Find a new fd for the dup
            for new_fd in 0..16 {
                if self.entries[new_fd].refcount == 0 {
                    self.entries[new_fd] = self.entries[fd];
                    self.entries[new_fd].fd = new_fd as u16;
                    self.entries[new_fd].refcount = 1;
                    self.count += 1;
                    return Some(new_fd);
                }
            }
        }
        None
    }
}

/// Process credentials
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessCreds {
    /// Real user ID
    pub ruid: u16,
    /// Effective user ID
    pub euid: u16,
    /// Real group ID
    pub rgid: u16,
    /// Effective group ID
    pub egid: u16,
    /// Supplementary group IDs
    pub groups: [u16; NGROUPS_MAX],
    /// Number of supplementary groups
    pub ngroups: u8,
}

impl ProcessCreds {
    /// Create default root credentials
    pub const fn root() -> Self {
        Self {
            ruid: 0,
            euid: 0,
            rgid: 0,
            egid: 0,
            groups: [0; NGROUPS_MAX],
            ngroups: 0,
        }
    }

    /// Check if this process has root privileges
    pub fn is_root(&self) -> bool {
        self.euid == 0
    }

    /// Check if this process owns a file
    pub fn owns(&self, file_uid: u16) -> bool {
        self.euid == file_uid || self.is_root()
    }
}

/// Process table entry (fproc)
#[derive(Debug)]
pub struct Fproc {
    /// Process endpoint (unique identifier)
    pub fp_endpoint: u32,
    /// Process ID
    pub fp_pid: u32,
    /// Parent process endpoint
    pub fp_pproc: u32,
    /// Process group ID
    pub fp_pgrp: u32,
    /// Session leader endpoint
    pub fp_sess_leader: u32,
    
    /// User credentials
    pub fp_creds: ProcessCreds,
    
    /// Umask for file creation
    pub fp_umask: u16,
    
    /// Current working directory vnode index
    pub fp_cwd: u32,
    /// Current working directory path
    pub fp_cwd_path: [u8; PATH_MAX],
    
    /// File descriptor table
    pub fp_fd: FdTable,
    
    /// Root directory vnode index (for chroot)
    pub fp_root: u32,
    
    /// Process flags
    pub fp_flags: u32,
    
    /// Signal handling
    pub fp_sig_pending: u32,
    pub fp_sig_default: [u32; 32],
    
    /// Exit status
    pub fp_exit_status: i32,
    
    /// Whether this slot is in use
    pub fp_slot_used: bool,
}

impl Fproc {
    /// Create a new process entry
    pub const fn new() -> Self {
        Self {
            fp_endpoint: 0,
            fp_pid: 0,
            fp_pproc: 0,
            fp_pgrp: 0,
            fp_sess_leader: 0,
            fp_creds: ProcessCreds::root(),
            fp_umask: 0o022,
            fp_cwd: 0,
            fp_cwd_path: [0; PATH_MAX],
            fp_fd: FdTable::new(),
            fp_root: 0,
            fp_flags: 0,
            fp_sig_pending: 0,
            fp_sig_default: [0; 32],
            fp_exit_status: 0,
            fp_slot_used: false,
        }
    }

    /// Initialize for a new process
    pub fn init(&mut self, endpoint: u32, pid: u32, parent: u32) {
        self.fp_endpoint = endpoint;
        self.fp_pid = pid;
        self.fp_pproc = parent;
        self.fp_flags = 0;
        self.fp_slot_used = true;
    }

    /// Set the real UID
    pub fn set_ruid(&mut self, uid: u16) {
        self.fp_creds.ruid = uid;
    }

    /// Set the effective UID
    pub fn set_euid(&mut self, uid: u16) {
        self.fp_creds.euid = uid;
    }

    /// Set the real GID
    pub fn set_rgid(&mut self, gid: u16) {
        self.fp_creds.rgid = gid;
    }

    /// Set the effective GID
    pub fn set_egid(&mut self, gid: u16) {
        self.fp_creds.egid = gid;
    }

    /// Set the umask
    pub fn set_umask(&mut self, mask: u16) {
        self.fp_umask = mask & 0o777;
    }

    /// Get the umask
    pub fn get_umask(&self) -> u16 {
        self.fp_umask
    }

    /// Set the current working directory
    pub fn set_cwd(&mut self, vnode_idx: u32, path: &[u8]) {
        self.fp_cwd = vnode_idx;
        let len = path.len().min(PATH_MAX - 1);
        self.fp_cwd_path[..len].copy_from_slice(&path[..len]);
        self.fp_cwd_path[len] = 0;
    }

    /// Get the current working directory vnode index
    pub fn get_cwd(&self) -> u32 {
        self.fp_cwd
    }

    /// Set the root directory
    pub fn set_root(&mut self, vnode_idx: u32) {
        self.fp_root = vnode_idx;
    }

    /// Get the root directory vnode index
    pub fn get_root(&self) -> u32 {
        self.fp_root
    }

    /// Check if a flag is set
    pub fn has_flag(&self, flag: u32) -> bool {
        (self.fp_flags & flag) != 0
    }

    /// Set a flag
    pub fn set_flag(&mut self, flag: u32) {
        self.fp_flags |= flag;
    }

    /// Clear a flag
    pub fn clear_flag(&mut self, flag: u32) {
        self.fp_flags &= !flag;
    }

    /// Mark process as exiting
    pub fn mark_exiting(&mut self) {
        self.set_flag(FP_EXITING);
    }

    /// Check if process is exiting
    pub fn is_exiting(&self) -> bool {
        self.has_flag(FP_EXITING)
    }

    /// Clean up process resources
    pub fn cleanup(&mut self) {
        self.fp_fd = FdTable::new();
        self.fp_slot_used = false;
        self.fp_flags = 0;
        self.fp_endpoint = 0;
        self.fp_pid = 0;
    }
}

impl Default for Fproc {
    fn default() -> Self {
        Self::new()
    }
}

/// Process table
pub struct FprocTable {
    /// Array of process entries
    entries: Mutex<[Fproc; NR_PROCS]>,
}

impl FprocTable {
    /// Create a new process table
    pub const fn new() -> Self {
        Self {
            entries: Mutex::new([const { Fproc::new() }; NR_PROCS]),
        }
    }

    /// Initialize the process table
    pub fn init(&self) {
        common::info!("vfs: process table initialized (max_procs={})", NR_PROCS);
    }

    /// Allocate a new process slot
    pub fn alloc(&self, endpoint: u32, pid: u32, parent: u32) -> Option<usize> {
        let mut table = self.entries.lock();
        for (i, proc) in table.iter_mut().enumerate() {
            if !proc.fp_slot_used {
                proc.init(endpoint, pid, parent);
                return Some(i);
            }
        }
        None
    }

    /// Free a process slot
    pub fn free(&self, slot: usize) {
        if slot < NR_PROCS {
            let mut table = self.entries.lock();
            table[slot].cleanup();
        }
    }

    /// Get a process by slot
    pub fn get(&self, slot: usize) -> Option<&'static Fproc> {
        if slot < NR_PROCS {
            let table = self.entries.lock();
            if table[slot].fp_slot_used {
                // Safety: we hold the lock, so no one can modify this entry
                unsafe {
                    return Some(&*(table.as_ptr().add(slot) as *const Fproc));
                }
            }
        }
        None
    }

    /// Get a mutable process by slot
    pub fn get_mut(&self, slot: usize) -> Option<&'static mut Fproc> {
        if slot < NR_PROCS {
            let mut table = self.entries.lock();
            if table[slot].fp_slot_used {
                // Safety: we hold the lock, so no one can modify this entry
                unsafe {
                    return Some(&mut *(table.as_mut_ptr().add(slot) as *mut Fproc));
                }
            }
        }
        None
    }

    /// Find a process by endpoint
    pub fn find_by_endpoint(&self, endpoint: u32) -> Option<usize> {
        let table = self.entries.lock();
        for (i, proc) in table.iter().enumerate() {
            if proc.fp_slot_used && proc.fp_endpoint == endpoint {
                return Some(i);
            }
        }
        None
    }

    /// Find a process by PID
    pub fn find_by_pid(&self, pid: u32) -> Option<usize> {
        let table = self.entries.lock();
        for (i, proc) in table.iter().enumerate() {
            if proc.fp_slot_used && proc.fp_pid == pid {
                return Some(i);
            }
        }
        None
    }

    /// Get the number of active processes
    pub fn active_count(&self) -> usize {
        let table = self.entries.lock();
        table.iter().filter(|p| p.fp_slot_used).count()
    }
}

impl Default for FprocTable {
    fn default() -> Self {
        Self::new()
    }
}

// Global process table
static FPROC_TABLE: FprocTable = FprocTable::new();

/// Initialize the global process table
pub fn init() {
    FPROC_TABLE.init();
}

/// Get the global process table
pub fn table() -> &'static FprocTable {
    &FPROC_TABLE
}

/// Allocate a new process slot
pub fn alloc(endpoint: u32, pid: u32, parent: u32) -> Option<usize> {
    FPROC_TABLE.alloc(endpoint, pid, parent)
}

/// Free a process slot
pub fn free(slot: usize) {
    FPROC_TABLE.free(slot)
}

/// Get a process by slot
pub fn get(slot: usize) -> Option<&'static Fproc> {
    FPROC_TABLE.get(slot)
}

/// Get a mutable process by slot
pub fn get_mut(slot: usize) -> Option<&'static mut Fproc> {
    FPROC_TABLE.get_mut(slot)
}

/// Find a process by endpoint
pub fn find_by_endpoint(endpoint: u32) -> Option<usize> {
    FPROC_TABLE.find_by_endpoint(endpoint)
}

/// Find a process by PID
pub fn find_by_pid(pid: u32) -> Option<usize> {
    FPROC_TABLE.find_by_pid(pid)
}
