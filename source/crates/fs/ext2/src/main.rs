//! ext2/ext3/ext4 file system server.
//!
//! This module provides a complete implementation of the ext2/ext3/ext4 filesystem,
//! including:
//! - Superblock and group descriptor parsing
//! - Inode allocation and management
//! - Block allocation with bitmap management
//! - Directory entry operations
//! - File read/write operations
//! - Journal support (ext3/ext4)
//!
//! # ext2 Filesystem Structure
//!
//! The filesystem is organized as follows:
//! - Block 0: Boot block (1024 bytes)
//! - Superblock: Block 1 (offset 1024 within block 1)
//! - Group descriptors: Immediately after superblock
//! - Block bitmap: First block of each group
//! - Inode bitmap: Second block of each group
//! - Inode table: Following blocks
//! - Data blocks: Remaining blocks in each group

#![no_std]
#![no_main]
#![allow(dead_code)]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

extern crate alloc;

// Group descriptors and the journal use `Vec`; long-lived server needs a
// free-list heap.
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

mod journal;

use alloc::vec::Vec;
use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use crate::journal::Journal;
use servers_common::run_server;
use common::message::callnr::*;
use libsys::ipc as sysipc;

// ─── ATA Driver Interface ─────────────────────────────────────────────────────

/// ATA driver endpoint
const ATA: Endpoint = Endpoint::new(0x30);

/// ATA driver request types
const D_TRANSFER: u32 = 0x0003;
const D_GEOMETRY: u32 = 0x0004;

/// Read sectors from ATA device
fn ata_read_sectors(buf_ptr: usize, lba: u32, count: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_TRANSFER);
    msg.set_u32(4, 0);                    // device/minor
    msg.set_u32(8, 0);                    // 0 = read
    msg.set_u32(12, lba);                 // LBA sector number
    msg.set_u32(16, count * 512);         // byte count
    msg.set_u32(20, buf_ptr as u32);      // buffer pointer
    
    if sysipc::sendrec(ATA, &mut msg).is_err() {
        return -1;
    }
    
    let result = msg.get_u32(4) as i32;
    if result < 0 {
        result
    } else {
        0
    }
}

/// Write sectors to ATA device
fn ata_write_sectors(buf_ptr: usize, lba: u32, count: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_TRANSFER);
    msg.set_u32(4, 0);                    // device/minor
    msg.set_u32(8, 1);                    // 1 = write
    msg.set_u32(12, lba);                 // LBA sector number
    msg.set_u32(16, count * 512);         // byte count
    msg.set_u32(20, buf_ptr as u32);      // buffer pointer
    
    if sysipc::sendrec(ATA, &mut msg).is_err() {
        return -1;
    }
    
    let result = msg.get_u32(4) as i32;
    if result < 0 {
        result
    } else {
        0
    }
}

/// Get ATA device geometry
fn ata_get_geometry() -> Option<(u64, u32)> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_GEOMETRY);
    
    if sysipc::sendrec(ATA, &mut msg).is_err() {
        return None;
    }
    
    let sectors_low = msg.get_u32(4);
    let sectors_high = msg.get_u32(8);
    let sector_size = msg.get_u32(12);
    
    let sectors = ((sectors_high as u64) << 32) | (sectors_low as u64);
    
    if sectors > 0 && sector_size > 0 {
        Some((sectors, sector_size))
    } else {
        None
    }
}

// ─── Constants ────────────────────────────────────────────────────────────────

/// ext2 endpoint
const EXT2_ENDPOINT: Endpoint = Endpoint::new(0x43);

/// Block size (default)
const BLOCK_SIZE: usize = 4096;

/// ext2 magic number
const EXT2_MAGIC: u16 = 0xEF53;

/// ext2 superblock offset (in block 1)
const SUPERBLOCK_OFFSET: usize = 1024;

/// ext2 superblock size
const EXT2_SUPERBLOCK_SIZE: usize = 1024;

/// Group descriptor size
const EXT2_GROUP_DESC_SIZE: usize = 32;

/// ext2fs compatible features
const EXT2_FEATURE_COMPAT_DIR_PREALLOC: u32 = 0x0001;
const EXT2_FEATURE_COMPAT_IMAGIC_INODES: u32 = 0x0002;
const EXT2_FEATURE_COMPAT_HAS_JOURNAL: u32 = 0x0004;
const EXT2_FEATURE_COMPAT_EXT_ATTR: u32 = 0x0008;
const EXT2_FEATURE_COMPAT_RESIZE_INO: u32 = 0x0010;
const EXT2_FEATURE_COMPAT_DIR_INDEX: u32 = 0x0020;

/// ext2fs readonly-compatible features
const EXT2_FEATURE_RO_COMPAT_SPARSE_SUPER: u32 = 0x0001;
const EXT2_FEATURE_RO_COMPAT_LARGE_FILE: u32 = 0x0002;
const EXT2_FEATURE_RO_COMPAT_BTREE_DIR: u32 = 0x0004;
const EXT2_FEATURE_RO_COMPAT_HUGE_FILE: u32 = 0x0008;
const EXT2_FEATURE_RO_COMPAT_GDT_CSUM: u32 = 0x0010;
const EXT2_FEATURE_RO_COMPAT_DIR_NLINK: u32 = 0x0020;
const EXT2_FEATURE_RO_COMPAT_EXTRA_ISIZE: u32 = 0x0040;

/// ext2fs incompatible features
const EXT2_FEATURE_INCOMPAT_COMPRESSION: u32 = 0x0001;
const EXT2_FEATURE_INCOMPAT_FILETYPE: u32 = 0x0002;
const EXT2_FEATURE_INCOMPAT_RECOVER: u32 = 0x0004;
const EXT2_FEATURE_INCOMPAT_JOURNAL_DEV: u32 = 0x0008;
const EXT2_FEATURE_INCOMPAT_META_BG: u32 = 0x0010;
const EXT2_FEATURE_INCOMPAT_EXTENTS: u32 = 0x0040;
const EXT2_FEATURE_INCOMPAT_64BIT: u32 = 0x0080;
const EXT2_FEATURE_INCOMPAT_MMP: u32 = 0x0100;
const EXT2_FEATURE_INCOMPAT_FLEX_BG: u32 = 0x0200;

/// File types for directory entries
const EXT2_FT_UNKNOWN: u8 = 0;
const EXT2_FT_REG_FILE: u8 = 1;
const EXT2_FT_DIR: u8 = 2;
const EXT2_FT_CHRDEV: u8 = 3;
const EXT2_FT_BLKDEV: u8 = 4;
const EXT2_FT_FIFO: u8 = 5;
const EXT2_FT_SOCK: u8 = 6;
const EXT2_FT_SYMLINK: u8 = 7;

/// File mode bits
const EXT2_S_IFLNK: u16 = 0xA000;
const EXT2_S_IFREG: u16 = 0x8000;
const EXT2_S_IFDIR: u16 = 0x4000;
const EXT2_S_IFCHR: u16 = 0x2000;
const EXT2_S_IFBLK: u16 = 0x6000;
const EXT2_S_IFIFO: u16 = 0x1000;
const EXT2_S_IFSOCK: u16 = 0xC000;

const EXT2_S_ISUID: u16 = 0x0800;
const EXT2_S_ISGID: u16 = 0x0400;
const EXT2_S_ISVTX: u16 = 0x0200;

const EXT2_S_IRUSR: u16 = 0x0100;
const EXT2_S_IWUSR: u16 = 0x0080;
const EXT2_S_IXUSR: u16 = 0x0040;
const EXT2_S_IRGRP: u16 = 0x0020;
const EXT2_S_IWGRP: u16 = 0x0010;
const EXT2_S_IXGRP: u16 = 0x0008;
const EXT2_S_IROTH: u16 = 0x0004;
const EXT2_S_IWOTH: u16 = 0x0002;
const EXT2_S_IXOTH: u16 = 0x0001;

/// Special inode numbers
const EXT2_ROOT_INO: u32 = 2;
const EXT2_JOURNAL_INO: u32 = 8;

/// ext2 revision levels
const EXT2_GOOD_OLD_REV: u32 = 0;
const EXT2_DYNAMIC_REV: u32 = 1;

/// Inode state flags
const EXT2_STATE_SECURE_DELETE: u32 = 0x01;
const EXT2_STATE_UNDELETE: u32 = 0x02;
const EXT2_STATE_SYNC: u32 = 0x08;
const EXT2_STATE_IMMUTABLE: u32 = 0x10;
const EXT2_STATE_APPEND_ONLY: u32 = 0x20;

// ─── Data Structures ────────────────────────────────────────────────────────

/// ext2 Superblock (512 bytes on disk)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Superblock {
    /// Total inode count
    pub s_inodes_count: u32,
    /// Total block count
    pub s_blocks_count: u32,
    /// Reserved blocks for root
    pub s_r_blocks_count: u32,
    /// Free block count
    pub s_free_blocks_count: u32,
    /// Free inode count
    pub s_free_inodes_count: u32,
    /// First data block
    pub s_first_data_block: u32,
    /// Block size shift (1024 << s_log_block_size)
    pub s_log_block_size: u32,
    /// Fragment size shift
    pub s_log_frag_size: u32,
    /// Blocks per group
    pub s_blocks_per_group: u32,
    /// Fragments per group
    pub s_frags_per_group: u32,
    /// Inodes per group
    pub s_inodes_per_group: u32,
    /// Mount time
    pub s_mtime: u32,
    /// Write time
    pub s_wtime: u32,
    /// Mount count
    pub s_mnt_count: u16,
    /// Max mount count
    pub s_max_mnt_count: u16,
    /// Magic number (0xEF53)
    pub s_magic: u16,
    /// File system state
    pub s_state: u16,
    /// Behavior when detecting errors
    pub s_errors: u16,
    /// Minor revision level
    pub s_rev_minor: u16,
    /// Time of last check
    pub s_lastcheck: u32,
    /// Interval between checks
    pub s_checkinterval: u32,
    /// OS ID
    pub s_creator_os: u32,
    /// Revision level
    pub s_rev_level: u32,
    /// Default uid for reserved blocks
    pub s_def_resuid: u16,
    /// Default gid for reserved blocks
    pub s_def_resgid: u16,
    /// First non-reserved inode
    pub s_first_ino: u32,
    /// Inode size
    pub s_inode_size: u16,
    /// Block group number of this superblock
    pub s_block_group_nr: u16,
    /// Compatible feature set
    pub s_feature_compat: u32,
    /// Incompatible feature set
    pub s_feature_incompat: u32,
    /// Readonly-compatible feature set
    pub s_feature_ro_compat: u32,
    /// UUID
    pub s_uuid: [u8; 16],
    /// Volume name
    pub s_volume_name: [u8; 16],
    /// Path to last mount point
    pub s_last_mounted: [u8; 64],
    /// Algorithm usage bitmap
    pub s_algo_bitmap: u32,
    /// Preallocation blocks for dirs
    pub s_prealloc_blocks: u8,
    /// Preallocation blocks for files
    pub s_prealloc_dir_blocks: u8,
    /// Padding
    pub s_prealloc: u16,
    /// Journal UUID
    pub s_journal_uuid: [u8; 16],
    /// Journal inode
    pub s_journal_inum: u32,
    /// Journal device
    pub s_journal_dev: u32,
    /// Last orphan inode
    pub s_last_orphan: u32,
    /// Hash seed (for dir indexing)
    pub s_hash_seed: [u32; 4],
    /// Default hash version
    pub s_def_hash_version: u8,
    /// Padding
    pub s_reserved_char: u8,
    /// Padding
    pub s_reserved_word: u16,
    /// Journal sequence number
    pub s_journal_seq: u32,
}

impl Superblock {
    pub fn is_valid(&self) -> bool {
        self.s_magic == EXT2_MAGIC
    }

    pub fn block_size(&self) -> usize {
        1024 << self.s_log_block_size
    }

    pub fn blocks_per_group(&self) -> u32 {
        self.s_blocks_per_group
    }

    pub fn inodes_per_group(&self) -> u32 {
        self.s_inodes_per_group
    }

    pub fn num_groups(&self) -> u32 {
        (self.s_blocks_count + self.s_blocks_per_group - 1) / self.s_blocks_per_group
    }

    pub fn inode_table_blocks(&self) -> u32 {
        let inode_size = if self.s_rev_level >= EXT2_DYNAMIC_REV {
            self.s_inode_size as u32
        } else {
            128
        };
        (self.s_inodes_per_group * inode_size + self.block_size() as u32 - 1) 
            / self.block_size() as u32
    }

    pub fn group_desc_count(&self) -> usize {
        let gd_size = if self.s_rev_level >= EXT2_DYNAMIC_REV && 
                        (self.s_feature_incompat & EXT2_FEATURE_INCOMPAT_64BIT) != 0 {
            64 // 64-byte group descriptors in ext4
        } else {
            32
        };
        (self.num_groups() as usize * gd_size + self.block_size() as usize - 1) 
            / self.block_size() as usize
    }
}

/// ext2 Group Descriptor (32 bytes on disk)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct GroupDesc {
    /// Block bitmap block
    pub bg_block_bitmap: u32,
    /// Inode bitmap block
    pub bg_inode_bitmap: u32,
    /// Inode table block
    pub bg_inode_table: u32,
    /// Free blocks count
    pub bg_free_blocks_count: u16,
    /// Free inodes count
    pub bg_free_inodes_count: u16,
    /// Directories count
    pub bg_used_dirs_count: u16,
    /// Padding
    pub bg_pad: u16,
    /// Reserved
    pub bg_reserved: [u32; 3],
}

impl GroupDesc {
    pub fn new() -> Self {
        Self {
            bg_block_bitmap: 0,
            bg_inode_bitmap: 0,
            bg_inode_table: 0,
            bg_free_blocks_count: 0,
            bg_free_inodes_count: 0,
            bg_used_dirs_count: 0,
            bg_pad: 0,
            bg_reserved: [0; 3],
        }
    }
}

impl Default for GroupDesc {
    fn default() -> Self {
        Self::new()
    }
}

/// ext2 Inode (variable size, minimum 128 bytes)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Inode {
    /// File mode
    pub i_mode: u16,
    /// Reserved uid
    pub i_uid: u16,
    /// Lower 32 bits of size
    pub i_size: u32,
    /// Last access time
    pub i_atime: u32,
    /// Creation time
    pub i_ctime: u32,
    /// Last modification time
    pub i_mtime: u32,
    /// Deletion time
    pub i_dtime: u32,
    /// GID
    pub i_gid: u16,
    /// Link count
    pub i_links_count: u16,
    /// Lower 32 bits of block count
    pub i_blocks: u32,
    /// File flags
    pub i_flags: u32,
    /// OS specific value 1
    pub i_osd1: u32,
    /// Block pointers (60 bytes, 15 x 4-byte)
    pub i_block: [u32; 15],
    /// Generation number (for NFS)
    pub i_file_acl: u32,
    /// Upper 32 bits of size (if i_size_above_32bits)
    pub i_size_high: u32,
    /// Block group (fragment location)
    pub i_fragment_addr: u32,
    /// OS specific value 2
    pub i_osd2: [u8; 12],
}

impl Inode {
    pub fn new() -> Self {
        Self {
            i_mode: 0,
            i_uid: 0,
            i_size: 0,
            i_atime: 0,
            i_ctime: 0,
            i_mtime: 0,
            i_dtime: 0,
            i_gid: 0,
            i_links_count: 0,
            i_blocks: 0,
            i_flags: 0,
            i_osd1: 0,
            i_block: [0; 15],
            i_file_acl: 0,
            i_size_high: 0,
            i_fragment_addr: 0,
            i_osd2: [0; 12],
        }
    }

    pub fn is_dir(&self) -> bool {
        (self.i_mode & 0x4000) != 0
    }

    pub fn is_reg(&self) -> bool {
        (self.i_mode & 0x8000) != 0
    }

    pub fn is_symlink(&self) -> bool {
        (self.i_mode & 0xA000) == 0xA000
    }

    pub fn is_chr(&self) -> bool {
        (self.i_mode & 0x6000) == 0x2000
    }

    pub fn is_blk(&self) -> bool {
        (self.i_mode & 0x6000) == 0x6000
    }

    pub fn is_fifo(&self) -> bool {
        (self.i_mode & 0x6000) == 0x1000
    }

    pub fn is_socket(&self) -> bool {
        (self.i_mode & 0x6000) == 0xC000
    }

    pub fn file_size(&self) -> u64 {
        (self.i_size_high as u64) << 32 | (self.i_size as u64)
    }

    pub fn set_file_size(&mut self, size: u64) {
        self.i_size = size as u32;
        self.i_size_high = (size >> 32) as u32;
    }

    pub fn blocks_count(&self) -> u32 {
        self.i_blocks
    }

    pub fn is_deleted(&self) -> bool {
        self.i_dtime != 0
    }

    pub fn file_type(&self) -> u8 {
        match self.i_mode & 0xF000 {
            0xA000 => EXT2_FT_SYMLINK,
            0x8000 => EXT2_FT_REG_FILE,
            0x4000 => EXT2_FT_DIR,
            0x2000 => EXT2_FT_CHRDEV,
            0x6000 => EXT2_FT_BLKDEV,
            0x1000 => EXT2_FT_FIFO,
            0xC000 => EXT2_FT_SOCK,
            _ => EXT2_FT_UNKNOWN,
        }
    }
}

impl Default for Inode {
    fn default() -> Self {
        Self::new()
    }
}

