//! In-memory vnode cache.
//!
//! This module implements the vnode cache for the VFS layer.

use spin::Mutex;
use alloc::vec::Vec;

const NR_VNODES: usize = 128;
const VNODE_HASH_SIZE: usize = 128;

/// Vnode flags
pub const VNODE_LOCKED: u32 = 0x00000001;
pub const VNODE_MODIFIED: u32 = 0x00000002;
pub const VNODE_DELETED: u32 = 0x00000004;
pub const VNODE_MOUNTED: u32 = 0x00000008;
pub const VNODE_SYMLINK: u32 = 0x00000010;

/// Maximum symlink target length
pub const MAX_SYMLINK_TARGET: usize = 256;

/// Vnode structure
#[derive(Clone)]
pub struct Vnode {
    pub fs_ep: u32,
    pub inode: u32,
    pub refcount: u16,
    pub size: u64,
    pub mode: u32,
    pub nlinks: u16,
    pub atime: u64,
    pub mtime: u64,
    pub deleted: bool,
    pub uid: u32,
    pub gid: u32,
    pub dev: u32,
    pub mount_idx: u8,
    pub fs_refcount: u16,
    pub mapfs_refcount: u16,
    pub vnode_flags: u32,
    pub ctime: u64,
    /// Symlink target path (only used for symlinks)
    pub symlink_target: [u8; MAX_SYMLINK_TARGET],
    pub symlink_len: usize,
}

impl Default for Vnode {
    fn default() -> Self {
        Self {
            fs_ep: 0,
            inode: 0,
            refcount: 0,
            size: 0,
            mode: 0,
            nlinks: 0,
            atime: 0,
            mtime: 0,
            deleted: false,
            uid: 0,
            gid: 0,
            dev: 0,
            mount_idx: 0,
            fs_refcount: 0,
            mapfs_refcount: 0,
            vnode_flags: 0,
            ctime: 0,
            symlink_target: [0u8; MAX_SYMLINK_TARGET],
            symlink_len: 0,
        }
    }
}

/// Vnode hash bucket
struct VnodeBucket {
    head: i16,
}

static VNODE_HASH: Mutex<[i16; VNODE_HASH_SIZE]> = 
    Mutex::new([-1i16; VNODE_HASH_SIZE]);

static VNODE_TABLE: Mutex<[Option<Vnode>; NR_VNODES]> =
    Mutex::new([const { None }; NR_VNODES]);

pub fn init() {
    common::info!("vfs: vnode cache initialized ({} slots)", NR_VNODES);
}

fn hash(fs_ep: u32, inode: u32) -> usize {
    ((fs_ep as usize).wrapping_mul(31) ^ (inode as usize)) % VNODE_HASH_SIZE
}

fn get_free_slot() -> Option<usize> {
    let mut table = VNODE_TABLE.lock();
    for (i, slot) in table.iter_mut().enumerate() {
        if slot.is_none() {
            *slot = Some(Vnode::default());
            return Some(i);
        }
    }
    None
}

pub fn lookup(fs_ep: u32, inode: u32) -> Option<u16> {
    let bucket_idx = hash(fs_ep, inode);
    
    {
        let hash_table = VNODE_HASH.lock();
        let table = VNODE_TABLE.lock();
        let mut idx = hash_table[bucket_idx];
        
        while idx >= 0 {
            if let Some(ref v) = table[idx as usize] {
                if v.fs_ep == fs_ep && v.inode == inode && !v.deleted {
                    return Some(idx as u16);
                }
            }
            idx = if idx > 0 { idx - 1 } else { -1 };
        }
    }
    
    let slot = get_free_slot()? as i16;
    
    {
        let mut table = VNODE_TABLE.lock();
        if let Some(ref mut v) = table[slot as usize] {
            v.fs_ep = fs_ep;
            v.inode = inode;
            v.refcount = 1;
            v.size = 0;
            v.mode = 0o644;
            v.nlinks = 1;
            v.deleted = false;
        }
    }
    
    Some(slot as u16)
}

pub fn find_vnode(fs_ep: u32, inode: u32) -> Option<u16> {
    let bucket_idx = hash(fs_ep, inode);
    
    let hash_table = VNODE_HASH.lock();
    let table = VNODE_TABLE.lock();
    let mut idx = hash_table[bucket_idx];
    
    while idx >= 0 {
        if let Some(ref v) = table[idx as usize] {
            if v.fs_ep == fs_ep && v.inode == inode && !v.deleted {
                return Some(idx as u16);
            }
        }
        idx = if idx > 0 { idx - 1 } else { -1 };
    }
    
    None
}

pub fn get(idx: u16) -> Option<Vnode> {
    let table = VNODE_TABLE.lock();
    match &table[idx as usize] {
        Some(v) => Some(v.clone()),
        None => None,
    }
}

/// Refresh an entry's cached attributes from an authoritative source
/// (e.g. a REQ_LOOKUP reply from the FS server).
pub fn set_attr(idx: u16, mode: u32, size: u64) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.mode = mode;
        v.size = size;
    }
}

