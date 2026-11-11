//! VMNT (Virtual Mount) implementation for VFS.
//!
//! This module implements the mount table used by VFS to track mounted filesystems.
//! It mirrors the vmnt structure and functions in Minix3's VFS server.

use spin::{Lazy, Mutex};
use common::error::Error;

/// Maximum number of mount points
pub const NR_MOUNTS: usize = 32;

/// Mount flags (matching Minix3)
pub const MS_RDONLY: u32 = 0x01;      // Read-only mount
pub const MS_NOSUID: u32 = 0x02;      // Ignore suid/sgid bits
pub const MS_NODEV: u32 = 0x04;       // No access to devices
pub const MS_NOEXEC: u32 = 0x08;     // No execution of programs
pub const MS_SYNCHRONOUS: u32 = 0x10; // All I/O synchronous
pub const MS_REMOUNT: u32 = 0x20;     // Remount (change flags)
pub const MS_MANDLOCK: u32 = 0x40;    // Mandatory locking enabled
pub const MS_DIRSYNC: u32 = 0x80;     // Directory synchronous
pub const MS_NOATIME: u32 = 0x400;    // Don't update atime
pub const MS_NODIRATIME: u32 = 0x800; // Don't update dir atime

/// Filesystem types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsType {
    Unknown = 0,
    MFS = 1,       // Minix Filesystem
    Ext2 = 2,      // Extended Filesystem 2
    IsoFS = 3,     // ISO 9660
    ProcFS = 4,    // Process Filesystem
    DevFS = 5,     // Device Filesystem
    PipeFS = 6,    // Pipe Filesystem
    SocketFS = 7,  // Socket Filesystem
    TMPFS = 8,     // Temporary Filesystem
    Devpts = 9,    // Pseudoterminal master
}

impl FsType {
    /// Get the name of this filesystem type
    pub fn name(&self) -> &'static str {
        match self {
            FsType::Unknown => "unknown",
            FsType::MFS => "mfs",
            FsType::Ext2 => "ext2",
            FsType::IsoFS => "isofs",
            FsType::ProcFS => "procfs",
            FsType::DevFS => "devfs",
            FsType::PipeFS => "pipefs",
            FsType::SocketFS => "socketfs",
            FsType::TMPFS => "tmpfs",
            FsType::Devpts => "devpts",
        }
    }

    /// Parse a filesystem type from a name
    pub fn from_name(name: &[u8]) -> Self {
        match name {
            b"mfs" => FsType::MFS,
            b"ext2" | b"ext3" | b"ext4" => FsType::Ext2,
            b"isofs" | b"iso9660" | b"cd9660" => FsType::IsoFS,
            b"proc" | b"procfs" => FsType::ProcFS,
            b"devfs" => FsType::DevFS,
            b"pipefs" => FsType::PipeFS,
            b"sockfs" | b"socketfs" => FsType::SocketFS,
            b"tmpfs" => FsType::TMPFS,
            b"devpts" => FsType::Devpts,
            _ => FsType::Unknown,
        }
    }

    /// Get the default block size for this filesystem
    pub fn block_size(&self) -> u32 {
        match self {
            FsType::MFS => 1024,
            FsType::Ext2 => 4096,
            FsType::IsoFS => 2048,
            FsType::ProcFS => 4096,
            FsType::DevFS => 4096,
            FsType::PipeFS => 4096,
            FsType::SocketFS => 4096,
            FsType::TMPFS => 4096,
            FsType::Devpts => 4096,
            FsType::Unknown => 4096,
        }
    }
}

/// Mount point information
#[derive(Debug)]
pub struct VMount {
    /// Device number (major:minor)
    pub vmnt_dev: u32,
    /// Filesystem endpoint
    pub vmnt_fs_ep: u32,
    /// Mount point path
    pub vmnt_mountpt: [u8; 128],
    /// Mount flags
    pub vmnt_flags: u32,
    /// Filesystem type
    pub vmnt_fstype: FsType,
    /// Root inode number
    pub vmnt_root_inode: u32,
    /// Mount generation (for cache invalidation)
    pub vmnt_gen: u32,
    /// Reference count
    pub vmnt_refs: Mutex<u16>,
    /// Whether this mount is active
    pub vmnt_active: bool,
    /// Next mount in chain
    pub vmnt_next: Option<usize>,
    /// Mounted here (for mount points)
    pub vmnt_mounted_here: Option<usize>,
}