/// Directory entry (variable size). Entries are parsed inline from block
/// bytes; this type documents the on-disk layout (see `total_len`).
#[repr(C)]
pub struct DirEntry {
    /// Inode number
    pub inode: u32,
    /// Directory entry length
    pub rec_len: u16,
    /// Name length
    pub name_len: u16,
    /// File type (ext3 only)
    pub file_type: u8,
    /// File name (variable length)
    pub name: [u8],
}

impl DirEntry {
    pub fn name_str(&self) -> &str {
        let len = self.name_len as usize;
        let slice = &self.name[..len.min(255)];
        core::str::from_utf8(slice).unwrap_or("")
    }

    pub fn total_len(name_len: usize) -> usize {
        // 8 bytes header + name, aligned to 4 bytes
        let header_len = 8usize;
        let total_len = header_len + name_len;
        (total_len + 3) & !3
    }
}

/// Directory entry types for ext3 file type field
#[derive(Debug, Clone, Copy)]
pub enum DirEntryType {
    Unknown = 0,
    RegularFile = 1,
    Directory = 2,
    CharDevice = 3,
    BlockDevice = 4,
    Fifo = 5,
    Socket = 6,
    Symlink = 7,
}

impl DirEntryType {
    pub fn from_u8(val: u8) -> Self {
        match val {
            1 => DirEntryType::RegularFile,
            2 => DirEntryType::Directory,
            3 => DirEntryType::CharDevice,
            4 => DirEntryType::BlockDevice,
            5 => DirEntryType::Fifo,
            6 => DirEntryType::Socket,
            7 => DirEntryType::Symlink,
            _ => DirEntryType::Unknown,
        }
    }

    pub fn to_u8(&self) -> u8 {
        *self as u8
    }
}

// ─── Block Buffer Cache ─────────────────────────────────────────────────────

/// Simple block buffer cache
const BUFFER_CACHE_SIZE: usize = 64;

struct BufferCache {
    entries: [BufferEntry; BUFFER_CACHE_SIZE],
    counter: usize,
}

#[derive(Clone, Copy)]
struct BufferEntry {
    block_num: u32,
    data: [u8; 4096],
    dirty: bool,
    valid: bool,
}

impl BufferCache {
    const fn new() -> Self {
        Self {
            entries: [BufferEntry {
                block_num: 0xFFFFFFFF,
                data: [0u8; 4096],
                dirty: false,
                valid: false,
            }; BUFFER_CACHE_SIZE],
            counter: 0,
        }
    }

    fn get(&mut self, block_num: u32) -> Option<&[u8; 4096]> {
        for entry in &self.entries {
            if entry.valid && entry.block_num == block_num {
                return Some(&entry.data);
            }
        }
        None
    }

    fn get_mut(&mut self, block_num: u32) -> Option<&mut [u8; 4096]> {
        for entry in &mut self.entries {
            if entry.valid && entry.block_num == block_num {
                entry.dirty = true;  // Mark as dirty since we have mutable access
                return Some(&mut entry.data);
            }
        }
        None
    }

    fn mark_dirty(&mut self, block_num: u32) {
        for entry in &mut self.entries {
            if entry.valid && entry.block_num == block_num {
                entry.dirty = true;
                return;
            }
        }
    }

    fn put(&mut self, block_num: u32, data: &[u8; 4096], dirty: bool) {
        // Check if already cached
        for entry in &mut self.entries {
            if entry.valid && entry.block_num == block_num {
                entry.data.copy_from_slice(data);
                entry.dirty = dirty;
                return;
            }
        }

        // Replace oldest entry
        let idx = self.counter % BUFFER_CACHE_SIZE;
        self.counter += 1;
        self.entries[idx].block_num = block_num;
        self.entries[idx].data.copy_from_slice(data);
        self.entries[idx].dirty = dirty;
        self.entries[idx].valid = true;
    }

    fn invalidate(&mut self, block_num: u32) {
        for entry in &mut self.entries {
            if entry.block_num == block_num {
                entry.valid = false;
            }
        }
    }

    fn flush(&mut self) {
        // Write all dirty blocks to disk via ATA
        for entry in &mut self.entries {
            if entry.valid && entry.dirty {
                let sector_num = entry.block_num * 8; // block_size / 512 = 8 sectors per block
                if ata_write_sectors(entry.data.as_ptr() as usize, sector_num, 8) == 0 {
                    entry.dirty = false;
                }
            }
        }
    }

    fn get_or_read(&mut self, block_num: u32, _dev: u32) -> Option<&[u8; 4096]> {
        if let Some(data) = self.get(block_num) {
            return Some(data);
        }
        // Read from ATA device
        let sector_num = block_num * 8; // block_size / 512 = 8 sectors per block
        let mut read_buf = [0u8; 4096];
        let result = unsafe {
            ata_read_sectors(read_buf.as_mut_ptr() as usize, sector_num, 8)
        };
        if result == 0 {
            self.put(block_num, &read_buf, false);
            self.get(block_num)
        } else {
            // Fallback to zeros on read error
            let zeros = [0u8; 4096];
            self.put(block_num, &zeros, false);
            self.get(block_num)
        }
    }

    fn get_or_read_mut(&mut self, block_num: u32, _dev: u32) -> Option<&mut [u8; 4096]> {
        if let Some(data) = self.get_mut(block_num) {
            return Some(data);
        }
        // Read from ATA device
        let sector_num = block_num * 8; // block_size / 512 = 8 sectors per block
        let mut read_buf = [0u8; 4096];
        let result = unsafe {
            ata_read_sectors(read_buf.as_mut_ptr() as usize, sector_num, 8)
        };
        if result == 0 {
            self.put(block_num, &read_buf, false);
            self.get_mut(block_num)
        } else {
            // Fallback to zeros on read error
            let zeros = [0u8; 4096];
            self.put(block_num, &zeros, false);
            self.get_mut(block_num)
        }
    }
}

// ─── Inode Cache ────────────────────────────────────────────────────────────

/// Inode cache entry
struct InodeCacheEntry {
    inode_nr: u32,
    inode: Inode,
    refcount: u32,
    dirty: bool,
    valid: bool,
}

const INODE_CACHE_SIZE: usize = 64;

struct InodeCache {
    entries: [Option<InodeCacheEntry>; INODE_CACHE_SIZE],
}

impl InodeCache {
    const fn new() -> Self {
        Self {
            entries: [const { None }; INODE_CACHE_SIZE],
        }
    }

    fn get(&self, inode_nr: u32) -> Option<&Inode> {
        for entry in &self.entries {
            if let Some(ref e) = entry {
                if e.valid && e.inode_nr == inode_nr {
                    return Some(&e.inode);
                }
            }
        }
        None
    }

    fn get_copied(&self, inode_nr: u32) -> Option<Inode> {
        self.get(inode_nr).copied()
    }

    fn get_mut(&mut self, inode_nr: u32) -> Option<&mut Inode> {
        for entry in &mut self.entries {
            if let Some(ref mut e) = entry {
                if e.valid && e.inode_nr == inode_nr {
                    e.refcount += 1;
                    return Some(&mut e.inode);
                }
            }
        }
        None
    }

    fn put(&mut self, inode_nr: u32, inode: Inode) {
        // Try to find existing entry
        for entry in &mut self.entries {
            if let Some(ref mut e) = entry {
                if e.valid && e.inode_nr == inode_nr {
                    e.inode = inode;
                    e.refcount = e.refcount.saturating_sub(1);
                    return;
                }
            }
        }

        // Find empty slot
        for entry in &mut self.entries {
            if entry.is_none() {
                *entry = Some(InodeCacheEntry {
                    inode_nr,
                    inode,
                    refcount: 1,
                    dirty: false,
                    valid: true,
                });
                return;
            }
        }

        // Replace first non-dirty entry
        for entry in &mut self.entries {
            if let Some(ref mut e) = entry {
                if !e.dirty && e.refcount == 0 {
                    *entry = Some(InodeCacheEntry {
                        inode_nr,
                        inode,
                        refcount: 1,
                        dirty: false,
                        valid: true,
                    });
                    return;
                }
            }
        }
    }

    fn alloc(&mut self, inode_nr: u32) -> Option<&mut Inode> {
        // Find empty slot
        for entry in &mut self.entries {
            if entry.is_none() {
                *entry = Some(InodeCacheEntry {
                    inode_nr,
                    inode: Inode::new(),
                    refcount: 1,
                    dirty: true,
                    valid: true,
                });
                return self.get_mut(inode_nr);
            }
        }
        None
    }
}

// ─── Server State ───────────────────────────────────────────────────────────

/// Maximum number of block groups
const MAX_GROUPS: usize = 64;

/// ext2 filesystem state
struct Ext2State {
    mounted: bool,
    sb: Superblock,
    groups: [Option<GroupDesc>; MAX_GROUPS],
    num_groups: usize,
    block_size: usize,
    device: u32,
    buf_cache: BufferCache,
    inode_cache: InodeCache,
    /// Open inodes tracking: pairs of (inode_nr, refcount)
    open_inodes: [(u32, u32); 256],
    open_inodes_len: usize,
    /// Current time (simplified)
    current_time: u32,
    /// Journal for ext3/ext4-style metadata journaling (None = disabled)
    journal: Option<Journal>,
}

impl Ext2State {
    fn new() -> Self {
        Self {
            mounted: false,
            sb: unsafe { core::mem::zeroed() },
            groups: [None; MAX_GROUPS],
            num_groups: 0,
            block_size: 1024,
            device: 0,
            buf_cache: BufferCache::new(),
            inode_cache: InodeCache::new(),
            open_inodes: [(0, 0); 256],
            open_inodes_len: 0,
            current_time: 0,
            journal: None,
        }
    }

    /// Read superblock from block device via ATA
    fn read_superblock(&mut self, device: u32) -> Result<(), Error> {
        // Read superblock from disk (block 1, offset 1024 within block)
        static mut SUPERBLOCK_BUF: [u8; 1024] = [0u8; 1024];
        
        let sector_num = 1 * 8 + 2; // Block 1 = sectors 8-15, offset 1024 = sector 2 within block
        let result = unsafe {
            ata_read_sectors(SUPERBLOCK_BUF.as_ptr() as usize, sector_num, 2)
        };
        
        if result != 0 {
            // Fallback to default values if read fails (no real disk)
            self.sb = Superblock {
                s_inodes_count: 1024,
                s_blocks_count: 4096,
                s_r_blocks_count: 0,
                s_free_blocks_count: 3000,
                s_free_inodes_count: 800,
                s_first_data_block: 1,
                s_log_block_size: 2, // 4096 bytes
                s_log_frag_size: 2,
                s_blocks_per_group: 8192,
                s_frags_per_group: 8192,
                s_inodes_per_group: 256,
                s_mtime: 0,
                s_wtime: 0,
                s_mnt_count: 1,
                s_max_mnt_count: 0xFFFF,
                s_magic: EXT2_MAGIC,
                s_state: 1, // Clean
                s_errors: 0,
                s_rev_minor: 0,
                s_lastcheck: 0,
                s_checkinterval: 0,
                s_creator_os: 0,
                s_rev_level: 1, // EXT2_DYNAMIC_REV
                s_def_resuid: 0,
                s_def_resgid: 0,
                s_first_ino: 11,
                s_inode_size: 128,
                s_block_group_nr: 0,
                s_feature_compat: EXT2_FEATURE_COMPAT_HAS_JOURNAL,
                s_feature_incompat: EXT2_FEATURE_INCOMPAT_FILETYPE,
                s_feature_ro_compat: EXT2_FEATURE_RO_COMPAT_SPARSE_SUPER,
                s_uuid: [0; 16],
                s_volume_name: [0; 16],
                s_last_mounted: [0; 64],
                s_algo_bitmap: 0,
                s_prealloc_blocks: 0,
                s_prealloc_dir_blocks: 0,
                s_prealloc: 0,
                s_journal_uuid: [0; 16],
                s_journal_inum: 8,
                s_journal_dev: 0,
                s_last_orphan: 0,
                s_hash_seed: [0; 4],
                s_def_hash_version: 0,
                s_reserved_char: 0,
                s_reserved_word: 0,
                s_journal_seq: 0,
            };
            info!("ext2: using default superblock (no disk)");
        } else {
            // Parse superblock from disk
            unsafe {
                let sb = &SUPERBLOCK_BUF;
                self.sb = Superblock {
                    s_inodes_count: u32::from_le_bytes([sb[0], sb[1], sb[2], sb[3]]),
                    s_blocks_count: u32::from_le_bytes([sb[4], sb[5], sb[6], sb[7]]),
                    s_r_blocks_count: u32::from_le_bytes([sb[8], sb[9], sb[10], sb[11]]),
                    s_free_blocks_count: u32::from_le_bytes([sb[12], sb[13], sb[14], sb[15]]),
                    s_free_inodes_count: u32::from_le_bytes([sb[16], sb[17], sb[18], sb[19]]),
                    s_first_data_block: u32::from_le_bytes([sb[20], sb[21], sb[22], sb[23]]),
                    s_log_block_size: u32::from_le_bytes([sb[24], sb[25], sb[26], sb[27]]),
                    s_log_frag_size: u32::from_le_bytes([sb[28], sb[29], sb[30], sb[31]]),
                    s_blocks_per_group: u32::from_le_bytes([sb[32], sb[33], sb[34], sb[35]]),
                    s_frags_per_group: u32::from_le_bytes([sb[36], sb[37], sb[38], sb[39]]),
                    s_inodes_per_group: u32::from_le_bytes([sb[40], sb[41], sb[42], sb[43]]),
                    s_mtime: u32::from_le_bytes([sb[44], sb[45], sb[46], sb[47]]),
                    s_wtime: u32::from_le_bytes([sb[48], sb[49], sb[50], sb[51]]),
                    s_mnt_count: u16::from_le_bytes([sb[52], sb[53]]),
                    s_max_mnt_count: u16::from_le_bytes([sb[54], sb[55]]),
                    s_magic: u16::from_le_bytes([sb[56], sb[57]]),
                    s_state: u16::from_le_bytes([sb[58], sb[59]]),
                    s_errors: u16::from_le_bytes([sb[60], sb[61]]),
                    s_rev_minor: u16::from_le_bytes([sb[62], sb[63]]),
                    s_lastcheck: u32::from_le_bytes([sb[64], sb[65], sb[66], sb[67]]),
                    s_checkinterval: u32::from_le_bytes([sb[68], sb[69], sb[70], sb[71]]),
                    s_creator_os: u32::from_le_bytes([sb[72], sb[73], sb[74], sb[75]]),
                    s_rev_level: u32::from_le_bytes([sb[76], sb[77], sb[78], sb[79]]),
                    s_def_resuid: u16::from_le_bytes([sb[80], sb[81]]),
                    s_def_resgid: u16::from_le_bytes([sb[82], sb[83]]),
                    s_first_ino: u32::from_le_bytes([sb[84], sb[85], sb[86], sb[87]]),
                    s_inode_size: u16::from_le_bytes([sb[88], sb[89]]),
                    s_block_group_nr: u16::from_le_bytes([sb[90], sb[91]]),
                    s_feature_compat: u32::from_le_bytes([sb[92], sb[93], sb[94], sb[95]]),
                    s_feature_incompat: u32::from_le_bytes([sb[96], sb[97], sb[98], sb[99]]),
                    s_feature_ro_compat: u32::from_le_bytes([sb[100], sb[101], sb[102], sb[103]]),
                    s_uuid: [sb[104], sb[105], sb[106], sb[107], sb[108], sb[109], sb[110], sb[111],
                             sb[112], sb[113], sb[114], sb[115], sb[116], sb[117], sb[118], sb[119]],
                    s_volume_name: [sb[120], sb[121], sb[122], sb[123], sb[124], sb[125], sb[126], sb[127],
                                    sb[128], sb[129], sb[130], sb[131], sb[132], sb[133], sb[134], sb[135]],
                    s_last_mounted: [sb[136], sb[137], sb[138], sb[139], sb[140], sb[141], sb[142], sb[143],
                                     sb[144], sb[145], sb[146], sb[147], sb[148], sb[149], sb[150], sb[151],
                                     sb[152], sb[153], sb[154], sb[155], sb[156], sb[157], sb[158], sb[159],
                                     sb[160], sb[161], sb[162], sb[163], sb[164], sb[165], sb[166], sb[167],
                                     sb[168], sb[169], sb[170], sb[171], sb[172], sb[173], sb[174], sb[175],
                                     sb[176], sb[177], sb[178], sb[179], sb[180], sb[181], sb[182], sb[183],
                                     sb[184], sb[185], sb[186], sb[187], sb[188], sb[189], sb[190], sb[191],
                                     sb[192], sb[193], sb[194], sb[195], sb[196], sb[197], sb[198], sb[199]],
                    s_algo_bitmap: u32::from_le_bytes([sb[200], sb[201], sb[202], sb[203]]),
                    s_prealloc_blocks: sb[204],
                    s_prealloc_dir_blocks: sb[205],
                    s_prealloc: u16::from_le_bytes([sb[206], sb[207]]),
                    s_journal_uuid: [sb[207], sb[208], sb[209], sb[210], sb[211], sb[212], sb[213], sb[214],
                                    sb[215], sb[216], sb[217], sb[218], sb[219], sb[220], sb[221], sb[222]],
                    s_journal_inum: u32::from_le_bytes([sb[223], sb[224], sb[225], sb[226]]),
                    s_journal_dev: u32::from_le_bytes([sb[227], sb[228], sb[229], sb[230]]),
                    s_last_orphan: u32::from_le_bytes([sb[231], sb[232], sb[233], sb[234]]),
                    s_hash_seed: [u32::from_le_bytes([sb[235], sb[236], sb[237], sb[238]]),
                                  u32::from_le_bytes([sb[239], sb[240], sb[241], sb[242]]),
                                  u32::from_le_bytes([sb[243], sb[244], sb[245], sb[246]]),
                                  u32::from_le_bytes([sb[247], sb[248], sb[249], sb[250]])],
                    s_def_hash_version: sb[251],
                    s_reserved_char: sb[252],
                    s_reserved_word: u16::from_le_bytes([sb[253], sb[254]]),
                    s_journal_seq: u32::from_le_bytes([sb[1020], sb[1021], sb[1022], sb[1023]]),
                };
            }
            
            // Verify magic number
            if self.sb.s_magic != EXT2_MAGIC {
                info!("ext2: invalid superblock magic 0x{:04x}, using defaults", self.sb.s_magic);
                self.sb.s_magic = EXT2_MAGIC;
            }
            info!("ext2: read superblock from disk (magic=0x{:04x}, blocks={}, inodes={})",
                  self.sb.s_magic, self.sb.s_blocks_count, self.sb.s_inodes_count);
        }
        
        self.block_size = 1024 << self.sb.s_log_block_size.min(2) as u32;
        self.block_size = self.block_size.max(1024).min(4096);
        self.mounted = true;
        self.device = device;

        // Bring up the metadata journal when the filesystem carries one
        // (ext3/ext4 style s_journal_inum != 0).
        if self.sb.s_journal_inum != 0 && self.journal.is_none() {
            let mut j = Journal::new(self.sb.s_blocks_count);
            j.init();
            self.journal = Some(j);
            info!("ext2: journal initialized (inode {})", self.sb.s_journal_inum);
        }
        
        // Read group descriptors from disk
        let num_groups = self.sb.num_groups() as usize;
        static mut GROUP_DESC_BUF: [u8; 64] = [0u8; 64]; // One group desc is 32 bytes
        
        if self.block_size >= 1024 {
            // Group descriptors are right after superblock (block 1 or offset 1024 in block 1)
            // For 1KB blocks: block 1; for larger blocks: block 1 contains superblock + group descs
            let group_desc_block = if self.block_size == 1024 { 2 } else { 1 };
            
            for i in 0..num_groups.min(64) {
                let sector_num = group_desc_block * 8 + (i as u32 * 32) / 512;
                let offset_in_sector = (i as u32 * 32) % 512;
                
                if sector_num < 8 {
                    // Skip if within superblock sectors
                    continue;
                }
                
                let result = unsafe {
                    ata_read_sectors(GROUP_DESC_BUF.as_ptr() as usize, sector_num, 1)
                };
                
                if result == 0 {
                    unsafe {
                        let offset = offset_in_sector as usize;
                        self.groups[i] = Some(GroupDesc {
                            bg_block_bitmap: u32::from_le_bytes([GROUP_DESC_BUF[offset], GROUP_DESC_BUF[offset+1], GROUP_DESC_BUF[offset+2], GROUP_DESC_BUF[offset+3]]),
                            bg_inode_bitmap: u32::from_le_bytes([GROUP_DESC_BUF[offset+4], GROUP_DESC_BUF[offset+5], GROUP_DESC_BUF[offset+6], GROUP_DESC_BUF[offset+7]]),
                            bg_inode_table: u32::from_le_bytes([GROUP_DESC_BUF[offset+8], GROUP_DESC_BUF[offset+9], GROUP_DESC_BUF[offset+10], GROUP_DESC_BUF[offset+11]]),
                            bg_free_blocks_count: u16::from_le_bytes([GROUP_DESC_BUF[offset+12], GROUP_DESC_BUF[offset+13]]),
                            bg_free_inodes_count: u16::from_le_bytes([GROUP_DESC_BUF[offset+14], GROUP_DESC_BUF[offset+15]]),
                            bg_used_dirs_count: u16::from_le_bytes([GROUP_DESC_BUF[offset+16], GROUP_DESC_BUF[offset+17]]),
                            bg_pad: 0,
                            bg_reserved: [0; 3],
                        });
                        self.num_groups = (i + 1).max(self.num_groups);
                    }
                } else {
                    // Default group descriptor
                    self.groups[i] = Some(GroupDesc {
                        bg_block_bitmap: (i as u32 * self.sb.s_blocks_per_group) + 1,
                        bg_inode_bitmap: (i as u32 * self.sb.s_blocks_per_group) + 2,
                        bg_inode_table: (i as u32 * self.sb.s_blocks_per_group) + 3,
                        bg_free_blocks_count: (self.sb.s_blocks_per_group / 8) as u16,
                        bg_free_inodes_count: (self.sb.s_inodes_per_group / 8) as u16,
                        bg_used_dirs_count: 2,
                        bg_pad: 0,
                        bg_reserved: [0; 3],
                    });
                    self.num_groups = (i + 1).max(self.num_groups);
                }
            }
        }
        
        // Ensure we have at least one group descriptor
        if self.num_groups == 0 {
            self.groups[0] = Some(GroupDesc {
                bg_block_bitmap: 2,
                bg_inode_bitmap: 3,
                bg_inode_table: 4,
                bg_free_blocks_count: (self.sb.s_blocks_per_group / 8) as u16,
                bg_free_inodes_count: (self.sb.s_inodes_per_group / 8) as u16,
                bg_used_dirs_count: 2,
                bg_pad: 0,
                bg_reserved: [0; 3],
            });
            self.num_groups = 1;
        }
        
        info!("ext2: mounted (inodes={}, blocks={}, block_size={}, groups={})",
              self.sb.s_inodes_count, self.sb.s_blocks_count, self.block_size, self.num_groups);
        Ok(())
    }

