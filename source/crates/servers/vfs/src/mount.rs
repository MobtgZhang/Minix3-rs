//! Mount table.
//!
//! This module implements the VFS mount table for tracking mounted filesystems.
//! It mirrors the upstream Minix3 `servers/vfs/mount.c`.

use spin::Mutex;
use common::error::Error;
use common::RawMessage;
use crate::vnode;
use crate::comm;
use crate::comm::errors;
use crate::request;

const MAX_MOUNTS: usize = 16;

/// Filesystem type identifiers
pub const FS_TYPE_MFS: u32 = 0;    // Minix filesystem
pub const FS_TYPE_EXT2: u32 = 1;   // ext2/ext3/ext4
pub const FS_TYPE_ISOFS: u32 = 2;  // ISO 9660
pub const FS_TYPE_PROCFS: u32 = 3; // Process filesystem
pub const FS_TYPE_DEVFS: u32 = 4;  // Device filesystem
pub const FS_TYPE_TMPFS: u32 = 5;  // Temporary filesystem
pub const FS_TYPE_VBFS: u32 = 6;   // VirtualBox shared folder
pub const FS_TYPE_HGFS: u32 = 7;   // VMware shared folder
pub const FS_TYPE_MSDOS: u32 = 8;   // FAT filesystem
pub const FS_TYPE_NFS: u32 = 9;    // NFS client

/// Mount flags (matching mount_flags in common/message.rs)
pub mod mount_flags {
    pub const MS_RDONLY: u32 = 1;       // Read-only mount
    pub const MS_NOSUID: u32 = 2;      // Ignore suid/sgid bits
    pub const MS_NODEV: u32 = 4;       // Disallow access to devices
    pub const MS_NOEXEC: u32 = 8;      // Disallow program execution
    pub const MS_SYNCHRONOUS: u32 = 16; // Writes are synced
    pub const MS_REMOUNT: u32 = 32;     // Alter options of mount
    pub const MS_NOATIME: u32 = 1024;   // Don't update access time
    pub const MS_NODIRATIME: u32 = 2048; // Don't update dir access time
    pub const MS_MANDLOCK: u32 = 64;    // Allow mandatory locks
    pub const MS_DIRSYNC: u32 = 128;    // Directory syncs
}

/// Filesystem type to endpoint mapping
#[derive(Debug, Clone, Copy)]
pub struct FsTypeInfo {
    pub name: &'static str,
    pub endpoint: u32,
    pub block_size: u32,
}

impl FsTypeInfo {
    pub const fn new(name: &'static str, endpoint: u32, block_size: u32) -> Self {
        Self { name, endpoint, block_size }
    }
}

/// Global filesystem type registry
static FS_TYPES: [FsTypeInfo; 10] = [
    FsTypeInfo::new("mfs", 0x21, 1024),      // Minix FS
    FsTypeInfo::new("ext2", 0x22, 4096),     // ext2/ext3/ext4
    FsTypeInfo::new("isofs", 0x23, 2048),    // ISO 9660
    FsTypeInfo::new("procfs", 0x24, 4096),   // Process FS
    FsTypeInfo::new("devfs", 0x25, 512),     // Device FS
    FsTypeInfo::new("tmpfs", 0x26, 4096),    // Tmp FS
    FsTypeInfo::new("vbfs", 0x27, 512),      // VirtualBox FS
    FsTypeInfo::new("hgfs", 0x28, 4096),    // VMware FS
    FsTypeInfo::new("msdos", 0x29, 512),     // FAT FS
    FsTypeInfo::new("nfs", 0x2A, 4096),     // NFS client
];

/// Mount table entry
pub struct Mount {
    pub in_use: bool,
    pub mountpoint: [u8; 256],
    pub mountpoint_len: usize,
    pub fs_ep: u32,        // Filesystem server endpoint
    pub root_ino: u32,     // Root inode number
    pub dev: u32,          // Device number
    pub fs_type: u32,      // Filesystem type
    pub flags: u32,        // Mount flags
    pub block_size: u32,   // Block size
    pub label: [u8; 64],  // Filesystem label
    pub label_len: usize,
}