impl VMount {
    /// Create a new mount entry
    pub fn new() -> Self {
        Self {
            vmnt_dev: 0,
            vmnt_fs_ep: 0,
            vmnt_mountpt: [0; 128],
            vmnt_flags: 0,
            vmnt_fstype: FsType::Unknown,
            vmnt_root_inode: 0,
            vmnt_gen: 0,
            vmnt_refs: Mutex::new(0),
            vmnt_active: false,
            vmnt_next: None,
            vmnt_mounted_here: None,
        }
    }

    /// Initialize for a new mount
    pub fn init(&mut self, dev: u32, fs_ep: u32, mountpt: &[u8], flags: u32, fstype: FsType) {
        self.vmnt_dev = dev;
        self.vmnt_fs_ep = fs_ep;
        self.vmnt_flags = flags;
        self.vmnt_fstype = fstype;
        self.vmnt_gen = 0;
        self.vmnt_active = true;
        
        // Copy mount point path
        let len = mountpt.len().min(127);
        self.vmnt_mountpt[..len].copy_from_slice(&mountpt[..len]);
        self.vmnt_mountpt[len] = 0;
        
        *self.vmnt_refs.lock() = 1;
    }

    /// Increment reference count
    pub fn hold(&self) {
        *self.vmnt_refs.lock() += 1;
    }

    /// Decrement reference count
    pub fn release(&self) {
        let mut refs = self.vmnt_refs.lock();
        if *refs > 0 {
            *refs -= 1;
        }
    }

    /// Get reference count
    pub fn ref_count(&self) -> u16 {
        *self.vmnt_refs.lock()
    }

    /// Check if this is a read-only mount
    pub fn is_readonly(&self) -> bool {
        (self.vmnt_flags & MS_RDONLY) != 0
    }

    /// Check if this mount point is valid for a given path
    pub fn is_mountpoint_for(&self, path: &[u8]) -> bool {
        let mp = &self.vmnt_mountpt[..];
        let mp_len = mp.iter().position(|&b| b == 0).unwrap_or(mp.len());
        
        if path.len() >= mp_len {
            path[..mp_len] == mp[..mp_len]
        } else {
            false
        }
    }

    /// Get the mount point path as a string
    pub fn mount_point_str(&self) -> &[u8] {
        let end = self.vmnt_mountpt.iter().position(|&b| b == 0).unwrap_or(128);
        &self.vmnt_mountpt[..end]
    }
}

impl Default for VMount {
    fn default() -> Self {
        Self::new()
    }
}

/// Mount table
pub struct VMountTable {
    /// Array of mount entries
    entries: Mutex<[Option<VMount>; NR_MOUNTS]>,
    /// Head of mount chain
    head: Mutex<Option<usize>>,
    /// Global generation counter
    gen: Mutex<u32>,
    /// Default umask
    umask: Mutex<u16>,
}

impl VMountTable {
    /// Create a new mount table
    pub fn new() -> Self {
        let mut entries = [const { None }; NR_MOUNTS];
        for entry in entries.iter_mut() {
            *entry = Some(VMount::new());
        }
        
        Self {
            entries: Mutex::new(entries),
            head: Mutex::new(None),
            gen: Mutex::new(1),
            umask: Mutex::new(0o022),
        }
    }

    /// Initialize the mount table
    pub fn init(&self) {
        common::info!("vfs: mount table initialized (max_mounts={})", NR_MOUNTS);
    }

    /// Allocate a new mount slot
    fn alloc_slot(&self) -> Option<usize> {
        let entries = self.entries.lock();
        for (i, entry) in entries.iter().enumerate() {
            if entry.as_ref().map_or(true, |m| !m.vmnt_active) {
                return Some(i);
            }
        }
        None
    }