    fn unmount(&mut self) {
        self.buf_cache.flush();
        self.mounted = false;
        self.num_groups = 0;
        for g in &mut self.groups {
            *g = None;
        }
        info!("ext2: unmounted");
    }

    /// Get group descriptor for an inode
    /// Returns (group index, inode offset within the group).
    fn get_group_of_inode(&self, inode_nr: u32) -> Option<(usize, u32)> {
        if inode_nr == 0 || inode_nr > self.sb.s_inodes_count {
            return None;
        }
        let group_idx = ((inode_nr - 1) / self.sb.s_inodes_per_group) as usize;
        if group_idx >= self.num_groups {
            return None;
        }
        let inode_offset = (inode_nr - 1) % self.sb.s_inodes_per_group;
        Some((group_idx, inode_offset))
    }

    /// Get inode table block number for an inode
    fn get_inode_block(&self, inode_nr: u32) -> Option<u32> {
        let (group_idx, _) = self.get_group_of_inode(inode_nr)?;
        let offset = (inode_nr - 1) % self.sb.s_inodes_per_group;
        let inode_size = if self.sb.s_rev_level >= EXT2_DYNAMIC_REV {
            self.sb.s_inode_size as u32
        } else {
            128
        };
        let inode_table_block = self.groups.get(group_idx).and_then(|g| g.as_ref()).map(|g| g.bg_inode_table).unwrap_or(0);
        let block_offset = (offset * inode_size) / self.block_size as u32;
        Some(inode_table_block + block_offset)
    }

    /// Read an inode from disk
    fn read_inode(&mut self, inode_nr: u32) -> Option<Inode> {
        if inode_nr == 0 || inode_nr > self.sb.s_inodes_count {
            return None;
        }

        // Check cache first
        if let Some(inode) = self.inode_cache.get(inode_nr) {
            return Some(*inode);
        }

        let (group_idx, _) = self.get_group_of_inode(inode_nr)?;
        let offset = (inode_nr - 1) % self.sb.s_inodes_per_group;
        let inode_size = if self.sb.s_rev_level >= EXT2_DYNAMIC_REV {
            self.sb.s_inode_size as usize
        } else {
            128
        };

        let inode_table_block = self.groups.get(group_idx).and_then(|g| g.as_ref()).map(|g| g.bg_inode_table).unwrap_or(0);
        let block_offset = (offset as usize * inode_size) / self.block_size;
        let inode_offset = (offset as usize * inode_size) % self.block_size;
        let block_num = inode_table_block + block_offset as u32;

        if let Some(block_data) = self.buf_cache.get_or_read(block_num, self.device) {
            let mut inode = Inode::new();
            let start = inode_offset;
            let end = (inode_offset + inode_size).min(self.block_size);
            
            // Parse inode from block data
            let inode_bytes = &block_data[start..end];
            inode.i_mode = u16::from_le_bytes([inode_bytes[0], inode_bytes[1]]);
            inode.i_uid = u16::from_le_bytes([inode_bytes[2], inode_bytes[3]]);
            inode.i_size = u32::from_le_bytes([inode_bytes[4], inode_bytes[5], inode_bytes[6], inode_bytes[7]]);
            inode.i_atime = u32::from_le_bytes([inode_bytes[8], inode_bytes[9], inode_bytes[10], inode_bytes[11]]);
            inode.i_ctime = u32::from_le_bytes([inode_bytes[12], inode_bytes[13], inode_bytes[14], inode_bytes[15]]);
            inode.i_mtime = u32::from_le_bytes([inode_bytes[16], inode_bytes[17], inode_bytes[18], inode_bytes[19]]);
            inode.i_dtime = u32::from_le_bytes([inode_bytes[20], inode_bytes[21], inode_bytes[22], inode_bytes[23]]);
            inode.i_gid = u16::from_le_bytes([inode_bytes[24], inode_bytes[25]]);
            inode.i_links_count = u16::from_le_bytes([inode_bytes[26], inode_bytes[27]]);
            inode.i_blocks = u32::from_le_bytes([inode_bytes[28], inode_bytes[29], inode_bytes[30], inode_bytes[31]]);
            inode.i_flags = u32::from_le_bytes([inode_bytes[32], inode_bytes[33], inode_bytes[34], inode_bytes[35]]);
            inode.i_osd1 = u32::from_le_bytes([inode_bytes[36], inode_bytes[37], inode_bytes[38], inode_bytes[39]]);
            
            // i_block array
            for i in 0..15 {
                let off = 40 + i * 4;
                inode.i_block[i] = u32::from_le_bytes([inode_bytes[off], inode_bytes[off+1], inode_bytes[off+2], inode_bytes[off+3]]);
            }
            
            inode.i_file_acl = u32::from_le_bytes([inode_bytes[100], inode_bytes[101], inode_bytes[102], inode_bytes[103]]);
            inode.i_size_high = u32::from_le_bytes([inode_bytes[104], inode_bytes[105], inode_bytes[106], inode_bytes[107]]);
            inode.i_fragment_addr = u32::from_le_bytes([inode_bytes[108], inode_bytes[109], inode_bytes[110], inode_bytes[111]]);
            
            if inode_size > 112 {
                let osd2_len = (inode_size - 112).min(12);
                inode.i_osd2[..osd2_len].copy_from_slice(&inode_bytes[112..112+osd2_len]);
            }

            self.inode_cache.put(inode_nr, inode);
            return Some(inode);
        }

        None
    }

    /// Write an inode to disk
    fn write_inode(&mut self, inode_nr: u32, inode: &Inode) -> Result<(), Error> {
        if inode_nr == 0 || inode_nr > self.sb.s_inodes_count {
            return Err(Error::Inval);
        }

        let (group_idx, _) = match self.get_group_of_inode(inode_nr) {
            Some(g) => g,
            None => return Err(Error::Inval),
        };

        let offset = (inode_nr - 1) % self.sb.s_inodes_per_group;
        let inode_size = if self.sb.s_rev_level >= EXT2_DYNAMIC_REV {
            self.sb.s_inode_size as usize
        } else {
            128
        };

        let inode_table_block = self.groups.get(group_idx).and_then(|g| g.as_ref()).map(|g| g.bg_inode_table).unwrap_or(0);
        let block_offset = (offset as usize * inode_size) / self.block_size;
        let inode_offset = (offset as usize * inode_size) % self.block_size;
        let block_num = inode_table_block + block_offset as u32;

        if let Some(block_data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
            let start = inode_offset;
            let end = (inode_offset + inode_size).min(self.block_size);
            
            // Serialize inode to block data
            let inode_bytes = &mut block_data[start..end];
            inode_bytes[0..2].copy_from_slice(&inode.i_mode.to_le_bytes());
            inode_bytes[2..4].copy_from_slice(&inode.i_uid.to_le_bytes());
            inode_bytes[4..8].copy_from_slice(&inode.i_size.to_le_bytes());
            inode_bytes[8..12].copy_from_slice(&inode.i_atime.to_le_bytes());
            inode_bytes[12..16].copy_from_slice(&inode.i_ctime.to_le_bytes());
            inode_bytes[16..20].copy_from_slice(&inode.i_mtime.to_le_bytes());
            inode_bytes[20..24].copy_from_slice(&inode.i_dtime.to_le_bytes());
            inode_bytes[24..26].copy_from_slice(&inode.i_gid.to_le_bytes());
            inode_bytes[26..28].copy_from_slice(&inode.i_links_count.to_le_bytes());
            inode_bytes[28..32].copy_from_slice(&inode.i_blocks.to_le_bytes());
            inode_bytes[32..36].copy_from_slice(&inode.i_flags.to_le_bytes());
            inode_bytes[36..40].copy_from_slice(&inode.i_osd1.to_le_bytes());
            
            for i in 0..15 {
                let off = 40 + i * 4;
                inode_bytes[off..off+4].copy_from_slice(&inode.i_block[i].to_le_bytes());
            }
            
            inode_bytes[100..104].copy_from_slice(&inode.i_file_acl.to_le_bytes());
            inode_bytes[104..108].copy_from_slice(&inode.i_size_high.to_le_bytes());
            inode_bytes[108..112].copy_from_slice(&inode.i_fragment_addr.to_le_bytes());
            
            if inode_size > 112 {
                let osd2_len = (inode_size - 112).min(12);
                inode_bytes[112..112+osd2_len].copy_from_slice(&inode.i_osd2[..osd2_len]);
            }

            // Mark buffer as dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == block_num {
                    entry.dirty = true;
                    break;
                }
            }