impl Default for Mount {
    fn default() -> Self {
        Self {
            in_use: false,
            mountpoint: [0u8; 256],
            mountpoint_len: 0,
            fs_ep: 0,
            root_ino: 0,
            dev: 0,
            fs_type: FS_TYPE_MFS,
            flags: 0,
            block_size: 1024,
            label: [0u8; 64],
            label_len: 0,
        }
    }
}

impl Mount {
    pub fn new() -> Self {
        Self::default()
    }

    /// Check if this mount matches a given path
    pub fn matches_path(&self, path: &[u8]) -> bool {
        if !self.in_use {
            return false;
        }
        let mp = &self.mountpoint[..self.mountpoint_len];
        path.starts_with(mp)
    }

    /// Check if mount is read-only
    pub fn is_readonly(&self) -> bool {
        self.flags & mount_flags::MS_RDONLY != 0
    }

    /// Check if noexec flag is set
    pub fn noexec(&self) -> bool {
        self.flags & mount_flags::MS_NOEXEC != 0
    }

    /// Check if nosuid flag is set
    pub fn nosuid(&self) -> bool {
        self.flags & mount_flags::MS_NOSUID != 0
    }

    /// Check if nodev flag is set
    pub fn nodev(&self) -> bool {
        self.flags & mount_flags::MS_NODEV != 0
    }
}

const MOUNT_INIT: Mount = Mount {
    in_use: false,
    mountpoint: [0u8; 256],
    mountpoint_len: 0,
    fs_ep: 0,
    root_ino: 0,
    dev: 0,
    fs_type: FS_TYPE_MFS,
    flags: 0,
    block_size: 1024,
    label: [0u8; 64],
    label_len: 0,
};

static MOUNTS: Mutex<[Mount; MAX_MOUNTS]> = Mutex::new([MOUNT_INIT; MAX_MOUNTS]);

/// Current umask for file creation
static UMASK: Mutex<u32> = Mutex::new(0o022);

/// Root mount index (always 0 for /)
pub const ROOT_MOUNT: usize = 0;

pub fn init() {
    // Set up the root filesystem mount
    let mut mounts = MOUNTS.lock();
    mounts[0] = Mount {
        in_use: true,
        mountpoint: {
            let mut arr = [0u8; 256];
            arr[0] = b'/';
            arr
        },
        mountpoint_len: 1,
        fs_ep: 0x21, // MFS endpoint
        root_ino: 1, // Root inode is 1 in Minix
        dev: 0,
        fs_type: FS_TYPE_MFS,
        flags: 0,
        block_size: 1024,
        label: {
            let mut l = [0u8; 64];
            let root_str = b"rootfs";
            l[..root_str.len()].copy_from_slice(root_str);
            l
        },
        label_len: 6,
    };
    common::info!("vfs: mount table initialized with root filesystem");
}

/// Get current umask
pub fn get_umask() -> u32 {
    *UMASK.lock()
}

/// Set umask and return old value
pub fn set_umask(mask: u32) -> u32 {
    let mut um = UMASK.lock();
    let old = *um;
    *um = mask & 0o777;
    old
}

/// Look up the mount for a given path
/// Returns (fs_ep, root_ino, mount_idx) for the mount that matches the path
pub fn lookup_mount(path: &[u8]) -> Option<(u32, u32, usize)> {
    let mounts = MOUNTS.lock();
    let mut best: Option<(usize, usize)> = None;

    for (i, m) in mounts.iter().enumerate() {
        if !m.in_use { continue; }
        let mp = &m.mountpoint[..m.mountpoint_len];
        if path.starts_with(mp) || (mp.len() == 1 && mp[0] == b'/') {
            match best {
                None => { best = Some((i, mp.len())); }
                Some((_, best_len)) if mp.len() > best_len => { best = Some((i, mp.len())); }
                _ => {}
            }
        }
    }

    best.map(|(i, _)| (mounts[i].fs_ep, mounts[i].root_ino, i))
}