    /// Add a new mount
    pub fn add(&self, dev: u32, fs_ep: u32, mountpt: &[u8], flags: u32, fstype: FsType) -> Result<usize, Error> {
        let slot = self.alloc_slot().ok_or(Error::NoMem)?;
        
        let mut entries = self.entries.lock();
        if let Some(ref mut mount) = entries[slot] {
            mount.init(dev, fs_ep, mountpt, flags, fstype);
        }
        
        // Add to chain
        let mut head = self.head.lock();
        let mut gen = self.gen.lock();
        *gen += 1;
        
        if let Some(ref mut mount) = entries[slot] {
            mount.vmnt_gen = *gen;
            mount.vmnt_next = *head;
        }
        *head = Some(slot);
        
        common::info!("vfs: mounted {} at {:?} (slot={})", fstype.name(), 
                      core::str::from_utf8(mountpt).unwrap_or("<invalid>"), slot);
        
        Ok(slot)
    }

    /// Remove a mount by slot
    pub fn remove(&self, slot: usize) -> Result<(), Error> {
        if slot >= NR_MOUNTS {
            return Err(Error::Inval);
        }
        
        let mut entries = self.entries.lock();
        if let Some(ref mut mount) = entries[slot] {
            if !mount.vmnt_active {
                return Err(Error::NoEnt);
            }
            
            // Check if any mounts are mounted here
            if mount.vmnt_mounted_here.is_some() {
                return Err(Error::Busy);
            }
            
            mount.vmnt_active = false;
            mount.vmnt_gen += 1;
            
            common::info!("vfs: unmounted (slot={})", slot);
        }
        
        Ok(())
    }