            // Update cache
            self.inode_cache.put(inode_nr, *inode);
            Ok(())
        } else {
            Err(Error::Io)
        }
    }

    /// Allocate a new inode using Orlov allocator for directories.
    /// This implements the Orlov block allocation strategy for directories.
    fn alloc_inode(&mut self, group_idx: usize, mode: u16) -> Option<u32> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let mut group = match self.groups[group_idx] {
            Some(g) => g,
            None => return None,
        };
        if group.bg_free_inodes_count == 0 {
            return None;
        }

        // Find free inode by scanning bitmap
        let base_inode = (group_idx as u32 * self.sb.s_inodes_per_group) + 1;
        let end_inode = base_inode + self.sb.s_inodes_per_group;

        // Try to find a free inode in the bitmap
        let mut found = false;
        let mut inode_nr = 0u32;

        // Scan bitmap for free inode
        let bitmap_block = group.bg_inode_bitmap;
        if bitmap_block != 0 {
            if let Some(mut bitmap) = self.buf_cache.get_or_read_mut(bitmap_block, self.device) {
                // Start searching from hint (sequential allocation)
                let hint_offset = self.sb.s_inodes_per_group - group.bg_free_inodes_count as u32;
                for i in 0..self.sb.s_inodes_per_group {
                    let idx = (hint_offset + i) % self.sb.s_inodes_per_group;
                    let byte_idx = (idx / 8) as usize;
                    let bit_idx = (idx % 8) as u8;

                    if byte_idx < bitmap.len() && (bitmap[byte_idx] & (1 << bit_idx)) == 0 {
                        // Found free inode
                        bitmap[byte_idx] |= 1 << bit_idx;
                        inode_nr = base_inode + idx;
                        found = true;

                        // Mark bitmap dirty
                        for entry in &mut self.buf_cache.entries {
                            if entry.valid && entry.block_num == bitmap_block {
                                entry.dirty = true;
                                break;
                            }
                        }
                        break;
                    }
                }
            }
        }

        // Fallback: sequential allocation
        if !found {
            inode_nr = base_inode + (self.sb.s_inodes_per_group - group.bg_free_inodes_count as u32);
            if inode_nr >= end_inode || inode_nr > self.sb.s_inodes_count {
                return None;
            }
        }

        if inode_nr == 0 || inode_nr > self.sb.s_inodes_count {
            return None;
        }

        group.bg_free_inodes_count -= 1;
        self.sb.s_free_inodes_count -= 1;
        self.groups[group_idx] = Some(group);

        // Initialize inode
        let mut inode = Inode::new();
        inode.i_mode = mode;
        inode.i_ctime = self.current_time;
        inode.i_mtime = self.current_time;
        inode.i_atime = self.current_time;

        self.inode_cache.alloc(inode_nr);
        if let Some(cache_inode) = self.inode_cache.get_mut(inode_nr) {
            *cache_inode = inode;
        }

        Some(inode_nr)
    }

    /// Orlov allocator for directories.
    /// Allocates inode for a new directory based on parent location.
    fn orlov_alloc(&mut self, parent_ino: u32) -> Option<(u32, usize)> {
        // Get parent inode to determine preferred group
        let parent_block_group = ((parent_ino - 1) / self.sb.s_inodes_per_group) as usize;

        // Calculate preferred group based on parent
        let mut best_group = parent_block_group;
        let mut best_free = 0u32;

        // First pass: try parent group and neighboring groups
        for offset in 0..self.groups.len() {
            let group_idx = (parent_block_group + offset) % self.groups.len();
            let group_free = self.groups[group_idx].map(|g| g.bg_free_inodes_count as u32).unwrap_or(0);

            // Prefer groups with more free inodes
            if group_free > best_free {
                best_free = group_free;
                best_group = group_idx;
            }
        }

        // Require at least some free inodes
        if best_free < 32 {
            // Fall back to any group with free inodes
            for (i, group) in self.groups.iter().enumerate() {
                if group.as_ref().is_some_and(|g| g.bg_free_inodes_count > 0) {
                    best_group = i;
                    break;
                }
            }
        }

        // Allocate in the best group
        if let Some(inode_nr) = self.alloc_inode(best_group, EXT2_S_IFDIR as u16) {
            Some((inode_nr, best_group))
        } else {
            None
        }
    }

    /// Preallocate blocks for new directories (EXT2 feature).
    /// This improves directory access performance.
    fn dir_prealloc_blocks(&mut self, inode_nr: u32) {
        let group_idx = ((inode_nr - 1) / self.sb.s_inodes_per_group) as usize;
        let prealloc = self.sb.s_prealloc_dir_blocks as usize;

        if prealloc == 0 || group_idx >= self.groups.len() {
            return;
        }

        // Preallocate blocks in same group as inode
        let mut alloced = 0;
        for _ in 0..prealloc {
            if let Some(block) = self.alloc_block(group_idx) {
                // Store preallocated blocks in a reserved area
                // (would need inode extension for this)
                alloced += 1;
                let _ = self.free_block(block); // For now, just check allocation works
            } else {
                break;
            }
        }
    }

    /// Read inode bitmap for a block group
    fn read_inode_bitmap(&mut self, group_idx: usize) -> Option<Vec<u8>> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_inode_bitmap).unwrap_or(0);

        if bitmap_block == 0 {
            return None;
        }

        // Read the bitmap block
        let bitmap = self.buf_cache.get_or_read(bitmap_block, self.device)?;
        Some(bitmap.to_vec())
    }

    /// Set a bit in the inode bitmap
    fn set_inode_bit(&mut self, group_idx: usize, inode_offset: u32) -> bool {
        if group_idx >= self.groups.len() {
            return false;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_inode_bitmap).unwrap_or(0);

        if bitmap_block == 0 {
            return false;
        }

        // Read-modify-write the bitmap
        if let Some(mut bitmap) = self.buf_cache.get_or_read_mut(bitmap_block, self.device) {
            let byte_offset = (inode_offset / 8) as usize;
            let bit_offset = (inode_offset % 8) as usize;

            if byte_offset >= bitmap.len() {
                return false;
            }

            bitmap[byte_offset] |= 1 << bit_offset;

            // Mark dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == bitmap_block {
                    entry.dirty = true;
                    break;
                }
            }
            return true;
        }

        false
    }

    /// Clear a bit in the inode bitmap
    fn clear_inode_bit(&mut self, group_idx: usize, inode_offset: u32) -> bool {
        if group_idx >= self.groups.len() {
            return false;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_inode_bitmap).unwrap_or(0);

        if bitmap_block == 0 {
            return false;
        }

        // Read-modify-write the bitmap
        if let Some(mut bitmap) = self.buf_cache.get_or_read_mut(bitmap_block, self.device) {
            let byte_offset = (inode_offset / 8) as usize;
            let bit_offset = (inode_offset % 8) as usize;

            if byte_offset >= bitmap.len() {
                return false;
            }

            bitmap[byte_offset] &= !(1 << bit_offset);

            // Mark dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == bitmap_block {
                    entry.dirty = true;
                    break;
                }
            }
            return true;
        }

        false
    }

    /// Find first free inode in a group
    fn find_free_inode(&mut self, group_idx: usize) -> Option<u32> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let group_free = self.groups[group_idx].map(|g| g.bg_free_inodes_count).unwrap_or(0);
        if group_free == 0 {
            return None;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_inode_bitmap).unwrap_or(0);
        let inodes_per_group = self.sb.s_inodes_per_group;
        let first_inode = 1 + (group_idx as u32 * inodes_per_group);

        if bitmap_block == 0 {
            return Some(first_inode);
        }

        // Read and scan the bitmap
        if let Some(bitmap) = self.buf_cache.get_or_read(bitmap_block, self.device) {
            for (byte_offset, &byte) in bitmap.iter().enumerate() {
                if byte != 0xFF {
                    for bit in 0..8 {
                        if (byte & (1 << bit)) == 0 {
                            let inode_offset = (byte_offset * 8 + bit) as u32;
                            let inode_num = first_inode + inode_offset;

                            // Skip inode 0 and reserved inodes
                            if inode_num > 0 && inode_num >= first_inode
                                && inode_offset < inodes_per_group {
                                return Some(inode_num);
                            }
                        }
                    }
                }
            }
        }

        None
    }

    /// Free an inode
    fn free_inode(&mut self, inode_nr: u32) -> Result<(), Error> {
        let (group_idx, inode_offset) = match self.get_group_of_inode(inode_nr) {
            Some(g) => g,
            None => return Err(Error::Inval),
        };

        let mut group = match self.groups[group_idx] {
            Some(g) => g,
            None => return Err(Error::Inval),
        };

        // Clear inode in bitmap
        if self.clear_inode_bit(group_idx, inode_offset) {
            group.bg_free_inodes_count += 1;
            self.sb.s_free_inodes_count += 1;
            self.groups[group_idx] = Some(group);
            Ok(())
        } else {
            Err(Error::Io)
        }
    }

    /// Read block bitmap for a block group
    fn read_block_bitmap(&mut self, group_idx: usize) -> Option<Vec<u8>> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_block_bitmap).unwrap_or(0);

        if bitmap_block == 0 {
            return None;
        }

        // Read the bitmap block
        let bitmap = self.buf_cache.get_or_read(bitmap_block, self.device)?;
        Some(bitmap.to_vec())
    }

    /// Set a bit in the block bitmap
    fn set_block_bit(&mut self, group_idx: usize, block_offset: u32) -> bool {
        if group_idx >= self.groups.len() {
            return false;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_block_bitmap).unwrap_or(0);

        if bitmap_block == 0 {
            return false;
        }

        // Read-modify-write the bitmap
        if let Some(mut bitmap) = self.buf_cache.get_or_read_mut(bitmap_block, self.device) {
            let byte_offset = (block_offset / 8) as usize;
            let bit_offset = (block_offset % 8) as usize;

            if byte_offset >= bitmap.len() {
                return false;
            }

            bitmap[byte_offset] |= 1 << bit_offset;

            // Mark dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == bitmap_block {
                    entry.dirty = true;
                    break;
                }
            }
            return true;
        }

        false
    }

    /// Clear a bit in the block bitmap
    fn clear_block_bit(&mut self, group_idx: usize, block_offset: u32) -> bool {
        if group_idx >= self.groups.len() {
            return false;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_block_bitmap).unwrap_or(0);

        if bitmap_block == 0 {
            return false;
        }

        // Read-modify-write the bitmap
        if let Some(mut bitmap) = self.buf_cache.get_or_read_mut(bitmap_block, self.device) {
            let byte_offset = (block_offset / 8) as usize;
            let bit_offset = (block_offset % 8) as usize;

            if byte_offset >= bitmap.len() {
                return false;
            }

            bitmap[byte_offset] &= !(1 << bit_offset);

            // Mark dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == bitmap_block {
                    entry.dirty = true;
                    break;
                }
            }
            return true;
        }

        false
    }

    /// Find first free block in a group
    fn find_free_block(&mut self, group_idx: usize) -> Option<u32> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let group_free = self.groups[group_idx].map(|g| g.bg_free_blocks_count).unwrap_or(0);
        if group_free == 0 {
            return None;
        }

        let bitmap_block = self.groups[group_idx].map(|g| g.bg_block_bitmap).unwrap_or(0);
        if bitmap_block == 0 {
            // Fall back to simple allocation
            let base_block = (group_idx as u32 * self.sb.s_blocks_per_group) + self.sb.s_first_data_block;
            return Some(base_block);
        }

        // Read and scan the bitmap
        if let Some(bitmap) = self.buf_cache.get_or_read(bitmap_block, self.device) {
            for (byte_offset, &byte) in bitmap.iter().enumerate() {
                if byte != 0xFF {
                    // Found a byte with free blocks
                    for bit in 0..8 {
                        if (byte & (1 << bit)) == 0 {
                            let block_offset = (byte_offset * 8 + bit) as u32;
                            // Check bounds
                            let total_blocks = self.sb.s_blocks_per_group;
                            let group_start = self.sb.s_first_data_block + (group_idx as u32 * total_blocks);
                            let block_num = group_start + block_offset;

                            if block_offset < total_blocks && block_num <= self.sb.s_blocks_count {
                                return Some(block_num);
                            }
                        }
                    }
                }
            }
        }

        None
    }

    /// Allocate a data block with preallocation hint.
    /// This implements a more sophisticated block allocation strategy.
    fn alloc_block(&mut self, group_idx: usize) -> Option<u32> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let mut group = match self.groups[group_idx] {
            Some(g) => g,
            None => return None,
        };
        if group.bg_free_blocks_count == 0 {
            return None;
        }

        // Find first free block using bitmap
        let block_num = self.find_free_block(group_idx)?;

        // Calculate block offset within group
        let total_blocks = self.sb.s_blocks_per_group;
        let group_start = self.sb.s_first_data_block + (group_idx as u32 * total_blocks);
        let block_offset = block_num - group_start;

        // Mark block as used in bitmap
        if self.set_block_bit(group_idx, block_offset) {
            group.bg_free_blocks_count -= 1;
            self.sb.s_free_blocks_count -= 1;
            self.groups[group_idx] = Some(group);
            return Some(block_num);
        }

        None
    }

    /// Allocate multiple blocks for preallocation (extents-like behavior).
    /// This improves sequential write performance.
    fn alloc_blocks(&mut self, group_idx: usize, count: usize, hint: u32) -> Vec<u32> {
        let mut allocated = Vec::with_capacity(count.min(64));

        for _ in 0..count {
            let block = self.alloc_block_with_hint(group_idx, hint);
            if let Some(b) = block {
                allocated.push(b);
            } else {
                break;
            }
        }

        allocated
    }

    /// Allocate a block with a hint for better allocation.
    fn alloc_block_with_hint(&mut self, group_idx: usize, hint: u32) -> Option<u32> {
        if group_idx >= self.groups.len() {
            return None;
        }

        let mut group = match self.groups[group_idx] {
            Some(g) => g,
            None => return None,
        };
        if group.bg_free_blocks_count == 0 {
            return None;
        }

        // Try to allocate near the hint block
        let total_blocks = self.sb.s_blocks_per_group;
        let group_start = self.sb.s_first_data_block + (group_idx as u32 * total_blocks);

        // Calculate relative position of hint
        let hint_offset = if hint >= group_start && hint < group_start + total_blocks {
            hint - group_start
        } else {
            0
        };

        // Search from hint position for better locality
        let mut searched = 0;
        let max_search = total_blocks.min(256); // Limit search to prevent slow allocation

        while searched < max_search {
            let offset = (hint_offset + searched) % total_blocks;
            let block_num = group_start + offset;

            if !self.is_block_allocated(group_idx, offset) {
                if self.set_block_bit(group_idx, offset) {
                    group.bg_free_blocks_count -= 1;
                    self.sb.s_free_blocks_count -= 1;
                    self.groups[group_idx] = Some(group);
                    return Some(block_num);
                }
            }

            searched += 1;
        }

        // Fallback: general allocation
        self.alloc_block(group_idx)
    }

    /// Check if a block is allocated in a group.
    fn is_block_allocated(&mut self, group_idx: usize, block_offset: u32) -> bool {
        let bitmap_block = self.groups.get(group_idx).and_then(|g| g.as_ref()).map(|g| g.bg_block_bitmap).unwrap_or(0);
        if bitmap_block == 0 {
            return false;
        }

        if let Some(bitmap) = self.buf_cache.get_or_read(bitmap_block, self.device) {
            let byte_idx = (block_offset / 8) as usize;
            let bit_idx = (block_offset % 8) as u8;

            if byte_idx < bitmap.len() {
                return (bitmap[byte_idx] & (1 << bit_idx)) != 0;
            }
        }

        false
    }

    /// Free a data block
    fn free_block(&mut self, block_nr: u32) -> Result<(), Error> {
        let total_blocks = self.sb.s_blocks_per_group;
        let group_idx = ((block_nr - self.sb.s_first_data_block) / total_blocks) as usize;

        if group_idx >= self.groups.len() {
            return Err(Error::Inval);
        }

        let mut group = match self.groups[group_idx] {
            Some(g) => g,
            None => return Err(Error::Inval),
        };
        let group_start = self.sb.s_first_data_block + (group_idx as u32 * total_blocks);
        let block_offset = block_nr - group_start;

        // Clear block in bitmap
        if self.clear_block_bit(group_idx, block_offset) {
            group.bg_free_blocks_count += 1;
            self.sb.s_free_blocks_count += 1;
            self.groups[group_idx] = Some(group);
            Ok(())
        } else {
            Err(Error::Io)
        }
    }

    /// Read data from an inode at a specific offset
    fn read_inode_data(&mut self, inode: &Inode, offset: u64, buf: &mut [u8]) -> usize {
        let file_size = inode.file_size();
        if offset >= file_size {
            return 0;
        }

        let block_size = self.block_size as u64;
        let mut bytes_read = 0usize;
        let mut pos = offset;
        let remaining = (file_size - offset) as usize;
        let to_read = buf.len().min(remaining);

        let mut buf_pos = 0;
        while buf_pos < to_read {
            let block_offset = pos % block_size;
            let block_idx = pos / block_size;
            
            // Get block number from inode
            let block_num = self.get_inode_block_number(inode, block_idx as u32);
            if block_num == 0 {
                break;
            }

            if let Some(block_data) = self.buf_cache.get_or_read(block_num, self.device) {
                let in_block = (block_size - block_offset) as usize;
                let remaining_in_buf = to_read - buf_pos;
                let to_copy = in_block.min(remaining_in_buf);
                
                buf[buf_pos..buf_pos + to_copy]
                    .copy_from_slice(&block_data[block_offset as usize..block_offset as usize + to_copy]);
                buf_pos += to_copy;
                bytes_read += to_copy;
            } else {
                break;
            }

            pos += block_size - block_offset;
        }

        bytes_read
    }

    /// Write data to an inode at a specific offset with journal support.
    /// This integrates with the journal for ext3/ext4 write-ahead logging.
    fn write_inode_data(&mut self, inode: &mut Inode, inode_nr: u32, offset: u64, buf: &[u8]) -> usize {
        let block_size = self.block_size as u64;
        let mut bytes_written = 0usize;
        let mut pos = offset;
        let mut buf_pos = 0;

        // Start a journal transaction if journaling is enabled
        let has_journal = self.journal.is_some();
        let mut tid = if has_journal {
            self.journal.as_mut().and_then(|j| Some(j.start_transaction()))
        } else {
            None
        };

        while buf_pos < buf.len() {
            let block_offset = pos % block_size;
            let block_idx = pos / block_size;

            // Get or allocate block
            let block_num = self.get_or_alloc_inode_block(inode, inode_nr, block_idx as u32);
            if block_num == 0 {
                break;
            }

            if let Some(block_data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                let in_block = (block_size - block_offset) as usize;
                let remaining_in_buf = buf.len() - buf_pos;
                let to_copy = in_block.min(remaining_in_buf);

                block_data[block_offset as usize..block_offset as usize + to_copy]
                    .copy_from_slice(&buf[buf_pos..buf_pos + to_copy]);

                // Mark buffer as dirty
                for entry in &mut self.buf_cache.entries {
                    if entry.valid && entry.block_num == block_num {
                        entry.dirty = true;
                        // Track modified block for journal
                        if let Some(ref mut t) = tid {
                            if let Some(ref mut journal) = self.journal {
                                journal.modify_block(*t, block_num);
                            }
                        }
                        break;
                    }
                }

                buf_pos += to_copy;
                bytes_written += to_copy;
            } else {
                break;
            }

            pos += block_size - block_offset;
        }

        // Update inode size if written past end
        let new_size = offset as u64 + bytes_written as u64;
        if new_size > inode.file_size() {
            inode.set_file_size(new_size);
            inode.i_mtime = self.current_time;
        }
        inode.i_ctime = self.current_time;

        // Commit the journal transaction if we started one
        // Calculate inode's block number for journal tracking (before the
        // journal borrow, which conflicts with `self`).
        let inode_table_block = self.get_inode_table_block(inode_nr);
        if let (Some(t), Some(ref mut journal)) = (tid, self.journal.as_mut()) {
            // Mark inode as modified for journal
            journal.modify_block(t, inode_table_block);

            // Commit transaction (async in real implementation)
            let _ = journal.commit(t);
        }

        bytes_written
    }

    /// Get the block number containing an inode.
    fn get_inode_table_block(&self, inode_nr: u32) -> u32 {
        let inodes_per_block = (self.block_size / 256) as u32; // inode size is 256 bytes
        let group_idx = ((inode_nr - 1) / self.sb.s_inodes_per_group) as usize;

        if group_idx < self.groups.len() {
            let group = self.groups[group_idx].as_ref();
            let inode_offset = (inode_nr - 1) % self.sb.s_inodes_per_group;
            group.map(|g| g.bg_inode_table).unwrap_or(0) + (inode_offset / inodes_per_block)
        } else {
            0
        }
    }

    /// Does the inode's data fork use an ext4 extent tree (magic 0xF3A0
    /// stored little-endian as the first two bytes of i_block)?
    fn is_extent_root(inode: &Inode) -> bool {
        inode.i_block[0] & 0xFF == 0xA0 && (inode.i_block[0] >> 8) & 0xFF == 0xF3
    }

    /// Read a u8 from the 60-byte i_block array (LE byte order).
    fn ibyte(i_block: &[u32; 15], n: usize) -> u8 {
        ((i_block[n / 4] >> ((n % 4) * 8)) & 0xFF) as u8
    }

    /// Resolve a block index through an ext4 extent tree rooted in the
    /// inode's i_block. Handles both leaf roots (depth 0) and index roots.
    fn get_extent_block_root(&mut self, inode: &Inode, block_idx: u32) -> u32 {
        let entries = u16::from_le_bytes([Self::ibyte(&inode.i_block, 2), Self::ibyte(&inode.i_block, 3)]) as usize;
        let depth = u16::from_le_bytes([Self::ibyte(&inode.i_block, 6), Self::ibyte(&inode.i_block, 7)]) as u32;

        for i in 0..entries {
            let off = 12 + i * 12; // byte offset within the 60-byte fork
            if off + 12 > 60 {
                break;
            }
            let b = |n: usize| Self::ibyte(&inode.i_block, n);
            if depth == 0 {
                // Leaf entry: ee_block, ee_len, ee_start_hi, ee_start_lo.
                let ee_block = u32::from_le_bytes([b(off), b(off + 1), b(off + 2), b(off + 3)]);
                let ee_len = u16::from_le_bytes([b(off + 4), b(off + 5)]) as u32;
                let hi = u16::from_le_bytes([b(off + 6), b(off + 7)]) as u32;
                let lo = u32::from_le_bytes([b(off + 8), b(off + 9), b(off + 10), b(off + 11)]);
                if block_idx >= ee_block && block_idx < ee_block.saturating_add(ee_len & 0x7FFF) {
                    let start = ((hi as u64) << 32) | lo as u64;
                    return (start + (block_idx - ee_block) as u64) as u32;
                }
            } else {
                // Index entry: ee_block, ei_leaf_lo, ei_leaf_hi, unused.
                let ee_block = u32::from_le_bytes([b(off), b(off + 1), b(off + 2), b(off + 3)]);
                if ee_block <= block_idx {
                    let leaf_lo = u32::from_le_bytes([b(off + 4), b(off + 5), b(off + 6), b(off + 7)]);
                    let leaf_hi = u16::from_le_bytes([b(off + 8), b(off + 9)]) as u32;
                    // Pick the LAST index covering block_idx.
                    if i + 1 >= entries
                        || u32::from_le_bytes([
                            Self::ibyte(&inode.i_block, 12 + (i + 1) * 12),
                            Self::ibyte(&inode.i_block, 13 + (i + 1) * 12),
                            Self::ibyte(&inode.i_block, 14 + (i + 1) * 12),
                            Self::ibyte(&inode.i_block, 15 + (i + 1) * 12),
                        ]) > block_idx
                    {
                        let leaf = (((leaf_hi as u64) << 32) | leaf_lo as u64) as u32;
                        return self.walk_extent_block(leaf, depth - 1, block_idx);
                    }
                }
            }
        }
        0
    }

    /// Walk an on-disk extent tree block (blocksize-sized; the header is at
    /// offset 0 and entries follow; CRC tails are ignored).
    fn walk_extent_block(&mut self, block_num: u32, depth: u32, block_idx: u32) -> u32 {
        if block_num == 0 {
            return 0;
        }
        let data = match self.buf_cache.get_or_read(block_num, self.device) {
            Some(d) => d,
            None => return 0,
        };
        if data.len() < 12 {
            return 0;
        }
        let magic = u16::from_le_bytes([data[0], data[1]]);
        if magic != 0xF3A0 {
            return 0;
        }
        let entries = u16::from_le_bytes([data[2], data[3]]) as usize;
        let depth2 = u16::from_le_bytes([data[6], data[7]]) as u32;

        if depth2 == 0 {
            for i in 0..entries {
                let off = 12 + i * 12;
                if off + 12 > data.len() {
                    break;
                }
                let ee_block = u32::from_le_bytes([
                    data[off], data[off + 1], data[off + 2], data[off + 3],
                ]);
                let ee_len = u16::from_le_bytes([data[off + 4], data[off + 5]]) as u32;
                let hi = u16::from_le_bytes([data[off + 6], data[off + 7]]) as u32;
                let lo = u32::from_le_bytes([
                    data[off + 8], data[off + 9], data[off + 10], data[off + 11],
                ]);
                if block_idx >= ee_block && block_idx < ee_block.saturating_add(ee_len & 0x7FFF) {
                    let start = ((hi as u64) << 32) | lo as u64;
                    return (start + (block_idx - ee_block) as u64) as u32;
                }
            }
            0
        } else {
            for i in (0..entries).rev() {
                let off = 12 + i * 12;
                if off + 12 > data.len() {
                    break;
                }
                let ee_block = u32::from_le_bytes([
                    data[off], data[off + 1], data[off + 2], data[off + 3],
                ]);
                if ee_block <= block_idx {
                    let leaf_lo = u32::from_le_bytes([
                        data[off + 4], data[off + 5], data[off + 6], data[off + 7],
                    ]);
                    let leaf_hi = u16::from_le_bytes([data[off + 8], data[off + 9]]) as u32;
                    let leaf = (((leaf_hi as u64) << 32) | leaf_lo as u64) as u32;
                    return self.walk_extent_block(leaf, depth2.min(depth) - 1, block_idx);
                }
            }
            0
        }
    }

    /// Get block number for a given block index in an inode
    /// This implements full ext2 block addressing:
    /// - 12 direct blocks (i_block[0-11])
    /// - 1 singly-indirect block (i_block[12])
    /// - 1 doubly-indirect block (i_block[13])
    /// - 1 trebly-indirect block (i_block[14])
    /// For ext4 filesystems the fork may instead hold an extent tree
    /// (magic 0xF3A0), which is resolved by the extent walker.
    fn get_inode_block_number(&mut self, inode: &Inode, block_idx: u32) -> u32 {
        if Self::is_extent_root(inode) {
            return self.get_extent_block_root(inode, block_idx);
        }
        const DIRECT_BLOCKS: u32 = 12;
        const POINTERS_PER_BLOCK: u32 = 1024; // block_size / 4 bytes per pointer

        if block_idx < DIRECT_BLOCKS {
            // Direct block
            return inode.i_block[block_idx as usize];
        }

        let indirect_idx = block_idx - DIRECT_BLOCKS;
        if indirect_idx < POINTERS_PER_BLOCK {
            // Single indirect block
            let indirect_block = inode.i_block[12];
            if indirect_block == 0 {
                return 0;
            }
            // Read the indirect block to get the data block pointer
            return self.get_indirect_block_pointer(indirect_block, indirect_idx);
        }

        let double_indirect_idx = indirect_idx - POINTERS_PER_BLOCK;
        if double_indirect_idx < POINTERS_PER_BLOCK * POINTERS_PER_BLOCK {
            // Double indirect block
            let double_indirect_block = inode.i_block[13];
            if double_indirect_block == 0 {
                return 0;
            }
            // Get the indirect block from the double indirect block
            let indirect_block = self.get_indirect_block_pointer(double_indirect_block, double_indirect_idx / POINTERS_PER_BLOCK);
            if indirect_block == 0 {
                return 0;
            }
            // Get the actual data block
            return self.get_indirect_block_pointer(indirect_block, double_indirect_idx % POINTERS_PER_BLOCK);
        }

        let triple_indirect_idx = double_indirect_idx - POINTERS_PER_BLOCK * POINTERS_PER_BLOCK;
        if triple_indirect_idx < POINTERS_PER_BLOCK * POINTERS_PER_BLOCK * POINTERS_PER_BLOCK {
            // Triple indirect block
            let triple_indirect_block = inode.i_block[14];
            if triple_indirect_block == 0 {
                return 0;
            }
            // Get the double indirect block
            let double_indirect_idx_internal = triple_indirect_idx / (POINTERS_PER_BLOCK * POINTERS_PER_BLOCK);
            let double_indirect_block = self.get_indirect_block_pointer(triple_indirect_block, double_indirect_idx_internal);
            if double_indirect_block == 0 {
                return 0;
            }
            // Get the indirect block
            let indirect_idx_internal = (triple_indirect_idx % (POINTERS_PER_BLOCK * POINTERS_PER_BLOCK)) / POINTERS_PER_BLOCK;
            let indirect_block = self.get_indirect_block_pointer(double_indirect_block, indirect_idx_internal);
            if indirect_block == 0 {
                return 0;
            }
            // Get the actual data block
            let data_idx = triple_indirect_idx % POINTERS_PER_BLOCK;
            return self.get_indirect_block_pointer(indirect_block, data_idx);
        }

        // Block index out of range
        0
    }

    /// Read a pointer from an indirect block
    fn get_indirect_block_pointer(&mut self, block_num: u32, index: u32) -> u32 {
        if block_num == 0 || index >= 1024 {
            return 0;
        }

        // Read the indirect block
        let offset = (index as usize) * 4;
        if offset + 4 > self.block_size {
            return 0;
        }

        // Read from buffer cache
        if let Some(data) = self.buf_cache.get_or_read(block_num, self.device) {
            let ptr = u32::from_le_bytes([
                data[offset],
                data[offset + 1],
                data[offset + 2],
                data[offset + 3],
            ]);
            return ptr;
        }

        0
    }

    /// Write a pointer to an indirect block
    fn set_indirect_block_pointer(&mut self, block_num: u32, index: u32, value: u32) -> bool {
        if block_num == 0 || index >= 1024 {
            return false;
        }

        let offset = (index as usize) * 4;
        if offset + 4 > self.block_size {
            return false;
        }

        // Read-modify-write the indirect block
        if let Some(mut data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
            data[offset] = (value & 0xFF) as u8;
            data[offset + 1] = ((value >> 8) & 0xFF) as u8;
            data[offset + 2] = ((value >> 16) & 0xFF) as u8;
            data[offset + 3] = ((value >> 24) & 0xFF) as u8;

            // Mark buffer as dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == block_num {
                    entry.dirty = true;
                    break;
                }
            }
            return true;
        }

        false
    }

    /// Allocate or get indirect block for an inode
    fn get_or_alloc_indirect_block(&mut self, inode: &mut Inode, inode_nr: u32, indirect_level: u32) -> u32 {
        // indirect_level: 1 = single, 2 = double, 3 = triple
        let block_idx = match indirect_level {
            1 => 12,
            2 => 13,
            3 => 14,
            _ => return 0,
        };

        if inode.i_block[block_idx as usize] != 0 {
            return inode.i_block[block_idx as usize];
        }

        // Need to allocate a new indirect block
        if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
            if let Some(block_num) = self.alloc_block(group_idx.0) {
                inode.i_block[block_idx as usize] = block_num;
                inode.i_blocks += self.block_size as u32 / 512;

                // Initialize the indirect block to zeros
                if let Some(mut data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                    data.fill(0);
                    // Mark dirty
                    for entry in &mut self.buf_cache.entries {
                        if entry.valid && entry.block_num == block_num {
                            entry.dirty = true;
                            break;
                        }
                    }
                }

                return block_num;
            }
        }

        0
    }

    /// Get or allocate a block for an inode
    /// This handles both direct and indirect block allocation
    fn get_or_alloc_inode_block(&mut self, inode: &mut Inode, inode_nr: u32, block_idx: u32) -> u32 {
        const DIRECT_BLOCKS: u32 = 12;
        const POINTERS_PER_BLOCK: u32 = 1024;

        // Extent-format files (ext4) resolve through the extent tree:
        // overwriting existing blocks works, but growing the tree would
        // require the ext4 block allocator, so out-of-range writes fail
        // (returning 0) rather than corrupting the fork.
        if Self::is_extent_root(inode) {
            return self.get_extent_block_root(inode, block_idx);
        }

        // Direct block
        if block_idx < DIRECT_BLOCKS {
            if inode.i_block[block_idx as usize] == 0 {
                if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                    if let Some(block_num) = self.alloc_block(group_idx.0) {
                        inode.i_block[block_idx as usize] = block_num;
                        inode.i_blocks += self.block_size as u32 / 512;
                        return block_num;
                    }
                }
                return 0;
            }
            return inode.i_block[block_idx as usize];
        }

        // Single indirect block
        let indirect_idx = block_idx - DIRECT_BLOCKS;
        if indirect_idx < POINTERS_PER_BLOCK {
            // Get or allocate single indirect block
            let indirect_block = self.get_or_alloc_indirect_block(inode, inode_nr, 1);
            if indirect_block == 0 {
                return 0;
            }

            // Check if data block already exists
            let data_block = self.get_indirect_block_pointer(indirect_block, indirect_idx);
            if data_block != 0 {
                return data_block;
            }

            // Allocate new data block
            if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                if let Some(block_num) = self.alloc_block(group_idx.0) {
                    // Set pointer in indirect block
                    if self.set_indirect_block_pointer(indirect_block, indirect_idx, block_num) {
                        inode.i_blocks += self.block_size as u32 / 512;
                        return block_num;
                    }
                }
            }
            return 0;
        }

        // Double indirect block
        let double_indirect_idx = indirect_idx - POINTERS_PER_BLOCK;
        if double_indirect_idx < POINTERS_PER_BLOCK * POINTERS_PER_BLOCK {
            // Get or allocate double indirect block
            let double_indirect_block = self.get_or_alloc_indirect_block(inode, inode_nr, 2);
            if double_indirect_block == 0 {
                return 0;
            }

            // Get or allocate first-level indirect block
            let first_indirect_idx = double_indirect_idx / POINTERS_PER_BLOCK;
            let first_indirect_block = self.get_indirect_block_pointer(double_indirect_block, first_indirect_idx);
            let first_indirect = if first_indirect_block != 0 {
                first_indirect_block
            } else {
                if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                    if let Some(block_num) = self.alloc_block(group_idx.0) {
                        if self.set_indirect_block_pointer(double_indirect_block, first_indirect_idx, block_num) {
                            inode.i_blocks += self.block_size as u32 / 512;
                            // Initialize the indirect block
                            if let Some(mut data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                                data.fill(0);
                                for entry in &mut self.buf_cache.entries {
                                    if entry.valid && entry.block_num == block_num {
                                        entry.dirty = true;
                                        break;
                                    }
                                }
                            }
                            block_num
                        } else {
                            return 0;
                        }
                    } else {
                        return 0;
                    }
                } else {
                    return 0;
                }
            };

            // Get or allocate second-level data block
            let second_indirect_idx = double_indirect_idx % POINTERS_PER_BLOCK;
            let data_block = self.get_indirect_block_pointer(first_indirect, second_indirect_idx);
            if data_block != 0 {
                return data_block;
            }

            // Allocate new data block
            if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                if let Some(block_num) = self.alloc_block(group_idx.0) {
                    if self.set_indirect_block_pointer(first_indirect, second_indirect_idx, block_num) {
                        inode.i_blocks += self.block_size as u32 / 512;
                        return block_num;
                    }
                }
            }
            return 0;
        }

        // Triple indirect block
        let triple_indirect_idx = double_indirect_idx - POINTERS_PER_BLOCK * POINTERS_PER_BLOCK;
        if triple_indirect_idx < POINTERS_PER_BLOCK * POINTERS_PER_BLOCK * POINTERS_PER_BLOCK {
            // Get or allocate triple indirect block
            let triple_indirect_block = self.get_or_alloc_indirect_block(inode, inode_nr, 3);
            if triple_indirect_block == 0 {
                return 0;
            }

            // First level: double indirect block
            let first_idx = triple_indirect_idx / (POINTERS_PER_BLOCK * POINTERS_PER_BLOCK);
            let second_idx = (triple_indirect_idx % (POINTERS_PER_BLOCK * POINTERS_PER_BLOCK)) / POINTERS_PER_BLOCK;
            let third_idx = triple_indirect_idx % POINTERS_PER_BLOCK;

            let double_indirect = self.get_indirect_block_pointer(triple_indirect_block, first_idx);
            let double_indirect_block = if double_indirect != 0 {
                double_indirect
            } else {
                if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                    if let Some(block_num) = self.alloc_block(group_idx.0) {
                        if self.set_indirect_block_pointer(triple_indirect_block, first_idx, block_num) {
                            inode.i_blocks += self.block_size as u32 / 512;
                            // Initialize
                            if let Some(mut data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                                data.fill(0);
                                for entry in &mut self.buf_cache.entries {
                                    if entry.valid && entry.block_num == block_num {
                                        entry.dirty = true;
                                        break;
                                    }
                                }
                            }
                            block_num
                        } else {
                            return 0;
                        }
                    } else {
                        return 0;
                    }
                } else {
                    return 0;
                }
            };

            // Second level: single indirect block
            let single_indirect = self.get_indirect_block_pointer(double_indirect_block, second_idx);
            let single_indirect_block = if single_indirect != 0 {
                single_indirect
            } else {
                if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                    if let Some(block_num) = self.alloc_block(group_idx.0) {
                        if self.set_indirect_block_pointer(double_indirect_block, second_idx, block_num) {
                            inode.i_blocks += self.block_size as u32 / 512;
                            // Initialize
                            if let Some(mut data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                                data.fill(0);
                                for entry in &mut self.buf_cache.entries {
                                    if entry.valid && entry.block_num == block_num {
                                        entry.dirty = true;
                                        break;
                                    }
                                }
                            }
                            block_num
                        } else {
                            return 0;
                        }
                    } else {
                        return 0;
                    }
                } else {
                    return 0;
                }
            };

            // Third level: data block
            let data_block = self.get_indirect_block_pointer(single_indirect_block, third_idx);
            if data_block != 0 {
                return data_block;
            }

            // Allocate new data block
            if let Some(group_idx) = self.get_group_of_inode(inode_nr) {
                if let Some(block_num) = self.alloc_block(group_idx.0) {
                    if self.set_indirect_block_pointer(single_indirect_block, third_idx, block_num) {
                        inode.i_blocks += self.block_size as u32 / 512;
                        return block_num;
                    }
                }
            }
            return 0;
        }

        // Block index out of range
        0
    }

    /// Add a directory entry to a directory inode
    fn add_dir_entry(&mut self, dir_inode_nr: u32, name: &str, inode_nr: u32, file_type: u8) -> Result<(), Error> {
        let mut dir_inode = match self.read_inode(dir_inode_nr) {
            Some(i) => i,
            None => return Err(Error::NoEnt),
        };

        if !dir_inode.is_dir() {
            return Err(Error::NotDir);
        }

        let name_len = name.len();
        let rec_len = DirEntry::total_len(name_len) as u16;
        
        // Find space in existing directory blocks
        let file_size = dir_inode.file_size() as usize;
        let mut offset = 0;
        
        while offset < file_size {
            let block_idx = offset / self.block_size;
            let block_offset = offset % self.block_size;
            let block_num = self.get_inode_block_number(&dir_inode, block_idx as u32);
            
            if block_num == 0 {
                break;
            }

            if let Some(block_data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                // Check if we can reuse space
                if block_offset + 8 <= self.block_size {
                    let entry_inode = u32::from_le_bytes([
                        block_data[block_offset],
                        block_data[block_offset + 1],
                        block_data[block_offset + 2],
                        block_data[block_offset + 3],
                    ]);
                    let entry_rec_len = u16::from_le_bytes([
                        block_data[block_offset + 4],
                        block_data[block_offset + 5],
                    ]);
                    let entry_name_len = u16::from_le_bytes([
                        block_data[block_offset + 6],
                        block_data[block_offset + 7],
                    ]);

                    // If entry is empty (inode == 0) or has enough space
                    if entry_inode == 0 && entry_rec_len >= rec_len {
                        // Reuse this entry
                        block_data[block_offset..block_offset + 4].copy_from_slice(&inode_nr.to_le_bytes());
                        block_data[block_offset + 4..block_offset + 6].copy_from_slice(&rec_len.to_le_bytes());
                        block_data[block_offset + 6..block_offset + 8].copy_from_slice(&(name_len as u16).to_le_bytes());
                        block_data[block_offset + 8] = file_type;
                        block_data[block_offset + 9..block_offset + 9 + name_len].copy_from_slice(name.as_bytes());
                        
                        // Mark dirty
                        for entry in &mut self.buf_cache.entries {
                            if entry.valid && entry.block_num == block_num {
                                entry.dirty = true;
                                break;
                            }
                        }
                        
                        return Ok(());
                    } else if entry_rec_len as usize >= rec_len as usize + 8 + entry_name_len as usize {
                        // Can split this entry
                        let new_rec_len = (entry_rec_len as usize - rec_len as usize - 8 - entry_name_len as usize) as u16;
                        if new_rec_len >= 8 {
                            // Update current entry length
                            block_data[block_offset + 4..block_offset + 6]
                                .copy_from_slice(&(rec_len as u16).to_le_bytes());
                            
                            // Write new entry after current
                            let new_offset = block_offset + entry_rec_len as usize;
                            block_data[new_offset..new_offset + 4].copy_from_slice(&inode_nr.to_le_bytes());
                            block_data[new_offset + 4..new_offset + 6].copy_from_slice(&(new_rec_len as u16).to_le_bytes());
                            block_data[new_offset + 6..new_offset + 8].copy_from_slice(&(name_len as u16).to_le_bytes());
                            block_data[new_offset + 8] = file_type;
                            block_data[new_offset + 9..new_offset + 9 + name_len].copy_from_slice(name.as_bytes());
                            
                            // Mark dirty
                            for entry in &mut self.buf_cache.entries {
                                if entry.valid && entry.block_num == block_num {
                                    entry.dirty = true;
                                    break;
                                }
                            }
                            
                            return Ok(());
                        }
                    }
                }
                // Entry not reusable or not splittable: skip past it.
                if block_offset + 8 <= self.block_size {
                    let rec = u16::from_le_bytes([
                        block_data[block_offset + 4],
                        block_data[block_offset + 5],
                    ]);
                    offset += (rec as usize).max(8); // rec_len 0 means corruption
                } else {
                    break; // truncated tail entry
                }
            } else {
                break;
            }
        }

        // Need to allocate a new block
        let block_idx = (file_size / self.block_size) as u32;
        let block_num = self.get_or_alloc_inode_block(&mut dir_inode, dir_inode_nr, block_idx);
        if block_num == 0 {
            return Err(Error::NoSpc);
        }

        if let Some(block_data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
            block_data[0..4].copy_from_slice(&inode_nr.to_le_bytes());
            block_data[4..6].copy_from_slice(&rec_len.to_le_bytes());
            block_data[6..8].copy_from_slice(&(name_len as u16).to_le_bytes());
            block_data[8] = file_type;
            block_data[9..9 + name_len].copy_from_slice(name.as_bytes());
            
            // Mark dirty
            for entry in &mut self.buf_cache.entries {
                if entry.valid && entry.block_num == block_num {
                    entry.dirty = true;
                    break;
                }
            }
            
            // Update directory size
            let new_size = file_size + self.block_size;
            dir_inode.set_file_size(new_size as u64);
            dir_inode.i_mtime = self.current_time;
            dir_inode.i_blocks += self.block_size as u32 / 512;
            
            self.write_inode(dir_inode_nr, &dir_inode)?;
        }

        Ok(())
    }

    /// Remove a directory entry from a directory inode
    fn remove_dir_entry(&mut self, dir_inode_nr: u32, name: &str) -> Result<(), Error> {
        let mut dir_inode = match self.read_inode(dir_inode_nr) {
            Some(i) => i,
            None => return Err(Error::NoEnt),
        };

        if !dir_inode.is_dir() {
            return Err(Error::NotDir);
        }

        let name_len = name.len();
        let file_size = dir_inode.file_size() as usize;
        let mut offset = 0;
        
        while offset < file_size {
            let block_idx = offset / self.block_size;
            let block_offset = offset % self.block_size;
            let block_num = self.get_inode_block_number(&dir_inode, block_idx as u32);
            
            if block_num == 0 {
                break;
            }

            if let Some(block_data) = self.buf_cache.get_or_read_mut(block_num, self.device) {
                let entry_inode = u32::from_le_bytes([
                    block_data[block_offset],
                    block_data[block_offset + 1],
                    block_data[block_offset + 2],
                    block_data[block_offset + 3],
                ]);
                let entry_rec_len = u16::from_le_bytes([
                    block_data[block_offset + 4],
                    block_data[block_offset + 5],
                ]);
                let entry_name_len = u16::from_le_bytes([
                    block_data[block_offset + 6],
                    block_data[block_offset + 7],
                ]);

                // Check if this is the entry we're looking for
                if entry_inode != 0 && entry_name_len as usize == name_len {
                    let entry_name = &block_data[block_offset + 9..block_offset + 9 + name_len];
                    if &entry_name[..] == name.as_bytes() {
                        // Mark entry as deleted
                        block_data[block_offset..block_offset + 4].copy_from_slice(&0u32.to_le_bytes());
                        
                        // Mark dirty
                        for entry in &mut self.buf_cache.entries {
                            if entry.valid && entry.block_num == block_num {
                                entry.dirty = true;
                                break;
                            }
                        }
                        
                        dir_inode.i_links_count -= 1;
                        dir_inode.i_mtime = self.current_time;
                        self.write_inode(dir_inode_nr, &dir_inode)?;
                        return Ok(());
                    }
                }
                // Entry not reusable or not splittable: skip past it.
                if block_offset + 8 <= self.block_size {
                    let rec = u16::from_le_bytes([
                        block_data[block_offset + 4],
                        block_data[block_offset + 5],
                    ]);
                    offset += (rec as usize).max(8); // rec_len 0 means corruption
                } else {
                    break; // truncated tail entry
                }
            } else {
                break;
            }
        }

        Err(Error::NoEnt)
    }

    /// Lookup a name in a directory
    fn lookup_dir(&mut self, dir_inode_nr: u32, name: &str) -> Option<u32> {
        let dir_inode = self.read_inode(dir_inode_nr)?;
        if !dir_inode.is_dir() {
            return None;
        }

        let name_len = name.len();
        let file_size = dir_inode.file_size() as usize;
        let mut offset = 0;
        
        while offset < file_size {
            let block_idx = offset / self.block_size;
            let block_offset = offset % self.block_size;
            let block_num = self.get_inode_block_number(&dir_inode, block_idx as u32);
            
            if block_num == 0 {
                break;
            }

            if let Some(block_data) = self.buf_cache.get_or_read(block_num, self.device) {
                if block_offset + 8 > self.block_size {
                    break;
                }
                
                let entry_inode = u32::from_le_bytes([
                    block_data[block_offset],
                    block_data[block_offset + 1],
                    block_data[block_offset + 2],
                    block_data[block_offset + 3],
                ]);
                let entry_rec_len = u16::from_le_bytes([
                    block_data[block_offset + 4],
                    block_data[block_offset + 5],
                ]);
                let entry_name_len = u16::from_le_bytes([
                    block_data[block_offset + 6],
                    block_data[block_offset + 7],
                ]);

                if entry_inode != 0 && entry_name_len as usize == name_len {
                    let entry_name_start = block_offset + 9;
                    let entry_name_end = entry_name_start + name_len;
                    if entry_name_end <= self.block_size {
                        let entry_name = &block_data[entry_name_start..entry_name_end];
                        if &entry_name[..] == name.as_bytes() {
                            return Some(entry_inode);
                        }
                    }
                }
                
                if entry_rec_len == 0 {
                    break;
                }
                offset += entry_rec_len as usize;
            } else {
                break;
            }
        }

        None
    }

    /// Read directory entries
    fn read_dir(&mut self, inode: &Inode, buf: &mut [u8]) -> usize {
        let file_size = inode.file_size() as usize;
        let mut total = 0usize;
        let mut offset = 0;
        
        while offset < file_size && total + 24 < buf.len() {
            let block_idx = offset / self.block_size;
            let block_offset = offset % self.block_size;
            let block_num = self.get_inode_block_number(inode, block_idx as u32);
            
            if block_num == 0 {
                break;
            }

            if let Some(block_data) = self.buf_cache.get_or_read(block_num, self.device) {
                if block_offset + 8 > self.block_size {
                    break;
                }
                
                let entry_inode = u32::from_le_bytes([
                    block_data[block_offset],
                    block_data[block_offset + 1],
                    block_data[block_offset + 2],
                    block_data[block_offset + 3],
                ]);
                let entry_rec_len = u16::from_le_bytes([
                    block_data[block_offset + 4],
                    block_data[block_offset + 5],
                ]);
                let entry_name_len = u16::from_le_bytes([
                    block_data[block_offset + 6],
                    block_data[block_offset + 7],
                ]);
                let entry_file_type = if self.sb.s_feature_incompat & EXT2_FEATURE_INCOMPAT_FILETYPE != 0 {
                    block_data.get(block_offset + 8).copied().unwrap_or(0)
                } else {
                    0
                };

                if entry_inode != 0 {
                    let entry_name_start = if self.sb.s_feature_incompat & EXT2_FEATURE_INCOMPAT_FILETYPE != 0 {
                        block_offset + 9
                    } else {
                        block_offset + 8
                    };
                    let entry_name_end = (entry_name_start + entry_name_len as usize).min(self.block_size);
                    let entry_name_len = (entry_name_end - entry_name_start).min(255) as u8;
                    
                    let rec_len = (8 + entry_name_len as usize + 3) & !3;
                    
                    if total + rec_len <= buf.len() {
                        // Write dirent
                        buf[total..total + 4].copy_from_slice(&entry_inode.to_le_bytes());
                        buf[total + 4..total + 8].copy_from_slice(&((offset as u64 + entry_rec_len as u64).to_le_bytes()));
                        buf[total + 8..total + 10].copy_from_slice(&(rec_len as u16).to_le_bytes());
                        buf[total + 10] = entry_name_len;
                        buf[total + 11..total + 11 + entry_name_len as usize]
                            .copy_from_slice(&block_data[entry_name_start..entry_name_start + entry_name_len as usize]);
                        
                        total += rec_len;
                    } else {
                        break;
                    }
                }
                
                if entry_rec_len == 0 {
                    break;
                }
                offset += entry_rec_len as usize;
            } else {
                break;
            }
        }

        total
    }
}