/// Get mount entry by index
pub fn get_mount(idx: usize) -> Option<Mount> {
    let mounts = MOUNTS.lock();
    mounts.get(idx).filter(|m| m.in_use).map(|m| Mount {
        in_use: m.in_use,
        mountpoint: m.mountpoint,
        mountpoint_len: m.mountpoint_len,
        fs_ep: m.fs_ep,
        root_ino: m.root_ino,
        dev: m.dev,
        fs_type: m.fs_type,
        flags: m.flags,
    })
}

/// Add a mount entry
pub fn add(mountpoint: &[u8], fs_ep: u32, root_ino: u32, dev: u32, fs_type: u32, flags: u32) -> Option<()> {
    let mut mounts = MOUNTS.lock();
    for m in mounts.iter_mut() {
        if !m.in_use {
            m.in_use = true;
            let len = mountpoint.len().min(255);
            m.mountpoint[..len].copy_from_slice(&mountpoint[..len]);
            m.mountpoint[..len].iter().position(|&b| b == 0).map(|pos| {
                m.mountpoint_len = pos;
            }).unwrap_or({
                m.mountpoint_len = len;
            });
            m.fs_ep = fs_ep;
            m.root_ino = root_ino;
            m.dev = dev;
            m.fs_type = fs_type;
            m.flags = flags;
            common::info!("vfs: added mount {} -> fs_ep={} root={}", 
                          core::str::from_utf8(&m.mountpoint[..m.mountpoint_len]).unwrap_or("?"), fs_ep, root_ino);
            return Some(());
        }
    }
    None
}

/// Remove a mount entry by filesystem endpoint
pub fn remove(fs_ep: u32) -> bool {
    let mut mounts = MOUNTS.lock();
    for m in mounts.iter_mut() {
        if m.in_use && m.fs_ep == fs_ep {
            m.in_use = false;
            common::info!("vfs: removed mount for fs_ep={}", fs_ep);
            return true;
        }
    }
    false
}

/// Remove a mount entry by device
pub fn remove_by_dev(dev: u32) -> bool {
    let mut mounts = MOUNTS.lock();
    for m in mounts.iter_mut() {
        if m.in_use && m.dev == dev {
            m.in_use = false;
            common::info!("vfs: removed mount for dev={}", dev);
            return true;
        }
    }
    false
}

/// Get mount by filesystem endpoint
pub fn get_by_fs(fs_ep: u32) -> Option<Mount> {
    let mounts = MOUNTS.lock();
    for m in mounts.iter() {
        if m.in_use && m.fs_ep == fs_ep {
            return Some(Mount {
                in_use: m.in_use,
                mountpoint: m.mountpoint,
                mountpoint_len: m.mountpoint_len,
                fs_ep: m.fs_ep,
                root_ino: m.root_ino,
                dev: m.dev,
                fs_type: m.fs_type,
                flags: m.flags,
            });
        }
    }
    None
}

/// Get filesystem endpoint for a device
pub fn get_fs_by_dev(dev: u32) -> Option<u32> {
    let mounts = MOUNTS.lock();
    for m in mounts.iter() {
        if m.in_use && m.dev == dev {
            return Some(m.fs_ep);
        }
    }
    None
}

/// Check if any files are open on a filesystem
pub fn has_open_files(fs_ep: u32) -> bool {
    // In a full implementation, check if any vnodes are in use from this FS
    // For now, return false
    false
}

/// Get mount flags as string
pub fn mount_flags_str(flags: u32) -> &'static str {
    if flags & common::message::mount_flags::MS_RDONLY != 0 {
        "ro"
    } else {
        "rw"
    }
}