pub fn hold(idx: u16) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.refcount = v.refcount.saturating_add(1);
    }
}

pub fn release(idx: u16) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.refcount = v.refcount.saturating_sub(1);
    }
}

pub fn dup_vnode(idx: u16) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.refcount = v.refcount.saturating_add(1);
    }
}

pub fn put_vnode(idx: u16) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        if v.refcount > 0 {
            v.refcount = v.refcount.saturating_sub(1);
        }
    }
}

pub fn mark_deleted(idx: u16) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.deleted = true;
        v.vnode_flags |= VNODE_DELETED;
    }
}

pub fn is_deleted(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        v.deleted
    } else {
        true
    }
}

pub fn mark_modified(idx: u16) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.vnode_flags |= VNODE_MODIFIED;
    }
}

pub fn is_modified(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        v.vnode_flags & VNODE_MODIFIED != 0
    } else {
        false
    }
}

pub fn update_times(idx: u16, atime: Option<u64>, mtime: Option<u64>) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        if let Some(t) = atime {
            v.atime = t;
        }
        if let Some(t) = mtime {
            v.mtime = t;
        }
        v.vnode_flags |= VNODE_MODIFIED;
    }
}

pub fn get_mode(idx: u16) -> Option<u32> {
    let table = VNODE_TABLE.lock();
    match &table[idx as usize] {
        Some(v) => Some(v.mode),
        None => None,
    }
}

pub fn is_dir(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        (v.mode & 0o170000) == 0o040000
    } else {
        false
    }
}

pub fn is_file(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        (v.mode & 0o170000) == 0o100000
    } else {
        false
    }
}

pub fn is_symlink(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        (v.mode & 0o170000) == 0o120000
    } else {
        false
    }
}

pub fn is_device(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        let mode = v.mode & 0o170000;
        mode == 0o060000 || mode == 0o020000
    } else {
        false
    }
}

pub fn get_dev(idx: u16) -> Option<u32> {
    let table = VNODE_TABLE.lock();
    match &table[idx as usize] {
        Some(v) => Some(v.dev),
        None => None,
    }
}

/// Set symlink target for a vnode
pub fn set_symlink_target(idx: u16, target: &[u8]) -> bool {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        let len = target.len().min(MAX_SYMLINK_TARGET - 1);
        v.symlink_target[..len].copy_from_slice(&target[..len]);
        v.symlink_len = len;
        v.symlink_target[len] = 0;
        v.vnode_flags |= VNODE_SYMLINK;
        v.mode = (v.mode & !0o170000) | 0o120000; // S_IFLNK
        v.size = len as u64;
        true
    } else {
        false
    }
}

/// Get symlink target from a vnode
pub fn get_symlink_target(idx: u16) -> Option<Vec<u8>> {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        if v.symlink_len > 0 {
            let mut result = Vec::new();
            let _ = result.extend_from_slice(&v.symlink_target[..v.symlink_len]);
            return Some(result);
        }
    }
    None
}

/// Check if vnode is a symlink
pub fn is_symlink_vnode(idx: u16) -> bool {
    let table = VNODE_TABLE.lock();
    if let Some(ref v) = table[idx as usize] {
        (v.mode & 0o170000) == 0o120000 || (v.vnode_flags & VNODE_SYMLINK) != 0
    } else {
        false
    }
}

pub fn set_mount(idx: u16, mount_idx: u8) {
    let mut table = VNODE_TABLE.lock();
    if let Some(ref mut v) = table[idx as usize] {
        v.mount_idx = mount_idx;
        v.vnode_flags |= VNODE_MOUNTED;
    }
}

pub fn get_mount(idx: u16) -> Option<u8> {
    let table = VNODE_TABLE.lock();
    match &table[idx as usize] {
        Some(v) => Some(v.mount_idx),
        None => None,
    }
}

pub fn active_count() -> usize {
    let table = VNODE_TABLE.lock();
    table.iter().filter(|slot| slot.is_some()).count()
}

pub fn is_full() -> bool {
    let table = VNODE_TABLE.lock();
    table.iter().all(|slot| slot.is_some())
}

pub fn flush_modified() {
    let table = VNODE_TABLE.lock();
    for (i, slot) in table.iter().enumerate() {
        if let Some(ref v) = slot {
            if v.vnode_flags & VNODE_MODIFIED != 0 {
                common::debug!("vfs: flushing modified vnode {}", i);
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct VnodeStats {
    pub total_slots: usize,
    pub active: usize,
    pub deleted: usize,
    pub modified: usize,
}

pub fn get_stats() -> VnodeStats {
    let table = VNODE_TABLE.lock();
    let mut active = 0;
    let mut deleted = 0;
    let mut modified = 0;
    
    for slot in table.iter() {
        if let Some(ref v) = slot {
            active += 1;
            if v.deleted {
                deleted += 1;
            }
            if v.vnode_flags & VNODE_MODIFIED != 0 {
                modified += 1;
            }
        }
    }
    
    VnodeStats {
        total_slots: NR_VNODES,
        active,
        deleted,
        modified,
    }
}