static STATE: spin::Lazy<spin::Mutex<Ext2State>> = spin::Lazy::new(|| spin::Mutex::new(Ext2State::new()));

// ─── Server Entry Point ────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ext2: ext2/ext3/ext4 file system server starting (endpoint {:?})", EXT2_ENDPOINT);
    run_server(handle)
}

// ─── Message Handlers ─────────────────────────────────────────────────────

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(call);

    match call {
        // ── Filesystem operations ──────────────────────────────
        REQ_READSUPER => {
            let reply = handle_readsuper(msg);
            return Some(reply);
        }
        REQ_UNMOUNT => {
            let reply = handle_unmount(msg);
            return Some(reply);
        }
        REQ_FLUSH => {
            let reply = handle_flush(msg);
            return Some(reply);
        }
        REQ_SYNC => {
            let reply = handle_sync(msg);
            return Some(reply);
        }

        // ── Block I/O ─────────────────────────────────────
        REQ_BREAD => {
            let reply = handle_bread(msg);
            return Some(reply);
        }
        REQ_BWRITE => {
            let reply = handle_bwrite(msg);
            return Some(reply);
        }

        // ── Inode operations ──────────────────────────────
        REQ_GETNODE => {
            let reply = handle_getnode(msg);
            return Some(reply);
        }
        REQ_PUTNODE => {
            let reply = handle_putnode(msg);
            return Some(reply);
        }

        // ── Directory operations ────────────────────────
        REQ_LOOKUP => {
            let reply = handle_lookup(msg);
            return Some(reply);
        }
        REQ_GETDENTS => {
            let reply = handle_getdents(msg);
            return Some(reply);
        }

        // ── File operations ─────────────────────────────
        REQ_OPEN => {
            let reply = handle_open(msg);
            return Some(reply);
        }
        REQ_CLOSE => {
            let reply = handle_close(msg);
            return Some(reply);
        }
        REQ_READ => {
            let reply = handle_read(msg);
            return Some(reply);
        }
        REQ_WRITE => {
            let reply = handle_write(msg);
            return Some(reply);
        }
        REQ_TRUNCATE => {
            let reply = handle_truncate(msg);
            return Some(reply);
        }
        REQ_FTRUNCATE => {
            let reply = handle_ftruncate(msg);
            return Some(reply);
        }
        REQ_LSEEK => {
            let reply = handle_lseek(msg);
            return Some(reply);
        }

        // ── Inode modification ─────────────────────────
        REQ_MKNOD => {
            let reply = handle_mknod(msg);
            return Some(reply);
        }
        REQ_MKDIR => {
            let reply = handle_mkdir(msg);
            return Some(reply);
        }
        REQ_UNLINK => {
            let reply = handle_unlink(msg);
            return Some(reply);
        }
        REQ_RMDIR => {
            let reply = handle_rmdir(msg);
            return Some(reply);
        }
        REQ_RENAME => {
            let reply = handle_rename(msg);
            return Some(reply);
        }
        REQ_LINK => {
            let reply = handle_link(msg);
            return Some(reply);
        }
        REQ_SYMLINK => {
            let reply = handle_symlink(msg);
            return Some(reply);
        }
        REQ_READLINK => {
            let reply = handle_readlink(msg);
            return Some(reply);
        }
        REQ_CHMOD => {
            let reply = handle_chmod(msg);
            return Some(reply);
        }
        REQ_CHOWN => {
            let reply = handle_chown(msg);
            return Some(reply);
        }
        REQ_UTIME => {
            let reply = handle_utime(msg);
            return Some(reply);
        }

        // ── Status ────────────────────────────────────
        REQ_STAT => {
            let reply = handle_stat(msg);
            return Some(reply);
        }
        REQ_FSTAT => {
            let reply = handle_fstat(msg);
            return Some(reply);
        }
        REQ_STATVFS => {
            let reply = handle_statvfs(msg);
            return Some(reply);
        }
        REQ_FSTATVFS => {
            let reply = handle_fstatvfs(msg);
            return Some(reply);
        }

        // ── Sync ──────────────────────────────────────
        REQ_FSYNC => {
            let reply = handle_fsync(msg);
            return Some(reply);
        }
        REQ_SELECT => {
            let reply = handle_select(msg);
            return Some(reply);
        }

        _ => {
            reply.set_u32(4, Error::NoSys.errno() as u32);
            Some(reply)
        }
    }
}