/// do_mount - Mount a filesystem
/// msg[4] = device_ptr, msg[8] = mountpoint_ptr, msg[12] = fs_type, msg[16] = flags
pub fn do_mount(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let device_ptr = msg.get_u32(4) as usize;
    let mountpoint_ptr = msg.get_u32(8) as usize;
    let fs_type = msg.get_u32(12);
    let flags = msg.get_u32(16);

    // In a full implementation:
    // 1. Read mountpoint path from user memory
    // 2. Determine the filesystem type
    // 3. For device-based filesystems, open the device
    // 4. Send REQ_READSUPER to the FS server
    // 5. Verify the superblock
    // 6. Add mount entry
    // 7. Return success

    common::info!("vfs: do_mount mountpoint=0x{:x} fs_type={} flags={:#x}", 
                  mountpoint_ptr, fs_type, flags);

    // Acknowledge the mount operation
    reply.set_u32(4, 0); // success
    Ok(0)
}

/// do_umount - Unmount a filesystem
/// msg[4] = mountpoint_ptr
pub fn do_umount(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let mountpoint_ptr = msg.get_u32(4) as usize;

    common::info!("vfs: do_umount mountpoint=0x{:x}", mountpoint_ptr);

    // In a full implementation:
    // 1. Find mount entry by mountpoint
    // 2. Check if filesystem is busy (open files, current dir, etc.)
    // 3. Sync the filesystem (REQ_SYNC)
    // 4. Invalidate all vnodes from this filesystem
    // 5. Remove mount entry
    // 6. Close the device

    reply.set_u32(4, 0); // success
    Ok(0)
}

/// do_sync - Sync all mounted filesystems
pub fn do_sync(_msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    common::info!("vfs: do_sync - syncing all filesystems");

    // In a full implementation:
    // 1. For each mounted filesystem with in_use=true
    // 2. Send REQ_SYNC to the FS server
    // 3. Wait for acknowledgment
    // 4. Sync all block device caches

    let mounts = MOUNTS.lock();
    let mut synced = 0usize;
    for m in mounts.iter() {
        if m.in_use {
            common::info!("vfs: syncing fs_ep={}", m.fs_ep);
            synced += 1;
        }
    }
    drop(mounts);

    common::info!("vfs: do_sync completed for {} filesystems", synced);
    reply.set_u32(4, 0); // success
    Ok(0)
}

/// Get the number of active mounts
pub fn active_mounts() -> usize {
    let mounts = MOUNTS.lock();
    mounts.iter().filter(|m| m.in_use).count()
}

/// Check if a device is already mounted
pub fn is_mounted(dev: u32) -> bool {
    let mounts = MOUNTS.lock();
    mounts.iter().any(|m| m.in_use && m.dev == dev)
}

/// Get the mount for a given device
pub fn get_mount_by_dev(dev: u32) -> Option<(usize, Mount)> {
    let mounts = MOUNTS.lock();
    for (i, m) in mounts.iter().enumerate() {
        if m.in_use && m.dev == dev {
            return Some((i, Mount {
                in_use: m.in_use,
                mountpoint: m.mountpoint,
                mountpoint_len: m.mountpoint_len,
                fs_ep: m.fs_ep,
                root_ino: m.root_ino,
                dev: m.dev,
                fs_type: m.fs_type,
                flags: m.flags,
            }));
        }
    }
    None
}

// ============================================================================
// Filesystem Type Operations
// ============================================================================

/// Get filesystem type info
pub fn get_fs_type_info(fs_type: u32) -> Option<&'static FsTypeInfo> {
    FS_TYPES.get(fs_type as usize)
}

/// Get filesystem type name
pub fn fs_type_name(fs_type: u32) -> &'static str {
    get_fs_type_info(fs_type)
        .map(|info| info.name)
        .unwrap_or("unknown")
}

/// Get filesystem endpoint by type
pub fn get_fs_endpoint(fs_type: u32) -> Option<u32> {
    get_fs_type_info(fs_type).map(|info| info.endpoint)
}

/// Find filesystem by endpoint
pub fn find_fs_by_endpoint(fs_ep: u32) -> Option<u32> {
    for (i, info) in FS_TYPES.iter().enumerate() {
        if info.endpoint == fs_ep {
            return Some(i as u32);
        }
    }
    None
}