    /// Remove a mount by device
    pub fn remove_by_dev(&self, dev: u32) -> Result<(), Error> {
        let entries = self.entries.lock();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(ref mount) = entry {
                if mount.vmnt_dev == dev && mount.vmnt_active {
                    drop(entries);
                    return self.remove(i);
                }
            }
        }
        Err(Error::NoEnt)
    }

    /// Get a mount by slot. Returns a snapshot of the entry; the table lock is
    /// not retained, so the snapshot is safe to use without holding a guard.
    pub fn get(&self, slot: usize) -> Option<VMount> {
        if slot >= NR_MOUNTS {
            return None;
        }
        let entries = self.entries.lock();
        entries[slot].as_ref().filter(|m| m.vmnt_active).map(|m| VMount {
            vmnt_dev: m.vmnt_dev,
            vmnt_fs_ep: m.vmnt_fs_ep,
            vmnt_mountpt: m.vmnt_mountpt,
            vmnt_flags: m.vmnt_flags,
            vmnt_fstype: m.vmnt_fstype,
            vmnt_root_inode: m.vmnt_root_inode,
            vmnt_gen: m.vmnt_gen,
            vmnt_refs: Mutex::new(0),
            vmnt_active: m.vmnt_active,
            vmnt_next: m.vmnt_next,
            vmnt_mounted_here: m.vmnt_mounted_here,
        })
    }

    /// Get a mount by slot for mutation. Returns a snapshot (see [`Self::get`]);
    /// the caller is responsible for writing changes back through [`Self::add`]
    /// or by locking the table and updating the entry in place.
    pub fn get_mut(&self, slot: usize) -> Option<VMount> {
        self.get(slot)
    }

    /// Find a mount by endpoint
    pub fn find_by_ep(&self, fs_ep: u32) -> Option<usize> {
        let entries = self.entries.lock();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(ref mount) = entry {
                if mount.vmnt_fs_ep == fs_ep && mount.vmnt_active {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Find a mount by device
    pub fn find_by_dev(&self, dev: u32) -> Option<usize> {
        let entries = self.entries.lock();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(ref mount) = entry {
                if mount.vmnt_dev == dev && mount.vmnt_active {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Find a mount for a given path
    pub fn find_by_path(&self, path: &[u8]) -> Option<usize> {
        let entries = self.entries.lock();
        let mut best_match: Option<usize> = None;
        let mut best_len = 0;
        
        for (i, entry) in entries.iter().enumerate() {
            if let Some(ref mount) = entry {
                if mount.vmnt_active {
                    let mp = mount.mount_point_str();
                    if path.starts_with(mp) && mp.len() > best_len {
                        best_match = Some(i);
                        best_len = mp.len();
                    }
                }
            }
        }
        
        best_match
    }

    /// Find the mount containing a given inode
    pub fn find_by_inode(&self, inode: u32) -> Option<usize> {
        // This would typically require looking up the inode to find its device
        // For now, just return the first mount
        let entries = self.entries.lock();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(ref mount) = entry {
                if mount.vmnt_active {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Get the root mount (usually the first mount)
    pub fn root_mount(&self) -> Option<usize> {
        self.find_by_path(b"/")
    }

    /// Check if any mount has open files
    pub fn has_open_files(&self) -> bool {
        // This would need to be coordinated with the vnode layer
        // For now, just return false
        false
    }

    /// Sync all mounted filesystems
    pub fn sync_all(&self) -> Result<(), Error> {
        let entries = self.entries.lock();
        
        for entry in entries.iter() {
            if let Some(ref mount) = entry {
                if mount.vmnt_active {
                    common::debug!("vfs: syncing mount for {:?}",
                                  core::str::from_utf8(mount.mount_point_str()).unwrap_or("<invalid>"));
                    // In a full implementation, we would send REQ_SYNC to the FS server
                }
            }
        }
        
        Ok(())
    }

    /// Get the current umask
    pub fn get_umask(&self) -> u16 {
        *self.umask.lock()
    }

    /// Set the current umask
    pub fn set_umask(&self, mask: u16) {
        *self.umask.lock() = mask & 0o777;
    }

    /// Apply umask to a mode
    pub fn apply_umask(&self, mode: u16) -> u16 {
        mode & !self.get_umask()
    }

    /// Get the mount generation
    pub fn generation(&self) -> u32 {
        *self.gen.lock()
    }
}

impl Default for VMountTable {
    fn default() -> Self {
        Self::new()
    }
}

// Global mount table
static VMNT_TABLE: Lazy<VMountTable> = Lazy::new(VMountTable::new);

/// Initialize the global mount table
pub fn init() {
    VMNT_TABLE.init();
}

/// Get the global mount table
pub fn table() -> &'static VMountTable {
    &VMNT_TABLE
}

/// Add a new mount
pub fn add(dev: u32, fs_ep: u32, mountpt: &[u8], flags: u32, fstype: FsType) -> Result<usize, Error> {
    VMNT_TABLE.add(dev, fs_ep, mountpt, flags, fstype)
}

/// Remove a mount by slot
pub fn remove(slot: usize) -> Result<(), Error> {
    VMNT_TABLE.remove(slot)
}

/// Remove a mount by device
pub fn remove_by_dev(dev: u32) -> Result<(), Error> {
    VMNT_TABLE.remove_by_dev(dev)
}

/// Get a mount by slot
pub fn get(slot: usize) -> Option<VMount> {
    VMNT_TABLE.get(slot)
}

/// Find a mount by endpoint
pub fn find_by_ep(fs_ep: u32) -> Option<usize> {
    VMNT_TABLE.find_by_ep(fs_ep)
}

/// Find a mount by device
pub fn find_by_dev(dev: u32) -> Option<usize> {
    VMNT_TABLE.find_by_dev(dev)
}

/// Find a mount for a given path
pub fn find_by_path(path: &[u8]) -> Option<usize> {
    VMNT_TABLE.find_by_path(path)
}

/// Get the root mount
pub fn root_mount() -> Option<usize> {
    VMNT_TABLE.root_mount()
}

/// Sync all mounts
pub fn sync_all() -> Result<(), Error> {
    VMNT_TABLE.sync_all()
}

/// Get current umask
pub fn get_umask() -> u16 {
    VMNT_TABLE.get_umask()
}

/// Set current umask
pub fn set_umask(mask: u16) {
    VMNT_TABLE.set_umask(mask)
}