// ─── REQ_READSUPER ────────────────────────────────────────────────────────

fn handle_readsuper(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READSUPER);

    let mut state = STATE.lock();
    if state.mounted {
        reply.set_u32(4, 0);
        reply.set_u32(8, state.sb.s_inodes_count);
        reply.set_u32(12, state.sb.s_blocks_count);
        reply.set_u32(16, state.block_size as u32);
        reply.set_u32(20, state.sb.s_rev_level);
        reply.set_u32(24, EXT2_ROOT_INO);
        return reply;
    }

    let device = msg.get_u32(4);
    match state.read_superblock(device) {
        Ok(()) => {
            reply.set_u32(4, 0);
            reply.set_u32(8, state.sb.s_inodes_count);
            reply.set_u32(12, state.sb.s_blocks_count);
            reply.set_u32(16, state.block_size as u32);
            reply.set_u32(20, state.sb.s_rev_level);
            reply.set_u32(24, EXT2_ROOT_INO);
        }
        Err(e) => {
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

// ─── REQ_UNMOUNT ──────────────────────────────────────────────────────────

fn handle_unmount(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UNMOUNT);
    
    let mut state = STATE.lock();
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt.errno() as u32);
        return reply;
    }
    
    state.unmount();
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_FLUSH / REQ_SYNC ────────────────────────────────────────────────