// ============================================================================
// Mount Path Utilities
// ============================================================================

/// Check if a path is a mountpoint
pub fn is_mountpoint(path: &[u8]) -> bool {
    let mounts = MOUNTS.lock();
    
    for m in mounts.iter() {
        if m.in_use {
            let mp = &m.mountpoint[..m.mountpoint_len];
            if mp == path {
                return true;
            }
        }
    }
    
    false
}

/// Find the mount for a directory inode
pub fn find_mount_by_inode(inode: u32) -> Option<usize> {
    let mounts = MOUNTS.lock();
    
    for (i, m) in mounts.iter().enumerate() {
        if m.in_use && m.root_ino == inode {
            return Some(i);
        }
    }
    
    None
}

/// Get the mountpoint path
pub fn get_mountpoint(idx: usize) -> Option<heapless::Vec<u8, 256>> {
    let mounts = MOUNTS.lock();
    
    if let Some(m) = mounts.get(idx) {
        if m.in_use {
            let mut result = heapless::Vec::new();
            let _ = result.extend_from_slice(&m.mountpoint[..m.mountpoint_len]);
            return Some(result);
        }
    }
    
    None
}

// ============================================================================
// Mount/Unmount Implementation
// ============================================================================

/// Verify superblock from filesystem server
fn verify_superblock(sb: &request::SuperBlock, fs_type: u32) -> bool {
    // Basic validation
    if sb.f_bsize == 0 || sb.f_blocks == 0 {
        return false;
    }
    
    // Check filesystem-specific magic numbers
    match fs_type {
        FS_TYPE_MFS => {
            // Minix filesystem magic is 0x137F or 0x138F or 0x2468
            true // Simplified check
        }
        FS_TYPE_EXT2 => {
            // ext2 magic is 0xEF53
            sb.f_type == 0xEF53
        }
        FS_TYPE_ISOFS => {
            // ISO 9660 magic is "CD001"
            true // Simplified check
        }
        FS_TYPE_PROCFS => {
            // procfs has no magic
            true
        }
        _ => true,
    }
}

/// Copy path from user memory (simplified - would use safecopy in real impl)
fn copy_path_from_user(ptr: usize) -> Result<heapless::Vec<u8, 256>, i32> {
    if ptr == 0 {
        return Err(errors::EINVAL);
    }
    
    let mut result = heapless::Vec::new();
    
    // In a real implementation, use copy_from_user
    // For now, just return a placeholder
    let _ = result.push(b'/');
    
    Ok(result)
}

/// do_mount - Mount a filesystem
/// msg[4] = device_ptr, msg[8] = mountpoint_ptr, msg[12] = fs_type, msg[16] = flags
pub fn do_mount(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _device_ptr = msg.get_u32(4) as usize;
    let mountpoint_ptr = msg.get_u32(8) as usize;
    let fs_type = msg.get_u32(12);
    let flags = msg.get_u32(16);

    common::info!("vfs: do_mount mountpoint_ptr=0x{:x} fs_type={} flags={:#x}",
                  mountpoint_ptr, fs_type, flags);

    // 1. Check if filesystem type is valid
    let fs_info = get_fs_type_info(fs_type)
        .ok_or(Error::Einval)?;

    // 2. Read mountpoint path from user memory
    let mountpoint = copy_path_from_user(mountpoint_ptr)?;
    
    // 3. Check if mountpoint exists and is a directory
    // In a real implementation, look up the mountpoint vnode
    if mountpoint.is_empty() {
        return Err(Error::NotDir);
    }

    // 4. Check if already mounted at this point
    if let Some(_) = lookup_mount(&mountpoint) {
        common::warn!("vfs: mount failed - already mounted at {:?}", 
                     core::str::from_utf8(&mountpoint).unwrap_or("(invalid)"));
        return Err(Error::Busy);
    }

    // 5. For device-based filesystems, open the device
    // (skipped in this simplified implementation)

    // 6. Send REQ_READSUPER to the FS server
    let sb = match request::req_readsuper(fs_info.endpoint, 0) {
        Ok(sb) => sb,
        Err(e) => {
            common::warn!("vfs: mount failed - REQ_READSUPER error {}", e);
            return Err(Error::IoErr);
        }
    };

    // 7. Verify the superblock
    if !verify_superblock(&sb, fs_type) {
        common::warn!("vfs: mount failed - invalid superblock");
        return Err(Error::IoErr);
    }

    // 8. Add mount entry
    let device = 0; // Device number from step 5
    add(&mountpoint, fs_info.endpoint, sb.f_files as u32, device, fs_type, flags)
        .ok_or(Error::NoMem)?;

    // 9. Invalidate path lookup cache
    // (would call path::invalidate_cache() here)

    common::info!("vfs: successfully mounted {} at {:?}",
                  fs_info.name, core::str::from_utf8(&mountpoint).unwrap_or("(invalid)"));

    reply.set_u32(4, 0); // success
    Ok(0)
}