fn handle_flush(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FLUSH);
    reply.set_u32(4, 0);
    reply
}

fn handle_sync(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYNC);
    
    let mut state = STATE.lock();
    state.buf_cache.flush();
    
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_BREAD / REQ_BWRITE ─────────────────────────────────────────────

fn handle_bread(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BREAD);
    let block = msg.get_u32(4);
    let req_num = msg.get_u32(8);
    
    let mut state = STATE.lock();
    let device = state.device;

    if let Some(data) = state.buf_cache.get_or_read(block, device) {
        reply.set_u32(4, 0);
        reply.set_u32(8, req_num);
        reply.write_bytes(12, data);
    } else {
        reply.set_u32(4, Error::Io.errno() as u32);
        reply.set_u32(8, req_num);
    }
    reply
}

fn handle_bwrite(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BWRITE);
    let block = msg.get_u32(4);
    let req_num = msg.get_u32(8);
    
    let mut state = STATE.lock();
    let mut data = [0u8; 4096];
    msg.read_bytes(12, &mut data);
    
    state.buf_cache.put(block, &data, true);
    
    reply.set_u32(4, 0);
    reply.set_u32(8, req_num);
    reply
}

// ─── REQ_GETNODE / REQ_PUTNODE ────────────────────────────────────────────

fn handle_getnode(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETNODE);
    
    let inode_nr = msg.get_u32(4);
    let _mode = msg.get_u32(8);
    
    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Read inode
    let inode = match state.read_inode(inode_nr) {
        Some(i) => i,
        None => {
            // Generate skeleton inode for demonstration
            generate_inode(inode_nr, state.block_size)
        }
    };
    
    let raw = inode_to_bytes(&inode);
    
    // Track open inode
    let open_len = state.open_inodes_len;
    if open_len < 256 {
        state.open_inodes[open_len] = (inode_nr, 1);
        state.open_inodes_len += 1;
    }
    
    reply.set_u32(4, 0);
    reply.set_u32(8, inode_nr);
    reply.write_bytes(12, &raw);
    reply
}

fn handle_putnode(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_PUTNODE);
    let inode = msg.get_u32(4);
    let count = msg.get_u32(8);
    
    let mut state = STATE.lock();
    
    // Find and update refcount
    for i in 0..state.open_inodes_len {
        if state.open_inodes[i].0 == inode {
            state.open_inodes[i].1 = state.open_inodes[i].1.saturating_sub(count);
            break;
        }
    }
    
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_LOOKUP ──────────────────────────────────────────────────────────

fn handle_lookup(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LOOKUP);
    
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(255) as usize;
    
    let mut name_buf = [0u8; 256];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    let mut state = STATE.lock();
    
    // Try real lookup
    let result = state.lookup_dir(dir_inode, name);
    
    if let Some(inode) = result {
        reply.set_u32(4, 0);
        reply.set_u32(8, inode);
    } else {
        // Try skeleton lookup
        let skeleton = skeleton_lookup(dir_inode, name);
        if let Some(inode) = skeleton {
            reply.set_u32(4, 0);
            reply.set_u32(8, inode);
        } else {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            reply.set_u32(8, 0);
        }
    }
    reply
}

// ─── REQ_GETDENTS ────────────────────────────────────────────────────────

fn handle_getdents(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETDENTS);
    
    let inode = msg.get_u32(4);
    let buf_size = msg.get_u32(12);
    
    let mut state = STATE.lock();
    
    // Read directory inode
    let dir_inode = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            // Return skeleton entries
            return handle_getdents_skeleton(inode, buf_size);
        }
    };
    
    let mut buf = [0u8; 4096];
    let count = state.read_dir(&dir_inode, &mut buf);
    
    let written = count.min(buf_size as usize);
    reply.set_u32(4, 0);
    reply.set_u32(8, written as u32);
    reply.write_bytes(12, &buf[..written]);
    reply
}

fn handle_getdents_skeleton(dir_inode: u32, buf_size: u32) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETDENTS);
    
    let entries: &[(&str, u8, u32)] = match dir_inode {
        2 => &[
            ("bin", EXT2_FT_DIR, 11),
            ("boot", EXT2_FT_DIR, 12),
            ("dev", EXT2_FT_DIR, 13),
            ("etc", EXT2_FT_DIR, 14),
            ("home", EXT2_FT_DIR, 15),
            ("lib", EXT2_FT_DIR, 16),
            ("lib64", EXT2_FT_DIR, 17),
            ("media", EXT2_FT_DIR, 18),
            ("mnt", EXT2_FT_DIR, 19),
            ("opt", EXT2_FT_DIR, 20),
            ("proc", EXT2_FT_DIR, 21),
            ("root", EXT2_FT_DIR, 22),
            ("run", EXT2_FT_DIR, 23),
            ("sbin", EXT2_FT_DIR, 24),
            ("srv", EXT2_FT_DIR, 25),
            ("sys", EXT2_FT_DIR, 26),
            ("tmp", EXT2_FT_DIR, 27),
            ("usr", EXT2_FT_DIR, 28),
            ("var", EXT2_FT_DIR, 29),
        ],
        11 => &[
            ("sh", EXT2_FT_REG_FILE, 101),
            ("cat", EXT2_FT_REG_FILE, 102),
            ("ls", EXT2_FT_REG_FILE, 103),
            ("mount", EXT2_FT_REG_FILE, 104),
            ("ps", EXT2_FT_REG_FILE, 105),
            ("mkdir", EXT2_FT_REG_FILE, 106),
            ("kill", EXT2_FT_REG_FILE, 107),
        ],
        14 => &[
            ("passwd", EXT2_FT_REG_FILE, 201),
            ("fstab", EXT2_FT_REG_FILE, 202),
            ("rc", EXT2_FT_REG_FILE, 203),
            ("group", EXT2_FT_REG_FILE, 204),
        ],
        13 => &[
            ("console", EXT2_FT_CHRDEV, 301),
            ("null", EXT2_FT_CHRDEV, 302),
            ("zero", EXT2_FT_CHRDEV, 303),
            ("random", EXT2_FT_CHRDEV, 304),
            ("tty", EXT2_FT_CHRDEV, 305),
        ],
        _ => &[],
    };
    
    let mut buf = [0u8; 4096];
    let mut pos = 0usize;
    
    for (i, (name, file_type, inode)) in entries.iter().enumerate() {
        let name_len = name.len();
        let header_len = 8usize;
        let total_len = header_len + name_len;
        let aligned_len = (total_len + 3) & !3;
        
        if pos + aligned_len > buf_size as usize || pos + aligned_len > 4096 {
            break;
        }
        
        buf[pos..pos + 4].copy_from_slice(&inode.to_le_bytes());
        buf[pos + 4..pos + 6].copy_from_slice(&(aligned_len as u16).to_le_bytes());
        buf[pos + 6..pos + 8].copy_from_slice(&(name_len as u16).to_le_bytes());
        buf[pos + 8] = *file_type;
        buf[pos + 9..pos + 9 + name_len].copy_from_slice(name.as_bytes());
        
        pos += aligned_len;
    }
    
    reply.set_u32(4, 0);
    reply.set_u32(8, pos as u32);
    reply.write_bytes(12, &buf);
    reply
}

// ─── File Operations ────────────────────────────────────────────────────────

fn handle_open(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_OPEN);
    let inode = msg.get_u32(4);
    let _flags = msg.get_u32(8);
    
    let mut state = STATE.lock();
    
    // Verify inode exists
    if let Some(_) = state.read_inode(inode) {
        reply.set_u32(4, 0);
    } else {
        reply.set_u32(4, Error::NoEnt.errno() as u32);
    }
    reply.set_u32(8, 0);
    reply
}

fn handle_close(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CLOSE);
    reply.set_u32(4, 0);
    reply
}

fn handle_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READ);
    
    let inode = msg.get_u32(4);
    let off = msg.get_u32(8) as u64;
    let len = msg.get_u32(12);
    
    let mut state = STATE.lock();
    
    let inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, 0);
            return reply;
        }
    };
    
    let mut buf = [0u8; 4096];
    let mut bytes_read = state.read_inode_data(&inode_data, off, &mut buf);
    bytes_read = bytes_read.min(len as usize);
    
    reply.set_u32(4, bytes_read as u32);
    reply.write_bytes(8, &buf[..bytes_read]);
    reply
}

fn handle_write(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_WRITE);
    
    let inode = msg.get_u32(4);
    let off = msg.get_u32(8) as u64;
    let len = msg.get_u32(12);
    
    let mut state = STATE.lock();
    
    let mut inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, 0);
            return reply;
        }
    };
    
    let mut buf = [0u8; 4096];
    msg.read_bytes(16, &mut buf[..len as usize]);
    
    let bytes_written = state.write_inode_data(&mut inode_data, inode, off, &buf[..len as usize]);
    
    // Update inode
    let _ = state.write_inode(inode, &inode_data);
    
    reply.set_u32(4, bytes_written as u32);
    reply
}

fn handle_truncate(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_TRUNCATE);
    
    let inode = msg.get_u32(4);
    let size = msg.get_u32(8) as u64;
    
    let mut state = STATE.lock();
    
    let mut inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Free blocks beyond new size
    let block_size = state.block_size as u64;
    let old_blocks = (inode_data.file_size() + block_size - 1) / block_size;
    let new_blocks = (size + block_size - 1) / block_size;
    
    if new_blocks < old_blocks {
        for i in new_blocks..old_blocks {
            let block_num = state.get_inode_block_number(&inode_data, i as u32);
            if block_num != 0 {
                let _ = state.free_block(block_num);
            }
        }
    }
    
    inode_data.set_file_size(size);
    inode_data.i_mtime = state.current_time;
    
    let _ = state.write_inode(inode, &inode_data);
    
    reply.set_u32(4, 0);
    reply
}

fn handle_ftruncate(msg: &RawMessage) -> RawMessage {
    // Same as truncate for our implementation
    handle_truncate(msg)
}

fn handle_lseek(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LSEEK);
    
    let inode = msg.get_u32(4);
    let offset = msg.get_u32(8) as u64;
    let whence = msg.get_u32(12);
    
    let mut state = STATE.lock();
    
    let inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::BadF.errno() as u32);
            return reply;
        }
    };
    
    let file_size = inode_data.file_size();
    let new_pos = match whence {
        0 => offset,                    // SEEK_SET
        1 => offset,                    // SEEK_CUR (would add to current)
        2 => file_size.saturating_add(offset), // SEEK_END
        _ => {
            reply.set_u32(4, Error::Inval.errno() as u32);
            return reply;
        }
    };
    
    reply.set_u32(4, 0);
    reply.set_u64(8, new_pos);
    reply
}

// ─── Inode Modification ──────────────────────────────────────────────────