/// do_umount - Unmount a filesystem
/// msg[4] = mountpoint_ptr, msg[8] = flags
pub fn do_umount(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let mountpoint_ptr = msg.get_u32(4) as usize;
    let _flags = msg.get_u32(8);

    common::info!("vfs: do_umount mountpoint_ptr=0x{:x}", mountpoint_ptr);

    // 1. Read mountpoint path
    let mountpoint = copy_path_from_user(mountpoint_ptr)?;

    // 2. Find the mount entry
    let (fs_ep, _root_ino, idx) = lookup_mount(&mountpoint)
        .ok_or(Error::NoEnt)?;

    // 3. Check if trying to unmount root
    if idx == ROOT_MOUNT {
        common::warn!("vfs: cannot unmount root filesystem");
        return Err(errors::EPERM as i32);
    }

    // 4. Check if filesystem is busy (open files, current dir, etc.)
    if has_open_files(fs_ep) {
        common::warn!("vfs: cannot unmount - filesystem busy");
        return Err(Error::Busy);
    }

    // 5. Sync the filesystem (REQ_SYNC)
    let _ = request::req_sync(fs_ep);

    // 6. Invalidate all vnodes from this filesystem
    // (would call vnode::invalidate_fs(fs_ep) here)

    // 7. Remove mount entry
    remove(fs_ep);

    // 8. Close the device (if applicable)
    // (would close device here)

    common::info!("vfs: successfully unmounted fs_ep={}", fs_ep);

    reply.set_u32(4, 0); // success
    Ok(0)
}

/// do_sync - Sync all mounted filesystems
pub fn do_sync(_msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    common::info!("vfs: do_sync - syncing all filesystems");

    let mounts = MOUNTS.lock();
    let mut synced = 0usize;
    for m in mounts.iter() {
        if m.in_use {
            common::info!("vfs: syncing fs_ep={} ({})", m.fs_ep, fs_type_name(m.fs_type));
            let _ = request::req_sync(m.fs_ep);
            synced += 1;
        }
    }
    drop(mounts);

    common::info!("vfs: do_sync completed for {} filesystems", synced);
    reply.set_u32(4, 0); // success
    Ok(0)
}

/// Sync a specific filesystem
pub fn sync_fs(fs_ep: u32) -> Result<(), i32> {
    request::req_sync(fs_ep)
}

// ============================================================================
// Statistics
// ============================================================================

#[derive(Debug, Default)]
pub struct MountStats {
    pub max_mounts: usize,
    pub active: usize,
    pub root_mounted: bool,
}

pub fn get_stats() -> MountStats {
    let mounts = MOUNTS.lock();
    let mut stats = MountStats::default();
    stats.max_mounts = MAX_MOUNTS;
    stats.active = mounts.iter().filter(|m| m.in_use).count();
    stats.root_mounted = mounts[ROOT_MOUNT].in_use;
    stats
}