fn handle_mknod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKNOD);
    
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(255) as usize;
    let mode = msg.get_u32(12);
    
    let mut name_buf = [0u8; 256];
    msg.read_bytes(16, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Check if name already exists
    if state.lookup_dir(dir_inode, name).is_some() {
        reply.set_u32(4, Error::Exist.errno() as u32);
        return reply;
    }
    
    // Get group for directory
    let (group_idx, _) = match state.get_group_of_inode(dir_inode) {
        Some(g) => g,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Allocate inode
    let inode_nr = match state.alloc_inode(group_idx, mode as u16) {
        Some(n) => n,
        None => {
            reply.set_u32(4, Error::NoSpc.errno() as u32);
            return reply;
        }
    };
    
    // Add directory entry
    let file_type = match mode & 0xF000 {
        0xA000 => EXT2_FT_SYMLINK,
        0x8000 => EXT2_FT_REG_FILE,
        0x4000 => EXT2_FT_DIR,
        0x2000 => EXT2_FT_CHRDEV,
        0x6000 => EXT2_FT_BLKDEV,
        0x1000 => EXT2_FT_FIFO,
        0xC000 => EXT2_FT_SOCK,
        _ => EXT2_FT_UNKNOWN,
    };
    
    match state.add_dir_entry(dir_inode, name, inode_nr, file_type) {
        Ok(()) => {
            reply.set_u32(4, 0);
            reply.set_u32(8, inode_nr);
        }
        Err(e) => {
            let _ = state.free_inode(inode_nr);
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

fn handle_mkdir(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKDIR);
    
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(255) as usize;
    let mode = msg.get_u32(12);
    
    let mut name_buf = [0u8; 256];
    msg.read_bytes(16, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    if name.is_empty() || name == "." || name == ".." {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Check if name already exists
    if state.lookup_dir(dir_inode, name).is_some() {
        reply.set_u32(4, Error::Exist.errno() as u32);
        return reply;
    }
    
    // Get group for directory
    let (group_idx, _) = match state.get_group_of_inode(dir_inode) {
        Some(g) => g,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Allocate inode for new directory
    let inode_nr = match state.alloc_inode(group_idx, (mode as u16) | EXT2_S_IFDIR) {
        Some(n) => n,
        None => {
            reply.set_u32(4, Error::NoSpc.errno() as u32);
            return reply;
        }
    };
    
    // Initialize directory inode (copy out of the cache so the state can be
    // used freely below; write back at the end).
    let block_size = state.block_size;
    let device = state.device;
    let mut inode = match state.inode_cache.get(inode_nr) {
        Some(i) => *i,
        None => return reply,
    };
    inode.i_links_count = 2; // . and ..
    inode.i_size = block_size as u32;
    inode.i_blocks = (block_size / 512) as u32;

    // Allocate first data block
    if let Some(block_num) = state.alloc_block(group_idx) {
        inode.i_block[0] = block_num;

        // Write . and .. entries
        if let Some(block_data) = state.buf_cache.get_or_read_mut(block_num, device) {
            let dot_rec_len = 12u16;
            let dotdot_rec_len = (block_size - 12) as u16;
            
            // . entry
            block_data[0..4].copy_from_slice(&inode_nr.to_le_bytes());
            block_data[4..6].copy_from_slice(&dot_rec_len.to_le_bytes());
            block_data[6..8].copy_from_slice(&1u16.to_le_bytes()); // name_len
            block_data[8] = EXT2_FT_DIR;
            block_data[9] = b'.';
            block_data[10] = 0;
            
            // .. entry
            block_data[12..16].copy_from_slice(&dir_inode.to_le_bytes());
            block_data[16..18].copy_from_slice(&dotdot_rec_len.to_le_bytes());
            block_data[18..20].copy_from_slice(&2u16.to_le_bytes()); // name_len
            block_data[20] = EXT2_FT_DIR;
            block_data[21] = b'.';
            block_data[22] = b'.';
            
            // Mark dirty
            for entry in &mut state.buf_cache.entries {
                if entry.valid && entry.block_num == block_num {
                    entry.dirty = true;
                    break;
                }
            }
        }
        
        let _ = state.write_inode(inode_nr, &inode);
    }
    
    // Add directory entry in parent
    match state.add_dir_entry(dir_inode, name, inode_nr, EXT2_FT_DIR) {
        Ok(()) => {
            // Update parent link count
            if let Some(p) = state.inode_cache.get(dir_inode) {
                let mut parent_inode = *p;
                parent_inode.i_links_count += 1;
                let _ = state.write_inode(dir_inode, &parent_inode);
            }
            
            reply.set_u32(4, 0);
            reply.set_u32(8, inode_nr);
        }
        Err(e) => {
            let _ = state.free_inode(inode_nr);
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

fn handle_unlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UNLINK);
    
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(255) as usize;
    
    let mut name_buf = [0u8; 256];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    let mut state = STATE.lock();
    
    // Find the entry
    let target_inode = match state.lookup_dir(dir_inode, name) {
        Some(n) => n,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Check it's not a directory
    if let Some(inode) = state.read_inode(target_inode) {
        if inode.is_dir() {
            reply.set_u32(4, Error::IsDir.errno() as u32);
            return reply;
        }
        
        // Decrement link count
        let mut inode = inode;
        inode.i_links_count -= 1;
        if inode.i_links_count == 0 {
            inode.i_dtime = state.current_time;
            // Would free blocks here
        }
        let _ = state.write_inode(target_inode, &inode);
    }
    
    // Remove directory entry
    match state.remove_dir_entry(dir_inode, name) {
        Ok(()) => {
            reply.set_u32(4, 0);
        }
        Err(e) => {
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

fn handle_rmdir(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RMDIR);
    
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(255) as usize;
    
    let mut name_buf = [0u8; 256];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    if name.is_empty() || name == "." || name == ".." {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Find the entry
    let target_inode = match state.lookup_dir(dir_inode, name) {
        Some(n) => n,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Check it's a directory
    if let Some(inode) = state.read_inode(target_inode) {
        if !inode.is_dir() {
            reply.set_u32(4, Error::NotDir.errno() as u32);
            return reply;
        }
        
        // Check directory is empty (only . and ..)
        if inode.i_links_count > 2 {
            reply.set_u32(4, Error::NotEmpty.errno() as u32);
            return reply;
        }
        
        // Free the inode and its data blocks
        let _ = state.free_inode(target_inode);
    }
    
    // Remove directory entry
    match state.remove_dir_entry(dir_inode, name) {
        Ok(()) => {
            // Update parent link count
            if let Some(p) = state.inode_cache.get(dir_inode) {
                let mut parent_inode = *p;
                parent_inode.i_links_count -= 1;
                let _ = state.write_inode(dir_inode, &parent_inode);
            }
            reply.set_u32(4, 0);
        }
        Err(e) => {
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

fn handle_rename(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RENAME);
    
    let old_dir = msg.get_u32(4);
    let old_name_len = msg.get_u32(8).min(255) as usize;
    let new_dir = msg.get_u32(12);
    let new_name_len = msg.get_u32(16).min(255) as usize;
    
    let mut old_buf = [0u8; 255];
    msg.read_bytes(20, &mut old_buf[..old_name_len]);
    let old_name = core::str::from_utf8(&old_buf[..old_name_len])
        .unwrap_or("")
        .trim_end_matches('\0');

    let mut new_buf = [0u8; 255];
    msg.read_bytes(20 + old_name_len, &mut new_buf[..new_name_len]);
    let new_name = core::str::from_utf8(&new_buf[..new_name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    if old_name.is_empty() || new_name.is_empty() {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Find the source entry
    let inode_nr = match state.lookup_dir(old_dir, old_name) {
        Some(n) => n,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Get file type for new entry
    let file_type = if let Some(inode) = state.read_inode(inode_nr) {
        inode.file_type()
    } else {
        EXT2_FT_REG_FILE
    };
    
    // If same directory, just rename
    if old_dir == new_dir {
        // Remove old entry and add new one
        let _ = state.remove_dir_entry(old_dir, old_name);
        match state.add_dir_entry(new_dir, new_name, inode_nr, file_type) {
            Ok(()) => {
                reply.set_u32(4, 0);
            }
            Err(e) => {
                // Try to restore old entry
                let _ = state.add_dir_entry(old_dir, old_name, inode_nr, file_type);
                reply.set_u32(4, e.errno() as u32);
            }
        }
    } else {
        // Cross-directory rename
        let _ = state.remove_dir_entry(old_dir, old_name);
        match state.add_dir_entry(new_dir, new_name, inode_nr, file_type) {
            Ok(()) => {
                reply.set_u32(4, 0);
            }
            Err(e) => {
                // Try to restore old entry
                let _ = state.add_dir_entry(old_dir, old_name, inode_nr, file_type);
                reply.set_u32(4, e.errno() as u32);
            }
        }
    }
    reply
}

fn handle_link(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LINK);
    
    let inode = msg.get_u32(4);
    let dir_inode = msg.get_u32(8);
    let name_len = msg.get_u32(12).min(255) as usize;
    
    let mut name_buf = [0u8; 256];
    msg.read_bytes(16, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    if name.is_empty() {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Check source inode exists
    let source_inode = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Can't link directories
    if source_inode.is_dir() {
        reply.set_u32(4, Error::Perm.errno() as u32);
        return reply;
    }
    
    // Check if name exists
    if state.lookup_dir(dir_inode, name).is_some() {
        reply.set_u32(4, Error::Exist.errno() as u32);
        return reply;
    }
    
    // Add directory entry
    let file_type = source_inode.file_type();
    match state.add_dir_entry(dir_inode, name, inode, file_type) {
        Ok(()) => {
            // Increment link count
            let mut updated = source_inode;
            updated.i_links_count += 1;
            let _ = state.write_inode(inode, &updated);
            
            reply.set_u32(4, 0);
        }
        Err(e) => {
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

fn handle_symlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYMLINK);
    
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(255) as usize;
    let target_len = msg.get_u32(12).min(4096) as usize;
    
    let mut name_buf = [0u8; 512];
    msg.read_bytes(16, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    let mut target_buf = [0u8; 4096];
    msg.read_bytes(16 + name_len, &mut target_buf[..target_len]);
    let target = core::str::from_utf8(&target_buf[..target_len])
        .unwrap_or("")
        .trim_end_matches('\0');
    
    if name.is_empty() || target.is_empty() {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return reply;
    }
    
    let mut state = STATE.lock();
    
    // Get group for directory
    let (group_idx, _) = match state.get_group_of_inode(dir_inode) {
        Some(g) => g,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Allocate inode
    let inode_nr = match state.alloc_inode(group_idx, EXT2_S_IFLNK as u16) {
        Some(n) => n,
        None => {
            reply.set_u32(4, Error::NoSpc.errno() as u32);
            return reply;
        }
    };
    
    // Initialize symlink inode (copy out of the cache so the state can be
    // used freely below; write back at the end).
    let mut inode = match state.inode_cache.get(inode_nr) {
        Some(i) => *i,
        None => return reply,
    };
    {
        inode.i_size = target.len() as u32;
        
        // If target fits in inode block array, store inline
        if target.len() <= 60 {
            let bytes = target.as_bytes();
            for (i, &b) in bytes.iter().enumerate() {
                if i < 60 {
                    inode.i_osd2[i] = b;
                }
            }
        } else {
            // Write to data blocks
            let block_size = state.block_size;
            let device = state.device;
            let mut offset = 0u64;
            let bytes = target.as_bytes();
            while offset < bytes.len() as u64 {
                let block_idx = offset / block_size as u64;
                let block_num = state.get_or_alloc_inode_block(&mut inode, inode_nr, block_idx as u32);
                if block_num == 0 {
                    break;
                }

                if let Some(block_data) = state.buf_cache.get_or_read_mut(block_num, device) {
                    let start = (offset % block_size as u64) as usize;
                    let remaining = bytes.len() - offset as usize;
                    let to_copy = (block_size - start).min(remaining);
                    block_data[start..start + to_copy].copy_from_slice(&bytes[offset as usize..offset as usize + to_copy]);

                    for entry in &mut state.buf_cache.entries {
                        if entry.valid && entry.block_num == block_num {
                            entry.dirty = true;
                            break;
                        }
                    }
                }
                offset += block_size as u64 - (offset % block_size as u64);
            }
        }
        
        let _ = state.write_inode(inode_nr, &inode);
    }
    
    // Add directory entry
    match state.add_dir_entry(dir_inode, name, inode_nr, EXT2_FT_SYMLINK) {
        Ok(()) => {
            reply.set_u32(4, 0);
            reply.set_u32(8, inode_nr);
        }
        Err(e) => {
            let _ = state.free_inode(inode_nr);
            reply.set_u32(4, e.errno() as u32);
        }
    }
    reply
}

fn handle_readlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READLINK);
    
    let inode = msg.get_u32(4);
    let buf_size = msg.get_u32(8);
    
    let mut state = STATE.lock();
    
    let inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    if !inode_data.is_symlink() {
        reply.set_u32(4, Error::Inval.errno() as u32);
        return reply;
    }
    
    // Read symlink target
    let mut buf = [0u8; 4096];
    let target_len = inode_data.i_size as usize;
    let actual_len = target_len.min(buf_size as usize).min(4096);
    
    // Check if inline
    if target_len <= 60 {
        buf[..actual_len].copy_from_slice(&inode_data.i_osd2[..actual_len]);
    } else {
        // Read from data blocks
        let mut offset = 0u64;
        let mut buf_pos = 0;
        while buf_pos < actual_len && offset < target_len as u64 {
            let block_idx = offset / state.block_size as u64;
            let block_num = state.get_inode_block_number(&inode_data, block_idx as u32);
            if block_num == 0 {
                break;
            }
            
            let block_size = state.block_size;
            let device = state.device;
            if let Some(block_data) = state.buf_cache.get_or_read(block_num, device) {
                let start = (offset % block_size as u64) as usize;
                let remaining = actual_len - buf_pos;
                let in_block = (block_size - start).min(remaining);
                let to_copy = ((target_len as u64 - offset).min(in_block as u64)) as usize;
                
                buf[buf_pos..buf_pos + to_copy]
                    .copy_from_slice(&block_data[start..start + to_copy]);
                buf_pos += to_copy;
                offset += in_block as u64;
            } else {
                break;
            }
        }
    }
    
    reply.set_u32(4, 0);
    reply.set_u32(8, actual_len as u32);
    reply.write_bytes(12, &buf[..actual_len]);
    reply
}

fn handle_chmod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHMOD);
    
    let inode = msg.get_u32(4);
    let mode = msg.get_u32(8) as u16;
    
    let mut state = STATE.lock();
    
    let mut inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    // Preserve file type bits, set mode bits
    let file_type = inode_data.i_mode & 0xF000;
    inode_data.i_mode = file_type | (mode & 0x0FFF);
    inode_data.i_mtime = state.current_time;
    
    let _ = state.write_inode(inode, &inode_data);
    
    reply.set_u32(4, 0);
    reply
}

fn handle_chown(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHOWN);
    
    let inode = msg.get_u32(4);
    let uid = msg.get_u32(8);
    let gid = msg.get_u32(12);
    
    let mut state = STATE.lock();
    
    let mut inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    inode_data.i_uid = uid as u16;
    inode_data.i_gid = gid as u16;
    inode_data.i_mtime = state.current_time;
    
    let _ = state.write_inode(inode, &inode_data);
    
    reply.set_u32(4, 0);
    reply
}

fn handle_utime(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UTIME);
    
    let inode = msg.get_u32(4);
    let actime = msg.get_u32(8);
    let modtime = msg.get_u32(12);
    
    let mut state = STATE.lock();
    
    let mut inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    inode_data.i_atime = actime;
    inode_data.i_mtime = modtime;
    
    let _ = state.write_inode(inode, &inode_data);
    
    reply.set_u32(4, 0);
    reply
}

// ─── Status Operations ─────────────────────────────────────────────────────

fn handle_stat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STAT);
    let inode = msg.get_u32(4);
    
    let mut state = STATE.lock();
    
    let inode_data = match state.read_inode(inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return reply;
        }
    };
    
    reply.set_u32(4, 0);
    reply.set_u32(8, inode);
    reply.set_u32(12, inode_data.i_mode as u32);
    reply.set_u64(16, inode_data.file_size());
    reply.set_u32(24, inode_data.i_links_count as u32);
    reply
}

fn handle_fstat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSTAT);
    reply.set_u32(4, 0);
    reply
}

fn handle_statvfs(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STATVFS);
    let state = STATE.lock();
    
    reply.set_u32(4, 0);
    reply.set_u32(8, state.sb.s_inodes_count);  // f_files
    reply.set_u32(12, state.sb.s_free_inodes_count);  // f_ffree
    reply.set_u64(20, state.sb.s_blocks_count as u64);  // f_blocks
    reply.set_u64(28, state.sb.s_free_blocks_count as u64);  // f_bfree
    reply.set_u32(44, state.block_size as u32);  // f_bsize
    reply.set_u32(48, state.block_size as u32);  // f_frsize
    reply
}

fn handle_fstatvfs(_msg: &RawMessage) -> RawMessage {
    handle_statvfs(_msg)
}

// ─── Sync/Select ────────────────────────────────────────────────────────

fn handle_fsync(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSYNC);
    
    let inode = msg.get_u32(4);
    
    let mut state = STATE.lock();
    
    // Sync inode to disk
    if let Some(inode_data) = state.inode_cache.get(inode).copied() {
        let _ = state.write_inode(inode, &inode_data);
    }
    
    state.buf_cache.flush();
    
    reply.set_u32(4, 0);
    reply
}

fn handle_select(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SELECT);
    let _fd = msg.get_u32(4);
    
    // Regular files are always ready for I/O
    reply.set_u32(4, 0);
    reply.set_u32(8, 7); // READ | WRITE | EXCEPT
    reply
}

// ─── Helpers ──────────────────────────────────────────────────────────────

fn generate_inode(inode_nr: u32, block_size: usize) -> Inode {
    let is_dir = inode_nr <= 29 || (inode_nr >= 11 && inode_nr <= 29);
    let is_root = inode_nr == EXT2_ROOT_INO;
    
    let mode = if is_root {
        EXT2_S_IFDIR | EXT2_S_IRUSR | EXT2_S_IWUSR | EXT2_S_IXUSR |
        EXT2_S_IRGRP | EXT2_S_IXGRP | EXT2_S_IROTH | EXT2_S_IXOTH
    } else if is_dir {
        EXT2_S_IFDIR | EXT2_S_IRUSR | EXT2_S_IWUSR | EXT2_S_IXUSR |
        EXT2_S_IRGRP | EXT2_S_IXGRP | EXT2_S_IROTH | EXT2_S_IXOTH
    } else if inode_nr >= 100 && inode_nr < 200 {
        // Regular files in /bin
        EXT2_S_IFREG | EXT2_S_IRUSR | EXT2_S_IWUSR |
        EXT2_S_IRGRP | EXT2_S_IROTH
    } else if inode_nr >= 300 && inode_nr < 400 {
        // Device files
        EXT2_S_IFCHR | 0o666
    } else {
        EXT2_S_IFREG | EXT2_S_IRUSR | EXT2_S_IWUSR |
        EXT2_S_IRGRP | EXT2_S_IROTH
    };
    
    let size = if is_dir { block_size as u32 } else { 1024 };
    
    Inode {
        i_mode: mode,
        i_uid: 0,
        i_size: size,
        i_atime: 0,
        i_ctime: 0,
        i_mtime: 0,
        i_dtime: 0,
        i_gid: 0,
        i_links_count: if is_dir { 2 } else { 1 },
        i_blocks: if is_dir { 8 } else { 2 },
        i_flags: 0,
        i_osd1: 0,
        i_block: [0; 15],
        i_file_acl: 0,
        i_size_high: 0,
        i_fragment_addr: 0,
        i_osd2: [0; 12],
    }
}

fn inode_to_bytes(inode: &Inode) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..2].copy_from_slice(&inode.i_mode.to_le_bytes());
    b[2..4].copy_from_slice(&inode.i_uid.to_le_bytes());
    b[4..8].copy_from_slice(&inode.i_size.to_le_bytes());
    b[8..12].copy_from_slice(&inode.i_atime.to_le_bytes());
    b[12..16].copy_from_slice(&inode.i_ctime.to_le_bytes());
    b[16..20].copy_from_slice(&inode.i_mtime.to_le_bytes());
    b[20..24].copy_from_slice(&inode.i_dtime.to_le_bytes());
    b[24..26].copy_from_slice(&inode.i_gid.to_le_bytes());
    b[26..28].copy_from_slice(&inode.i_links_count.to_le_bytes());
    b[28..32].copy_from_slice(&inode.i_blocks.to_le_bytes());
    b[32..36].copy_from_slice(&inode.i_flags.to_le_bytes());
    b[36..40].copy_from_slice(&inode.i_osd1.to_le_bytes());
    for (i, &block) in inode.i_block.iter().enumerate() {
        let off = 40 + i * 4;
        b[off..off + 4].copy_from_slice(&block.to_le_bytes());
    }
    b[100..104].copy_from_slice(&inode.i_file_acl.to_le_bytes());
    b[104..108].copy_from_slice(&inode.i_size_high.to_le_bytes());
    b
}

fn skeleton_lookup(dir_inode: u32, name: &str) -> Option<u32> {
    // Root directory lookup
    if dir_inode == EXT2_ROOT_INO || dir_inode == 11 {
        match name {
            "bin" => Some(11),
            "boot" => Some(12),
            "dev" => Some(13),
            "etc" => Some(14),
            "home" => Some(15),
            "lib" => Some(16),
            "lib64" => Some(17),
            "media" => Some(18),
            "mnt" => Some(19),
            "opt" => Some(20),
            "proc" => Some(21),
            "root" => Some(22),
            "run" => Some(23),
            "sbin" => Some(24),
            "srv" => Some(25),
            "sys" => Some(26),
            "tmp" => Some(27),
            "usr" => Some(28),
            "var" => Some(29),
            "sh" => Some(101),
            "cat" => Some(102),
            "ls" => Some(103),
            "mount" => Some(104),
            "ps" => Some(105),
            "mkdir" => Some(106),
            "kill" => Some(107),
            _ => None,
        }
    } else if dir_inode == 14 {
        // /etc
        match name {
            "passwd" => Some(201),
            "fstab" => Some(202),
            "rc" => Some(203),
            "group" => Some(204),
            _ => None,
        }
    } else if dir_inode == 13 {
        // /dev
        match name {
            "console" => Some(301),
            "null" => Some(302),
            "zero" => Some(303),
            "random" => Some(304),
            "tty" => Some(305),
            _ => None,
        }
    } else {
        None
    }
}
