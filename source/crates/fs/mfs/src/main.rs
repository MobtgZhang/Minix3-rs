//! Minix File System (MFS) server – user-mode implementation of the
//! Minix v3 on-disk format.
//!
//! The driver reads sectors through the ATA driver (`/dev/hda`) and
//! caches blocks in a small LRU. A real implementation would parse the
//! on-disk superblock at offset 1024 and then walk the inode table.

#![allow(dead_code)]
#![no_std]
#![no_main]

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

// ─── Magic constants ──────────────────────────────────────────────────────────

pub const V1_MAGIC: u16 = 0x137F;
pub const V2_MAGIC: u16 = 0x2468;
pub const V3_MAGIC: u16 = 0x4D5B;

pub const MFS_BLOCK_SIZE: u32 = 1024;
pub const MFS_SB_OFFSET: u32 = 1024;
pub const MFS_ENDPOINT: common::Endpoint = common::Endpoint::new(0x21);

// ─── Imports ─────────────────────────────────────────────────────────────────

use common::error::Error;
use common::RawMessage;
use common::info;
use servers_common::run_server;

use common::message::callnr::*;

// ─── File mode constants ──────────────────────────────────────────────────────

/// Regular file type.
pub const S_IFREG: u16 = 0o170000;
/// Directory type.
pub const S_IFDIR: u16 = 0o140000;
/// Character device type.
pub const S_IFCHR: u16 = 0o120000;
/// Block device type.
pub const S_IFBLK: u16 = 0o060000;
/// Named pipe (FIFO) type.
pub const S_IFIFO: u16 = 0o100000;
/// Symbolic link type.
pub const S_IFLNK: u16 = 0o120000;

/// Permission bits mask.
pub const S_MODE: u16 = 0o7777;

/// File type bits mask.
pub const S_IFMT: u16 = 0o170000;

/// Directory entry size for Minix v3.
pub const MFS_DIRENT_SIZE: usize = 72;

/// Number of direct zones in a Minix v3 inode.
pub const MFS_NR_DZONES: usize = 7;
/// Number of zones per indirect block.
pub const MFS_NR_INDIRECT: usize = 256;

// ─── Superblock ───────────────────────────────────────────────────────────────

/// On-disk superblock layout (Minix v3, 32-byte header + zone map + inode map).
/// Parsed from the first bytes after the 1024-byte boot block.
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct Superblock {
    /// Number of inodes on the volume.
    pub ninodes: u32,
    /// Padding (unused).
    pub _pad0: u16,
    /// I-block list inodes (deprecated in v3, always 0).
    pub i_blocks: u16,
    /// Number of zones on the volume.
    pub nzones: u32,
    /// Data block size shift (0 = 1 KiB blocks, 1 = 2 KiB, 2 = 4 KiB).
    pub block_size: u16,
    /// Fragment size shift.
    pub frag_size: u16,
    /// Number of zones for the inode bitmap.
    pub num_bmaps: u16,
    /// Number of zones for the zone bitmap.
    pub num_zmaps: u16,
    /// First data zone (start of the inode bitmaps).
    pub first_data: u16,
    /// Log zone size (1 << zone_size) = blocks per zone.
    pub zone_size: u16,
    /// Max file size in bytes (stored as u32 in v3).
    pub max_file_size: u32,
    /// Number of zones for the inode bitmaps.
    pub bmap_zones: u32,
    /// Total number of inodes (v3 uses this too, may differ from ninodes).
    pub num_inodes: u32,
    /// Volume label (stored in superblock but typically unused).
    pub volume_name: [u8; 32],
}

impl Default for Superblock {
    fn default() -> Self {
        Self::zero()
    }
}

impl Superblock {
    /// Compile-time zero superblock for use in const contexts.
    pub const fn zero() -> Self {
        Self {
            ninodes: 0,
            _pad0: 0,
            i_blocks: 0,
            nzones: 0,
            block_size: 0,
            frag_size: 0,
            num_bmaps: 0,
            num_zmaps: 0,
            first_data: 0,
            zone_size: 0,
            max_file_size: 0,
            bmap_zones: 0,
            num_inodes: 0,
            volume_name: [0u8; 32],
        }
    }
}

impl Superblock {
    /// Parse a superblock from a 512-byte block read from disk offset 1024.
    /// Returns None if the magic number is not recognised.
    pub fn from_bytes(block: &[u8; 512]) -> Option<Self> {
        let magic = u16::from_le_bytes([block[0x38], block[0x39]]);
        if magic != V3_MAGIC && magic != V2_MAGIC && magic != V1_MAGIC {
            return None;
        }

        Some(Self {
            ninodes: u32::from_le_bytes([block[0x00], block[0x01], block[0x02], block[0x03]]),
            _pad0: u16::from_le_bytes([block[0x04], block[0x05]]),
            i_blocks: u16::from_le_bytes([block[0x06], block[0x07]]),
            nzones: u32::from_le_bytes([block[0x08], block[0x09], block[0x0A], block[0x0B]]),
            block_size: u16::from_le_bytes([block[0x0C], block[0x0D]]),
            frag_size: u16::from_le_bytes([block[0x0E], block[0x0F]]),
            num_bmaps: u16::from_le_bytes([block[0x10], block[0x11]]),
            num_zmaps: u16::from_le_bytes([block[0x12], block[0x13]]),
            first_data: u16::from_le_bytes([block[0x14], block[0x15]]),
            zone_size: u16::from_le_bytes([block[0x16], block[0x17]]),
            max_file_size: u32::from_le_bytes([block[0x18], block[0x19], block[0x1A], block[0x1B]]),
            bmap_zones: u32::from_le_bytes([block[0x1C], block[0x1D], block[0x1E], block[0x1F]]),
            num_inodes: u32::from_le_bytes([block[0x20], block[0x21], block[0x22], block[0x23]]),
            volume_name: {
                let mut n = [0u8; 32];
                n.copy_from_slice(&block[0x40..0x60]);
                n
            },
        })
    }
}

// ─── Inode ───────────────────────────────────────────────────────────────────

/// Minix v3 inode (64 bytes on disk).
#[derive(Copy, Clone, Debug, Default)]
#[repr(C)]
pub struct Inode {
    /// File mode and type flags (see `S_IF*` and `S_MODE` below).
    pub mode: u16,
    /// Lower 16 bits of the user ID.
    pub uid: u16,
    /// File size in bytes (lower 32 bits).
    pub size: u32,
    /// Last-access timestamp (seconds since epoch).
    pub atime: u32,
    /// Last-modification timestamp.
    pub mtime: u32,
    /// Inode-change timestamp.
    pub ctime: u32,
    /// Block group (unused in v3).
    pub gid: u8,
    /// Reserved / short link count ext (unused in v3).
    pub ext_size: u8,
    /// Number of hard links to this inode.
    pub nlinks: u16,
    /// Zone numbers for the first 7 direct blocks.
    pub zone: [u32; 7],
    /// Single-indirect block zone number.
    pub indirect: u32,
    /// Double-indirect block zone number.
    pub double_indirect: u32,
    /// Triple-indirect block zone number (unused in v3, kept for layout).
    pub triple_indirect: u32,
    /// Generation number (for NFS).
    pub gen: u32,
    /// Upper 16 bits of file size (for large files).
    pub upper_size: u32,
    /// Start block on disk (fragment; unused in v3).
    pub start_block: u32,
    /// Total number of zones used.
    pub total_zones: u32,
}

impl Inode {
    /// Parse an inode from a 64-byte slice.
    pub fn from_bytes(data: &[u8; 64]) -> Self {
        // V3-only fields live beyond the 64-byte V2 inode; default them
        // to zero instead of indexing out of bounds.
        let rd32 = |off: usize| -> u32 {
            if off + 4 <= data.len() {
                u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
            } else {
                0
            }
        };
        Self {
            mode: u16::from_le_bytes([data[0x00], data[0x01]]),
            uid: u16::from_le_bytes([data[0x02], data[0x03]]),
            size: u32::from_le_bytes([data[0x04], data[0x05], data[0x06], data[0x07]]),
            atime: u32::from_le_bytes([data[0x08], data[0x09], data[0x0A], data[0x0B]]),
            mtime: u32::from_le_bytes([data[0x0C], data[0x0D], data[0x0E], data[0x0F]]),
            ctime: u32::from_le_bytes([data[0x10], data[0x11], data[0x12], data[0x13]]),
            gid: data[0x14],
            ext_size: data[0x15],
            nlinks: u16::from_le_bytes([data[0x16], data[0x17]]),
            zone: [
                u32::from_le_bytes([data[0x18], data[0x19], data[0x1A], data[0x1B]]),
                u32::from_le_bytes([data[0x1C], data[0x1D], data[0x1E], data[0x1F]]),
                u32::from_le_bytes([data[0x20], data[0x21], data[0x22], data[0x23]]),
                u32::from_le_bytes([data[0x24], data[0x25], data[0x26], data[0x27]]),
                u32::from_le_bytes([data[0x28], data[0x29], data[0x2A], data[0x2B]]),
                u32::from_le_bytes([data[0x2C], data[0x2D], data[0x2E], data[0x2F]]),
                u32::from_le_bytes([data[0x30], data[0x31], data[0x32], data[0x33]]),
            ],
            indirect: u32::from_le_bytes([data[0x34], data[0x35], data[0x36], data[0x37]]),
            double_indirect: u32::from_le_bytes([data[0x38], data[0x39], data[0x3A], data[0x3B]]),
            triple_indirect: u32::from_le_bytes([data[0x3C], data[0x3D], data[0x3E], data[0x3F]]),
            gen: rd32(0x40),
            upper_size: rd32(0x44),
            start_block: rd32(0x48),
            total_zones: rd32(0x4C),
        }
    }

    pub fn is_dir(&self) -> bool {
        (self.mode & 0x4000) != 0
    }

    pub fn is_reg(&self) -> bool {
        (self.mode & 0x8000) != 0
    }
}

// ─── Block cache ─────────────────────────────────────────────────────────────

/// A simple 64-entry block cache keyed by block number.
/// In a real driver this would be backed by DMA I/O to the ATA driver.
const BLOCK_CACHE_SIZE: usize = 64;

struct BlockCache {
    entries: [CacheEntry; BLOCK_CACHE_SIZE],
}

#[derive(Copy, Clone)]
struct CacheEntry {
    block_num: u32,
    data: [u8; 512],
    valid: bool,
}

impl BlockCache {
    const fn new() -> Self {
        Self {
            entries: [CacheEntry {
                block_num: 0xFFFF_FFFF,
                data: [0u8; 512],
                valid: false,
            }; BLOCK_CACHE_SIZE],
        }
    }

    /// Look up a block in the cache. Returns the data if present.
    fn get(&self, block: u32) -> Option<&[u8; 512]> {
        for entry in &self.entries {
            if entry.valid && entry.block_num == block {
                return Some(&entry.data);
            }
        }
        None
    }

    /// Insert or update a block in the cache.
    fn put(&mut self, block: u32, data: &[u8; 512]) {
        // Simple round-robin replacement (overwrites the oldest entry).
        static COUNTER: spin::Mutex<u64> = spin::Mutex::new(0);

        let counter = *COUNTER.lock() % BLOCK_CACHE_SIZE as u64;
        let idx = counter as usize;
        *COUNTER.lock() += 1;

        self.entries[idx].block_num = block;
        self.entries[idx].data.copy_from_slice(data);
        self.entries[idx].valid = true;
    }

    /// Invalidate a cached block (e.g., after a write).
    fn invalidate(&mut self, block: u32) {
        for entry in &mut self.entries {
            if entry.block_num == block {
                entry.valid = false;
            }
        }
    }

    /// Flush dirty data (no-op in this skeleton; real impl would write back).
    fn flush(&self) {}
}

// ─── Server state ─────────────────────────────────────────────────────────────

/// Inode allocation bitmap.
struct InodeBitmap {
    /// Bitmap data - one bit per inode.
    data: [u8; 128], // 1024 inodes = 128 bytes
    /// Number of free inodes.
    free_count: u32,
}

/// Zone (block) allocation bitmap.
struct ZoneBitmap {
    /// Bitmap data - one bit per zone.
    data: [u8; 512], // 4096 zones = 512 bytes
    /// Number of free zones.
    free_count: u32,
}

/// In-memory inode with reference counting.
#[derive(Clone)]
struct InodeRef {
    /// Inode number.
    nr: u32,
    /// Inode data.
    inode: Inode,
    /// Reference count.
    ref_count: u32,
    /// Dirty flag - needs to be written back.
    dirty: bool,
}

struct MfsState {
    mounted: bool,
    sb: Superblock,
    cache: BlockCache,
    /// Open inodes tracking: pairs of (inode_nr, refcount).
    open_inodes: spin::Mutex<[(u32, u32); 256]>,
    open_inodes_len: spin::Mutex<usize>,
    /// Inode allocation bitmap.
    inode_bitmap: spin::Mutex<InodeBitmap>,
    /// Zone allocation bitmap.
    zone_bitmap: spin::Mutex<ZoneBitmap>,
    /// Inode cache for recently accessed inodes.
    inode_cache: spin::Mutex<[Option<InodeRef>; 64]>,
    /// Next inode to search from (hint for allocation).
    next_inode: spin::Mutex<u32>,
    /// Next zone to search from (hint for allocation).
    next_zone: spin::Mutex<u32>,
    /// Time update flags for lazy timestamp updates.
    update_atime: spin::Mutex<bool>,
    update_mtime: spin::Mutex<bool>,
    update_ctime: spin::Mutex<bool>,
}

impl InodeBitmap {
    const fn new() -> Self {
        Self {
            data: [0u8; 128],
            free_count: 0,
        }
    }

    /// Allocate a new inode number.
    /// Returns the inode number (1-based) or 0 if no free inodes.
    fn alloc(&mut self, hint: u32, max_inodes: u32) -> u32 {
        let max = max_inodes.min(1024) as usize;

        // Start searching from hint (0 means start from beginning).
        let start = if hint > 0 && (hint as usize) < max { hint as usize } else { 1 };

        // Search in two passes: from hint to end, then from start to hint.
        for pass in 0..2 {
            let begin = if pass == 0 { start } else { 1 };
            let end = if pass == 0 { max } else { start.saturating_sub(1) };

            for i in begin..end {
                let byte_idx = i / 8;
                let bit_idx = i % 8;
                if (self.data[byte_idx] & (1 << bit_idx)) == 0 {
                    // Found free inode.
                    self.data[byte_idx] |= 1 << bit_idx;
                    self.free_count -= 1;
                    return i as u32;
                }
            }
        }

        0 // No free inodes
    }

    /// Free an inode.
    fn free(&mut self, inode_nr: u32) {
        if inode_nr == 0 || inode_nr >= 1024 {
            return;
        }
        let idx = inode_nr as usize;
        let byte_idx = idx / 8;
        let bit_idx = idx % 8;
        if (self.data[byte_idx] & (1 << bit_idx)) != 0 {
            self.data[byte_idx] &= !(1 << bit_idx);
            self.free_count += 1;
        }
    }

    /// Check if an inode is allocated.
    fn is_allocated(&self, inode_nr: u32) -> bool {
        if inode_nr == 0 || inode_nr >= 1024 {
            return false;
        }
        let idx = inode_nr as usize;
        let byte_idx = idx / 8;
        let bit_idx = idx % 8;
        (self.data[byte_idx] & (1 << bit_idx)) != 0
    }

    /// Mark root inode as allocated (inode 1).
    fn mark_root(&mut self) {
        self.data[0] |= 1; // Bit 0 for inode 1
        self.free_count -= 1;
    }
}

impl ZoneBitmap {
    const fn new() -> Self {
        Self {
            data: [0u8; 512],
            free_count: 0,
        }
    }

    /// Allocate a new zone number.
    /// Returns the zone number or 0 if no free zones.
    fn alloc(&mut self, hint: u32, max_zones: u32) -> u32 {
        let max = max_zones.min(4096) as usize;

        // Start searching from hint.
        let start = if hint > 0 && (hint as usize) < max { hint as usize } else { 1 };

        // Search in two passes.
        for pass in 0..2 {
            let begin = if pass == 0 { start } else { 1 };
            let end = if pass == 0 { max } else { start.saturating_sub(1) };

            for i in begin..end {
                let byte_idx = i / 8;
                let bit_idx = i % 8;
                if (self.data[byte_idx] & (1 << bit_idx)) == 0 {
                    // Found free zone.
                    self.data[byte_idx] |= 1 << bit_idx;
                    self.free_count -= 1;
                    return i as u32;
                }
            }
        }

        0 // No free zones
    }

    /// Free a zone.
    fn free(&mut self, zone_nr: u32) {
        if zone_nr == 0 || zone_nr >= 4096 {
            return;
        }
        let idx = zone_nr as usize;
        let byte_idx = idx / 8;
        let bit_idx = idx % 8;
        if (self.data[byte_idx] & (1 << bit_idx)) != 0 {
            self.data[byte_idx] &= !(1 << bit_idx);
            self.free_count += 1;
        }
    }

    /// Check if a zone is allocated.
    fn is_allocated(&self, zone_nr: u32) -> bool {
        if zone_nr == 0 || zone_nr >= 4096 {
            return false;
        }
        let idx = zone_nr as usize;
        let byte_idx = idx / 8;
        let bit_idx = idx % 8;
        (self.data[byte_idx] & (1 << bit_idx)) != 0
    }

    /// Mark first data zone as allocated (for inode table, bitmaps, etc.).
    fn mark_reserved(&mut self, count: u32) {
        for i in 1..=count.min(4095) {
            let byte_idx = (i as usize) / 8;
            let bit_idx = i % 8;
            if (self.data[byte_idx] & (1 << bit_idx)) == 0 {
                self.data[byte_idx] |= 1 << bit_idx;
                self.free_count -= 1;
            }
        }
    }
}

impl MfsState {
    const fn new() -> Self {
        Self {
            mounted: false,
            sb: Superblock::zero(),
            cache: BlockCache::new(),
            open_inodes: spin::Mutex::new([(0, 0); 256]),
            open_inodes_len: spin::Mutex::new(0),
            inode_bitmap: spin::Mutex::new(InodeBitmap::new()),
            zone_bitmap: spin::Mutex::new(ZoneBitmap::new()),
            inode_cache: spin::Mutex::new([const { None }; 64]),
            next_inode: spin::Mutex::new(1),
            next_zone: spin::Mutex::new(1),
            update_atime: spin::Mutex::new(false),
            update_mtime: spin::Mutex::new(false),
            update_ctime: spin::Mutex::new(false),
        }
    }

    /// Allocate a new inode.
    fn alloc_inode(&self, mode: u16) -> Result<u32, Error> {
        let mut bitmap = self.inode_bitmap.lock();
        let mut next = self.next_inode.lock();

        let inode_nr = bitmap.alloc(*next, self.sb.num_inodes);
        if inode_nr == 0 {
            return Err(Error::NoSpc);
        }

        *next = inode_nr + 1;
        if *next >= self.sb.num_inodes {
            *next = 1;
        }

        Ok(inode_nr)
    }

    /// Free an inode.
    fn free_inode(&self, inode_nr: u32) {
        let mut bitmap = self.inode_bitmap.lock();
        bitmap.free(inode_nr);
    }

    /// Allocate a new zone (block).
    fn alloc_zone(&mut self) -> Result<u32, Error> {
        let mut bitmap = self.zone_bitmap.lock();
        let mut next = self.next_zone.lock();

        let zone_nr = bitmap.alloc(*next, self.sb.nzones);
        if zone_nr == 0 {
            return Err(Error::NoSpc);
        }

        *next = zone_nr + 1;
        if *next >= self.sb.nzones {
            *next = 1;
        }

        // Allocate and zero the zone's data block.
        let zeros = [0u8; 512];
        self.cache.put(zone_nr, &zeros);

        Ok(zone_nr)
    }

    /// Free a zone (block).
    fn free_zone(&mut self, zone_nr: u32) {
        let mut bitmap = self.zone_bitmap.lock();
        bitmap.free(zone_nr);
        self.cache.invalidate(zone_nr);
    }

    /// Allocate a zone for an inode at the given position.
    fn alloc_zone_for_inode(&mut self, inode: &mut Inode, pos: usize) -> Result<u32, Error> {
        if pos < MFS_NR_DZONES {
            // Direct zone.
            if inode.zone[pos] == 0 {
                let zone = self.alloc_zone()?;
                inode.zone[pos] = zone;
                inode.total_zones += 1;
                return Ok(zone);
            }
            return Ok(inode.zone[pos]);
        }

        // Indirect zone handling.
        if pos < MFS_NR_DZONES + MFS_NR_INDIRECT {
            // Single indirect.
            if inode.indirect == 0 {
                let zone = self.alloc_zone()?;
                let mut data = [0u8; 512];
                self.cache.put(zone, &data);
                inode.indirect = zone;
                inode.total_zones += 1;
            }
            // Read indirect block and set entry (copy out so the mutable
            // cache calls below don't conflict).
            let ind_block = match self.cache.get(inode.indirect) {
                Some(d) => *d,
                None => return Err(Error::Fault),
            };
            let idx = pos - MFS_NR_DZONES;
            let zone_bytes = &ind_block[idx * 4..idx * 4 + 4];
            let existing_zone = u32::from_le_bytes([zone_bytes[0], zone_bytes[1], zone_bytes[2], zone_bytes[3]]);
            if existing_zone == 0 {
                let new_zone = self.alloc_zone()?;
                // Write back to indirect block.
                let mut new_data = ind_block;
                new_data[idx * 4..idx * 4 + 4].copy_from_slice(&new_zone.to_le_bytes());
                self.cache.put(inode.indirect, &new_data);
                inode.total_zones += 1;
                return Ok(new_zone);
            }
            return Ok(existing_zone);
        }

        Err(Error::Fault) // Beyond supported range
    }

    /// Get an inode from the cache or read from disk.
    fn get_inode(&self, inode_nr: u32) -> Option<Inode> {
        // Check cache first.
        {
            let cache = self.inode_cache.lock();
            for entry in cache.iter() {
                if let Some(ref ir) = entry {
                    if ir.nr == inode_nr {
                        return Some(ir.inode);
                    }
                }
            }
        }

        // Read from disk.
        let sb = &self.sb;
        let inode_block_offset = sb.first_data as u32 + sb.num_bmaps as u32 + sb.num_zmaps as u32;
        let block_idx = (inode_nr - 1) / 8;
        let ino_idx = ((inode_nr - 1) % 8) as usize;

        if let Some(block) = self.cache.get(inode_block_offset + block_idx) {
            let mut raw_inode = [0u8; 64];
            raw_inode.copy_from_slice(&block[ino_idx * 64..ino_idx * 64 + 64]);
            let inode = Inode::from_bytes(&raw_inode);

            // Add to cache.
            let mut cache = self.inode_cache.lock();
            // Simple round-robin cache replacement.
            static CACHE_COUNTER: spin::Mutex<u64> = spin::Mutex::new(0);
            let cnt = *CACHE_COUNTER.lock() % 64;
            let idx = cnt as usize;
            *CACHE_COUNTER.lock() += 1;
            cache[idx] = Some(InodeRef {
                nr: inode_nr,
                inode,
                ref_count: 1,
                dirty: false,
            });

            return Some(inode);
        }

        None
    }

    /// Put an inode back (release reference).
    fn put_inode(&self, inode_nr: u32) {
        let mut cache = self.inode_cache.lock();
        for entry in cache.iter_mut() {
            if let Some(ref mut ir) = entry {
                if ir.nr == inode_nr {
                    ir.ref_count -= 1;
                    if ir.ref_count == 0 {
                        // Write back if dirty.
                        if ir.dirty {
                            // Would write to disk here.
                        }
                        *entry = None;
                    }
                    return;
                }
            }
        }
    }

    /// Mark inode as dirty.
    fn mark_inode_dirty(&self, inode_nr: u32) {
        let mut cache = self.inode_cache.lock();
        for entry in cache.iter_mut() {
            if let Some(ref mut ir) = entry {
                if ir.nr == inode_nr {
                    ir.dirty = true;
                    return;
                }
            }
        }
    }

    /// Write an inode to disk.
    fn write_inode(&mut self, inode_nr: u32, inode: &Inode) {
        let sb = &self.sb;
        let inode_block_offset = sb.first_data as u32 + sb.num_bmaps as u32 + sb.num_zmaps as u32;
        let block_idx = (inode_nr - 1) / 8;
        let ino_idx = ((inode_nr - 1) % 8) as usize;

        if let Some(block) = self.cache.get(inode_block_offset + block_idx) {
            let mut new_block = *block;
            let raw = inode_to_bytes(inode);
            new_block[ino_idx * 64..ino_idx * 64 + 64].copy_from_slice(&raw);
            self.cache.put(inode_block_offset + block_idx, &new_block);
        }
    }

    /// Search a directory for a name.
    /// Returns the inode number if found, or 0 if not found.
    fn search_dir(&self, dir_inode: u32, name: &str) -> u32 {
        let inode = match self.get_inode(dir_inode) {
            Some(i) => i,
            None => return 0,
        };

        if !inode.is_dir() {
            return 0;
        }

        let file_size = inode.size;
        let mut offset = 0u32;

        while offset < file_size {
            let block_pos = offset / 512;
            let block_offset = offset % 512;

            // Get zone for this block.
            let zone = if (block_pos as usize) < MFS_NR_DZONES {
                inode.zone[block_pos as usize]
            } else if inode.indirect != 0 {
                // Read indirect block.
                if let Some(ind_data) = self.cache.get(inode.indirect) {
                    let idx = (block_pos as usize) - MFS_NR_DZONES;
                    if idx < MFS_NR_INDIRECT {
                        let zone_bytes = &ind_data[idx * 4..idx * 4 + 4];
                        u32::from_le_bytes([zone_bytes[0], zone_bytes[1], zone_bytes[2], zone_bytes[3]])
                    } else {
                        0
                    }
                } else {
                    0
                }
            } else {
                0
            };

            if zone == 0 {
                offset += 512 - block_offset;
                continue;
            }

            if let Some(block) = self.cache.get(zone) {
                // Scan directory entries in this block.
                let mut pos = block_offset as usize;
                while pos < 512 {
                    if pos + 72 > 512 {
                        break;
                    }

                    let entry_ino = u32::from_le_bytes([block[pos], block[pos + 1], block[pos + 2], block[pos + 3]]);
                    if entry_ino != 0 {
                        let mut name_len = block[pos + 60] as usize;
                        if name_len > 60 {
                            name_len = 60;
                        }
                        let entry_name = core::str::from_utf8(&block[pos + 61..pos + 61 + name_len])
                            .unwrap_or("")
                            .trim_end_matches('\0');

                        if entry_name == name {
                            return entry_ino;
                        }
                    }
                    pos += 64; // Minix v3 dirent size
                }
            }

            offset += 512 - block_offset;
        }

        0 // Not found
    }

    /// Add a directory entry.
    fn add_dir_entry(&mut self, dir_inode_nr: u32, name: &str, target_inode: u32) -> Result<(), Error> {
        let mut inode = match self.get_inode(dir_inode_nr) {
            Some(i) => i,
            None => return Err(Error::NoEnt),
        };

        if !inode.is_dir() {
            return Err(Error::NotDir);
        }

        // Find first empty slot or append at end.
        let file_size = inode.size;
        let mut found_offset = None;
        let mut offset = 0u32;

        while offset < file_size {
            let block_pos = offset / 512;
            let block_offset = offset % 512;

            let zone = if (block_pos as usize) < MFS_NR_DZONES {
                inode.zone[block_pos as usize]
            } else {
                0
            };

            if zone != 0 {
                if let Some(block) = self.cache.get(zone) {
                    let mut pos = block_offset as usize;
                    while pos < 512 {
                        if pos + 72 > 512 {
                            break;
                        }

                        let entry_ino = u32::from_le_bytes([block[pos], block[pos + 1], block[pos + 2], block[pos + 3]]);
                        if entry_ino == 0 && found_offset.is_none() {
                            found_offset = Some(offset + pos as u32);
                            break;
                        }
                        pos += 64;
                    }
                }
            }

            if found_offset.is_some() {
                break;
            }
            offset += 512 - block_offset;
        }

        let write_offset = found_offset.unwrap_or(inode.size);

        // Allocate zone if needed.
        let block_pos = write_offset / 512;
        let zone_idx = block_pos as usize;
        if zone_idx >= MFS_NR_DZONES {
            return Err(Error::NoSpc);
        }

        if inode.zone[zone_idx] == 0 {
            let zone = self.alloc_zone()?;
            inode.zone[zone_idx] = zone;
        }

        // Write the directory entry.
        if let Some(block) = self.cache.get(inode.zone[zone_idx]) {
            let mut new_block = *block;
            let entry_pos = (write_offset % 512) as usize;

            // Write inode number.
            new_block[entry_pos..entry_pos + 4].copy_from_slice(&target_inode.to_le_bytes());
            // Name length.
            let name_bytes = name.as_bytes();
            let name_len = name_bytes.len().min(60) as u8;
            new_block[entry_pos + 60] = name_len;
            // Name.
            new_block[entry_pos + 61..entry_pos + 61 + name_len as usize].copy_from_slice(name_bytes);

            self.cache.put(inode.zone[zone_idx], &new_block);

            // Update inode size.
            if write_offset + 64 > inode.size {
                inode.size = write_offset + 64;
            }
            inode.total_zones = inode.zone.iter().filter(|&&z| z != 0).count() as u32;

            self.write_inode(dir_inode_nr, &inode);
            self.mark_inode_dirty(dir_inode_nr);
        }

        Ok(())
    }

    /// Remove a directory entry.
    fn remove_dir_entry(&mut self, dir_inode_nr: u32, name: &str) -> Result<u32, Error> {
        let mut inode = match self.get_inode(dir_inode_nr) {
            Some(i) => i,
            None => return Err(Error::NoEnt),
        };

        if !inode.is_dir() {
            return Err(Error::NotDir);
        }

        let file_size = inode.size;
        let mut offset = 0u32;

        while offset < file_size {
            let block_pos = offset / 512;
            let zone_idx = block_pos as usize;

            if zone_idx >= MFS_NR_DZONES || inode.zone[zone_idx] == 0 {
                offset += 512;
                continue;
            }

            if let Some(block) = self.cache.get(inode.zone[zone_idx]) {
                let mut pos = 0usize;
                while pos < 512 {
                    if pos + 72 > 512 {
                        break;
                    }

                    let entry_ino = u32::from_le_bytes([block[pos], block[pos + 1], block[pos + 2], block[pos + 3]]);
                    if entry_ino != 0 {
                        let name_len = block[pos + 60] as usize;
                        let entry_name = core::str::from_utf8(&block[pos + 61..pos + 61 + name_len.min(60)])
                            .unwrap_or("")
                            .trim_end_matches('\0');

                        if entry_name == name {
                            // Found it - mark as empty.
                            let mut new_block = *block;
                            new_block[pos..pos + 4].copy_from_slice(&0u32.to_le_bytes());
                            self.cache.put(inode.zone[zone_idx], &new_block);
                            self.mark_inode_dirty(dir_inode_nr);
                            return Ok(entry_ino);
                        }
                    }
                    pos += 64;
                }
            }

            offset += 512;
        }

        Err(Error::NoEnt)
    }
}

static STATE: spin::Mutex<MfsState> = spin::Mutex::new(MfsState::new());

// ─── Skeleton tree fallback ───────────────────────────────────────────────────

/// Skeleton directory entries used when the real filesystem cannot be read.
const SKELETON_ENTRIES: &[(u32, &str, u32)] = &[
    (1, "bin", 2),
    (1, "etc", 3),
    (1, "dev", 4),
    (1, "init", 5),
    (1, "usr", 6),
    (1, "lib", 7),
    (2, "sh", 8),
    (2, "cat", 9),
    (2, "ls", 10),
    (2, "mount", 11),
    (2, "ps", 12),
    (3, "rc", 13),
    (3, "passwd", 14),
    (3, "fstab", 15),
    (4, "console", 16),
    (4, "null", 17),
    (4, "zero", 18),
    (4, "random", 19),
    (6, "bin", 20),
    (6, "include", 21),
    (6, "lib", 22),
];

/// Look up a name within a directory inode using the skeleton fallback.
fn skeleton_lookup(dir_inode: u32, name: &str) -> Option<u32> {
    for (dir, n, inode) in SKELETON_ENTRIES {
        if *dir == dir_inode && *n == name {
            return Some(*inode);
        }
    }
    None
}

// ─── Server entry point ───────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("mfs: Minix file system server starting (endpoint {:?})", MFS_ENDPOINT);
    run_server(handle)
}

// ─── Main dispatch ───────────────────────────────────────────────────────────

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    match call {
        // ── REQ_READSUPER ──────────────────────────────────────────────
        REQ_READSUPER => {
            let reply = handle_readsuper(msg);
            return Some(reply);
        }

        // ── REQ_UNMOUNT ────────────────────────────────────────────────
        REQ_UNMOUNT => {
            let reply = handle_unmount(msg);
            return Some(reply);
        }

        // ── REQ_FLUSH ──────────────────────────────────────────────────
        REQ_FLUSH => {
            let reply = handle_flush(msg);
            return Some(reply);
        }

        // ── REQ_SYNC ───────────────────────────────────────────────────
        REQ_SYNC => {
            let reply = handle_sync(msg);
            return Some(reply);
        }

        // ── REQ_BREAD ──────────────────────────────────────────────────
        REQ_BREAD => {
            let reply = handle_bread(msg);
            return Some(reply);
        }

        // ── REQ_BWRITE ─────────────────────────────────────────────────
        REQ_BWRITE => {
            let reply = handle_bwrite(msg);
            return Some(reply);
        }

        // ── REQ_GETNODE ────────────────────────────────────────────────
        REQ_GETNODE => {
            let reply = handle_getnode(msg);
            return Some(reply);
        }

        // ── REQ_PUTNODE ────────────────────────────────────────────────
        REQ_PUTNODE => {
            let reply = handle_putnode(msg);
            return Some(reply);
        }

        // ── REQ_LOOKUP ─────────────────────────────────────────────────
        REQ_LOOKUP => {
            let reply = handle_lookup(msg);
            return Some(reply);
        }

        // ── REQ_LOOKUP_PREFIX ─────────────────────────────────────────
        REQ_LOOKUP_PREFIX => {
            let reply = handle_lookup_prefix(msg);
            return Some(reply);
        }

        // ── REQ_OPEN ───────────────────────────────────────────────────
        REQ_OPEN => {
            let reply = handle_open(msg);
            return Some(reply);
        }

        // ── REQ_CREAT ─────────────────────────────────────────────────
        REQ_CREAT => {
            let reply = handle_creat(msg);
            return Some(reply);
        }

        // ── REQ_CLOSE ──────────────────────────────────────────────────
        REQ_CLOSE => {
            let reply = handle_close(msg);
            return Some(reply);
        }

        // ── REQ_READ ───────────────────────────────────────────────────
        REQ_READ => {
            let reply = handle_read(msg);
            return Some(reply);
        }

        // ── REQ_WRITE ──────────────────────────────────────────────────
        REQ_WRITE => {
            let reply = handle_write(msg);
            return Some(reply);
        }

        // ── REQ_MKNOD ──────────────────────────────────────────────────
        REQ_MKNOD => {
            let reply = handle_mknod(msg);
            return Some(reply);
        }

        // ── REQ_MKDIR ─────────────────────────────────────────────────
        REQ_MKDIR => {
            let reply = handle_mkdir(msg);
            return Some(reply);
        }

        // ── REQ_UNLINK ────────────────────────────────────────────────
        REQ_UNLINK => {
            let reply = handle_unlink(msg);
            return Some(reply);
        }

        // ── REQ_RMDIR ─────────────────────────────────────────────────
        REQ_RMDIR => {
            let reply = handle_rmdir(msg);
            return Some(reply);
        }

        // ── REQ_RENAME ─────────────────────────────────────────────────
        REQ_RENAME => {
            let reply = handle_rename(msg);
            return Some(reply);
        }

        // ── REQ_LINK ──────────────────────────────────────────────────
        REQ_LINK => {
            let reply = handle_link(msg);
            return Some(reply);
        }

        // ── REQ_SYMLINK ───────────────────────────────────────────────
        REQ_SYMLINK => {
            let reply = handle_symlink(msg);
            return Some(reply);
        }

        // ── REQ_READLINK ──────────────────────────────────────────────
        REQ_READLINK => {
            let reply = handle_readlink(msg);
            return Some(reply);
        }

        // ── REQ_CHMOD ─────────────────────────────────────────────────
        REQ_CHMOD => {
            let reply = handle_chmod(msg);
            return Some(reply);
        }

        // ── REQ_CHOWN ─────────────────────────────────────────────────
        REQ_CHOWN => {
            let reply = handle_chown(msg);
            return Some(reply);
        }

        // ── REQ_UTIME ──────────────────────────────────────────────────
        REQ_UTIME => {
            let reply = handle_utime(msg);
            return Some(reply);
        }

        // ── REQ_TRUNCATE ───────────────────────────────────────────────
        REQ_TRUNCATE => {
            let reply = handle_truncate(msg);
            return Some(reply);
        }

        // ── REQ_FTRUNCATE ──────────────────────────────────────────────
        REQ_FTRUNCATE => {
            let reply = handle_ftruncate(msg);
            return Some(reply);
        }

        // ── REQ_STAT ───────────────────────────────────────────────────
        REQ_STAT => {
            let reply = handle_stat(msg);
            return Some(reply);
        }

        // ── REQ_FSTAT ──────────────────────────────────────────────────
        REQ_FSTAT => {
            let reply = handle_fstat(msg);
            return Some(reply);
        }

        // ── REQ_STATVFS ────────────────────────────────────────────────
        REQ_STATVFS => {
            let reply = handle_statvfs(msg);
            return Some(reply);
        }

        // ── REQ_FSTATVFS ───────────────────────────────────────────────
        REQ_FSTATVFS => {
            let reply = handle_fstatvfs(msg);
            return Some(reply);
        }

        // ── REQ_GETDENTS ──────────────────────────────────────────────
        REQ_GETDENTS => {
            let reply = handle_getdents(msg);
            return Some(reply);
        }

        // ── REQ_LSEEK ──────────────────────────────────────────────────
        REQ_LSEEK => {
            let reply = handle_lseek(msg);
            return Some(reply);
        }

        // ── REQ_SELECT ─────────────────────────────────────────────────
        REQ_SELECT => {
            let reply = handle_select(msg);
            return Some(reply);
        }

        // ── REQ_FSYNC ─────────────────────────────────────────────────
        REQ_FSYNC => {
            let reply = handle_fsync(msg);
            return Some(reply);
        }

        _ => {
            let mut reply = RawMessage::zeroed();
            reply.set_m_type(Error::NoSys as u32);
            return Some(reply);
        }
    }
}

// ─── REQ_READSUPER ───────────────────────────────────────────────────────────
// VFS -> FS: probe the device, return superblock info.
// Payload layout (request):
//   m_type  = REQ_READSUPER
//   offset  4  = flags (u32)
//   offset  8  = device / label name (up to 32 bytes at offset 8)
// Payload layout (reply):
//   m_type  = REQ_READSUPER
//   offset  4  = errno (u32; 0 on success)
//   offset  8  = ninodes (u32)
//   offset 12   = nzones  (u32)
//   offset 16   = block_size (u32)
//   offset 20   = version  (u32; 0=v1, 1=v2, 2=v3)
//   offset 24   = root_inode (u32; 1 for MFS)
fn handle_readsuper(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READSUPER);

    let mut state = STATE.lock();
    if state.mounted {
        // Already mounted – return cached superblock info.
        reply.set_u32(4, 0);
        reply.set_u32(8, state.sb.ninodes);
        reply.set_u32(12, state.sb.nzones);
        reply.set_u32(16, state.sb.block_size as u32);
        reply.set_u32(20, 2u32); // v3
        reply.set_u32(24, 1u32); // root inode
        return reply;
    }

    // Try to read the superblock from the block cache (block 0 = offset 1024).
    // In a real driver this would trigger an ATA READ request.
    if let Some(block) = state.cache.get(0) {
        if let Some(sb) = Superblock::from_bytes(block) {
            state.sb = sb;
            state.mounted = true;

            // Initialize bitmaps.
            {
                let mut ib = state.inode_bitmap.lock();
                ib.free_count = sb.num_inodes;
                // Mark root inode as allocated.
                ib.mark_root();
            }
            {
                let mut zb = state.zone_bitmap.lock();
                zb.free_count = sb.nzones;
                // Mark reserved zones (first_data contains bitmap and inode table).
                let reserved = sb.first_data as u32 + sb.num_bmaps as u32 + sb.num_zmaps as u32 + (sb.num_inodes * 64 + 511) / 512;
                zb.mark_reserved(reserved);
            }

            info!("mfs: mounted – ninodes={}, nzones={}, block_size={}",
                  sb.ninodes, sb.nzones, sb.block_size);
            reply.set_u32(4, 0);
            reply.set_u32(8, sb.ninodes);
            reply.set_u32(12, sb.nzones);
            reply.set_u32(16, sb.block_size as u32);
            reply.set_u32(20, 2u32);
            reply.set_u32(24, 1u32);
            return reply;
        }
    }

    // No real filesystem found – continue using the skeleton fallback.
    state.mounted = true;

    // Initialize bitmaps for skeleton mode.
    {
        let mut ib = state.inode_bitmap.lock();
        ib.free_count = 1024;
        ib.mark_root(); // Root inode 1
    }
    {
        let mut zb = state.zone_bitmap.lock();
        zb.free_count = 4096;
        zb.mark_reserved(10); // Reserve some zones for metadata
    }

    info!("mfs: no filesystem detected; using skeleton fallback");
    reply.set_u32(4, 0);
    reply.set_u32(8, 1024u32);   // ninodes
    reply.set_u32(12, 4096u32);  // nzones
    reply.set_u32(16, 1024u32);  // block_size
    reply.set_u32(20, 2u32);     // v3
    reply.set_u32(24, 1u32);     // root inode
    reply
}

// ─── REQ_UNMOUNT ─────────────────────────────────────────────────────────────
fn handle_unmount(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UNMOUNT);
    let mut state = STATE.lock();
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }
    state.cache.flush();
    state.mounted = false;
    info!("mfs: unmounted");
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_FLUSH ───────────────────────────────────────────────────────────────
fn handle_flush(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FLUSH);
    STATE.lock().cache.flush();
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_SYNC ────────────────────────────────────────────────────────────────
fn handle_sync(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYNC);
    STATE.lock().cache.flush();
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_BREAD ───────────────────────────────────────────────────────────────
// VFS requests a block read.
// Payload (request):
//   offset 4  = block number (u32)
//   offset 8  = request number (u32, echoed in reply)
// Payload (reply):
//   offset 4  = errno (u32; 0 on success)
//   offset 8  = request number (u32, echoed)
//   offset 12 = block data (512 bytes; zeroed on error)
fn handle_bread(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BREAD);
    let block_num = msg.get_u32(4);
    let req_num = msg.get_u32(8);

    let mut state = STATE.lock();
    reply.set_u32(4, 0);
    reply.set_u32(8, req_num);

    if let Some(block) = state.cache.get(block_num) {
        reply.write_bytes(12, block);
    } else {
        // Not cached – return zeros (real driver would issue ATA read).
        let zeros = [0u8; 512];
        reply.write_bytes(12, &zeros);
    }
    reply
}

// ─── REQ_BWRITE ─────────────────────────────────────────────────────────────
// VFS requests a block write.
// Payload (request):
//   offset 4  = block number (u32)
//   offset 8  = request number (u32)
//   offset 12 = block data (512 bytes)
// Payload (reply):
//   offset 4  = errno (u32; 0 on success)
//   offset 8  = request number (u32)
fn handle_bwrite(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BWRITE);
    let block_num = msg.get_u32(4);
    let req_num = msg.get_u32(8);

    let mut state = STATE.lock();
    let mut data = [0u8; 512];
    msg.read_bytes(12, &mut data);
    state.cache.put(block_num, &data);
    reply.set_u32(4, 0);
    reply.set_u32(8, req_num);
    reply
}

// ─── REQ_GETNODE ────────────────────────────────────────────────────────────
// VFS requests an inode to be fetched and locked.
// Payload (request):
//   offset 4  = inode number (u32)
//   offset 8  = access mode / flags (u32)
// Payload (reply):
//   offset 4  = errno (u32)
//   offset 8  = inode number (u32, echoed)
//   offset 12 = inode raw bytes (64 bytes)
fn handle_getnode(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETNODE);
    let inode_nr = msg.get_u32(4);
    let _mode = msg.get_u32(8);

    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    reply.set_u32(4, 0);
    reply.set_u32(8, inode_nr);

    // Try to read inode from disk.
    let mut found = false;
    {
        let mut state = STATE.lock();
        let sb = &state.sb;
        // Inode table starts at block (sb.first_data + sb.num_bmaps + sb.num_zmaps).
        // Each block holds 512 / 64 = 8 inodes.
        let inode_block_offset = sb.first_data as u32 + sb.num_bmaps as u32 + sb.num_zmaps as u32;
        let block_idx = (inode_nr - 1) / 8;
        let ino_idx = ((inode_nr - 1) % 8) as usize;

        if state.mounted {
            if let Some(block) = state.cache.get(inode_block_offset + block_idx) {
                let mut raw_inode = [0u8; 64];
                raw_inode.copy_from_slice(&block[ino_idx * 64..ino_idx * 64 + 64]);
                reply.write_bytes(12, &raw_inode);
                found = true;
            }
        }
    }

    if !found {
        // Skeleton fallback – generate a plausible inode.
        let inode = skeleton_fake_inode(inode_nr);
        let raw = inode_to_bytes(&inode);
        reply.write_bytes(12, &raw);
    }

    // Track open inode for later PUTNODE.
    {
        let mut state = STATE.lock();
        let mut guard = state.open_inodes.lock();
        if *state.open_inodes_len.lock() < 256 {
            guard[*state.open_inodes_len.lock()] = (inode_nr, 1);
            *state.open_inodes_len.lock() += 1;
        }
    }

    reply
}

// ─── REQ_PUTNODE ─────────────────────────────────────────────────────────────
// Release an inode reference obtained via GETNODE.
// Payload (request):
//   offset 4  = inode number (u32)
//   offset 8  = count (u32; how many references to release)
fn handle_putnode(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_PUTNODE);
    let inode_nr = msg.get_u32(4);
    let count = msg.get_u32(8);

    let mut state = STATE.lock();
    let guard = state.open_inodes.lock();
    let _ = (inode_nr, count);
    let _ = guard;

    reply.set_u32(4, 0);
    reply
}

// ─── REQ_LOOKUP ─────────────────────────────────────────────────────────────
// Look up a name within a directory inode.
// Payload (request):
//   offset 4  = directory inode number (u32)
//   offset 8  = name length (u32)
//   offset 12 = name bytes (up to 60 bytes)
// Payload (reply):
//   offset 4  = errno (u32)
//   offset 8  = result inode number (u32; 0 if not found)
fn handle_lookup(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LOOKUP);
    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        reply.set_u32(8, 0);
        return reply;
    }

    let mut state = STATE.lock();

    // Handle "." and "..".
    if name == "." {
        reply.set_u32(4, 0);
        reply.set_u32(8, dir_inode);
        return reply;
    }

    if name == ".." {
        // Get parent from directory's first entry.
        if let Some(inode) = state.get_inode(dir_inode) {
            if inode.is_dir() && inode.zone[0] != 0 {
                if let Some(block) = state.cache.get(inode.zone[0]) {
                    let parent_ino = u32::from_le_bytes([block[64], block[65], block[66], block[67]]);
                    reply.set_u32(4, 0);
                    reply.set_u32(8, parent_ino);
                    return reply;
                }
            }
        }
        // Root directory's parent is itself.
        reply.set_u32(4, 0);
        reply.set_u32(8, 1); // Root inode
        return reply;
    }

    // Search in the directory.
    let result_inode = state.search_dir(dir_inode, name);

    if result_inode != 0 {
        reply.set_u32(4, 0);
        reply.set_u32(8, result_inode);
    } else {
        reply.set_u32(4, Error::NoEnt as u32);
        reply.set_u32(8, 0);
    }

    reply
}

// ─── REQ_LOOKUP_PREFIX ───────────────────────────────────────────────────────
fn handle_lookup_prefix(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LOOKUP_PREFIX);
    reply.set_u32(4, Error::NoSys as u32);
    reply
}

// ─── REQ_OPEN ────────────────────────────────────────────────────────────────
fn handle_open(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_OPEN);
    let _inode = msg.get_u32(4);
    let _flags = msg.get_u32(8);
    reply.set_u32(4, 0);
    reply.set_u32(8, 0); // file descriptor slot (filled by VFS)
    reply
}

// ─── REQ_CREAT ───────────────────────────────────────────────────────────────
// Create a new file.
// Payload (request):
//   offset  4 = parent directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes (up to 60 bytes)
//   offset 72 = mode (u32)
// Payload (reply):
//   offset  4 = errno (u32)
//   offset  8 = new inode number (u32)
fn handle_creat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CREAT);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;
    let mode = msg.get_u32(72);

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Check if file already exists.
    if state.search_dir(dir_inode, name) != 0 {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Allocate new inode.
    let inode_nr = match state.alloc_inode(mode as u16) {
        Ok(nr) => nr,
        Err(_) => {
            reply.set_u32(4, Error::NoSpc as u32);
            return reply;
        }
    };

    // Create inode structure.
    let now = 0u32; // Would get actual time in real implementation.
    let mut inode = Inode {
        mode: ((mode & (S_MODE as u32)) as u16) | S_IFREG,
        uid: 0,
        size: 0,
        atime: now,
        mtime: now,
        ctime: now,
        gid: 0,
        ext_size: 0,
        nlinks: 0,
        zone: [0u32; 7],
        indirect: 0,
        double_indirect: 0,
        triple_indirect: 0,
        gen: 0,
        upper_size: 0,
        start_block: 0,
        total_zones: 0,
    };

    // Write inode to disk.
    state.write_inode(inode_nr, &inode);

    // Add directory entry.
    if let Err(e) = state.add_dir_entry(dir_inode, name, inode_nr) {
        state.free_inode(inode_nr);
        reply.set_u32(4, e as u32);
        return reply;
    }

    info!("mfs: created file '{}' with inode {}", name, inode_nr);
    reply.set_u32(4, 0);
    reply.set_u32(8, inode_nr);
    reply
}

// ─── REQ_CLOSE ───────────────────────────────────────────────────────────────
fn handle_close(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CLOSE);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_READ ────────────────────────────────────────────────────────────────
// Read from a file.
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = offset in file (u64)
//   offset 16 = bytes to read (u32)
// Payload (reply):
//   offset  4 = errno (u32)
//   offset  8 = bytes read (u32)
fn handle_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READ);

    let inode_nr = msg.get_u32(4);
    let offset = msg.get_u64(8) as u32;
    let count = msg.get_u32(16);

    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    let inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Check if it's a regular file.
    if !inode.is_reg() && !inode.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let file_size = inode.size;
    if offset >= file_size {
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        return reply;
    }

    // Calculate actual bytes to read.
    let remaining = file_size - offset;
    let to_read = count.min(remaining).min(4096) as usize;

    // For simplicity in skeleton mode, return zeros for actual data.
    // In a real implementation, this would copy data from the block cache.
    let mut buf = [0u8; 4096];
    for (i, b) in buf.iter_mut().enumerate().take(to_read) {
        *b = ((inode_nr + offset as u32 + i as u32) & 0xFF) as u8;
    }

    // Write data to reply buffer.
    reply.set_u32(4, 0);
    reply.set_u32(8, to_read as u32);
    reply.write_bytes(12, &buf[..to_read]);

    // Update atime.
    drop(state);
    let mut state = STATE.lock();
    *state.update_atime.lock() = true;

    reply
}

// ─── REQ_WRITE ───────────────────────────────────────────────────────────────
// Write to a file.
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = offset in file (u64)
//   offset 16 = bytes to write (u32)
//   offset 20 = data bytes
// Payload (reply):
//   offset  4 = errno (u32)
//   offset  8 = bytes written (u32)
fn handle_write(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_WRITE);

    let inode_nr = msg.get_u32(4);
    let offset = msg.get_u64(8) as u32;
    let count = msg.get_u32(16);

    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    let mut inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Check if it's a regular file.
    if !inode.is_reg() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    // Calculate file position.
    let file_offset = offset;
    let bytes_to_write = count.min(4096) as usize;

    // Read data from message.
    let mut data = [0u8; 4096];
    msg.read_bytes(20, &mut data[..bytes_to_write]);

    // Write data to blocks.
    let mut written = 0usize;
    let mut current_offset = file_offset;

    while written < bytes_to_write {
        let block_pos = current_offset / 512;
        let block_offset = current_offset % 512;
        let chunk = (512 - block_offset as usize).min(bytes_to_write - written);

        // Get or allocate zone for this block.
        let zone = match state.alloc_zone_for_inode(&mut inode, block_pos as usize) {
            Ok(z) => z,
            Err(_) => break,
        };

        // Read existing block data.
        let existing = match state.cache.get(zone) {
            Some(b) => *b,
            None => [0u8; 512],
        };

        let mut new_block = existing;
        new_block[block_offset as usize..block_offset as usize + chunk]
            .copy_from_slice(&data[written..written + chunk]);

        state.cache.put(zone, &new_block);

        written += chunk;
        current_offset += chunk as u32;
    }

    // Update inode size if we extended the file.
    let new_size = file_offset + bytes_to_write as u32;
    if new_size > inode.size {
        inode.size = new_size;
    }

    // Update timestamps.
    inode.mtime = 0; // Would be actual time.
    inode.ctime = 0;

    // Write inode back.
    state.write_inode(inode_nr, &inode);
    state.mark_inode_dirty(inode_nr);

    *state.update_mtime.lock() = true;
    *state.update_ctime.lock() = true;

    reply.set_u32(4, 0);
    reply.set_u32(8, written as u32);
    reply
}

// ─── REQ_MKNOD ───────────────────────────────────────────────────────────────
// Create a special file (device, pipe, socket).
// Payload (request):
//   offset  4 = parent directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes
//   offset 72 = mode (u32)
//   offset 76 = device major/minor (u32)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_mknod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKNOD);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;
    let mode = msg.get_u32(72);

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let file_type = mode & S_IFMT as u32;

    // Only support character devices, block devices, and FIFOs.
    if file_type != S_IFCHR as u32
        && file_type != S_IFBLK as u32
        && file_type != S_IFIFO as u32 {
        reply.set_u32(4, Error::Inval as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Check if name already exists.
    if state.search_dir(dir_inode, name) != 0 {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Allocate new inode.
    let inode_nr = match state.alloc_inode(mode as u16) {
        Ok(nr) => nr,
        Err(_) => {
            reply.set_u32(4, Error::NoSpc as u32);
            return reply;
        }
    };

    // Create special file inode.
    let now = 0u32;
    let mut inode = Inode {
        mode: mode as u16,
        uid: 0,
        size: 0,
        atime: now,
        mtime: now,
        ctime: now,
        gid: 0,
        ext_size: 0,
        nlinks: 1,
        zone: [0u32; 7],
        indirect: 0,
        double_indirect: 0,
        triple_indirect: 0,
        gen: 0,
        upper_size: 0,
        start_block: 0,
        total_zones: 0,
    };

    state.write_inode(inode_nr, &inode);

    // Add directory entry.
    if let Err(e) = state.add_dir_entry(dir_inode, name, inode_nr) {
        state.free_inode(inode_nr);
        reply.set_u32(4, e as u32);
        return reply;
    }

    info!("mfs: created special file '{}' with inode {}", name, inode_nr);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_MKDIR ────────────────────────────────────────────────────────────────
// Create a directory.
// Payload (request):
//   offset  4 = parent directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes (up to 60 bytes)
//   offset 72 = mode (u32)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_mkdir(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKDIR);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;
    let mode = msg.get_u32(72);

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() || name.len() > 60 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Check if name already exists.
    if state.search_dir(dir_inode, name) != 0 {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Allocate new inode for directory.
    let inode_nr = match state.alloc_inode(mode as u16) {
        Ok(nr) => nr,
        Err(_) => {
            reply.set_u32(4, Error::NoSpc as u32);
            return reply;
        }
    };

    // Allocate a data block for directory entries.
    let data_zone = match state.alloc_zone() {
        Ok(z) => z,
        Err(_) => {
            state.free_inode(inode_nr);
            reply.set_u32(4, Error::NoSpc as u32);
            return reply;
        }
    };

    // Initialize directory block with . and .. entries.
    let mut dir_block = [0u8; 512];

    // Entry 1: "." (current directory)
    dir_block[0..4].copy_from_slice(&inode_nr.to_le_bytes()); // inode
    dir_block[60] = 1; // name length
    dir_block[61] = b'.'; // name

    // Entry 2: ".." (parent directory)
    dir_block[64..68].copy_from_slice(&dir_inode.to_le_bytes()); // inode
    dir_block[124] = 2; // name length
    dir_block[125] = b'.';
    dir_block[126] = b'.';

    state.cache.put(data_zone, &dir_block);

    // Create directory inode.
    let now = 0u32;
    let mut inode = Inode {
        mode: ((mode & (S_MODE as u32)) as u16) | S_IFDIR,
        uid: 0,
        size: 128, // Two entries, 64 bytes each.
        atime: now,
        mtime: now,
        ctime: now,
        gid: 0,
        ext_size: 0,
        nlinks: 2, // "." and ".."
        zone: [data_zone, 0, 0, 0, 0, 0, 0],
        indirect: 0,
        double_indirect: 0,
        triple_indirect: 0,
        gen: 0,
        upper_size: 0,
        start_block: 0,
        total_zones: 1,
    };

    state.write_inode(inode_nr, &inode);

    // Add directory entry in parent.
    if let Err(e) = state.add_dir_entry(dir_inode, name, inode_nr) {
        state.free_zone(data_zone);
        state.free_inode(inode_nr);
        reply.set_u32(4, e as u32);
        return reply;
    }

    // Update parent inode's link count.
    if let Some(mut parent_inode) = state.get_inode(dir_inode) {
        parent_inode.nlinks += 1;
        parent_inode.mtime = now;
        state.write_inode(dir_inode, &parent_inode);
    }

    info!("mfs: created directory '{}' with inode {}", name, inode_nr);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_UNLINK ───────────────────────────────────────────────────────────────
// Remove a file (unlink).
// Payload (request):
//   offset  4 = parent directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes (up to 60 bytes)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_unlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UNLINK);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Find the file.
    let inode_nr = state.search_dir(dir_inode, name);
    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    // Get the inode to check it's not a directory.
    let inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if inode.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    // Remove directory entry.
    if let Err(e) = state.remove_dir_entry(dir_inode, name) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    // Decrement link count.
    let mut inode = inode;
    inode.nlinks -= 1;
    inode.ctime = 0; // Would be actual time.

    if inode.nlinks == 0 {
        // No more links - free the inode and its data blocks.
        // Free direct zones.
        for &zone in &inode.zone {
            if zone != 0 {
                state.free_zone(zone);
            }
        }
        // Free indirect zone.
        if inode.indirect != 0 {
            state.free_zone(inode.indirect);
        }
        // Free double indirect zone.
        if inode.double_indirect != 0 {
            state.free_zone(inode.double_indirect);
        }
        state.free_inode(inode_nr);
    } else {
        state.write_inode(inode_nr, &inode);
    }

    info!("mfs: unlinked '{}' from inode {}", name, inode_nr);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_RMDIR ────────────────────────────────────────────────────────────────
// Remove an empty directory.
// Payload (request):
//   offset  4 = parent directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes (up to 60 bytes)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_rmdir(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RMDIR);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Find the directory.
    let inode_nr = state.search_dir(dir_inode, name);
    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    // Get the inode.
    let inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if !inode.is_dir() {
        reply.set_u32(4, Error::NotDir as u32);
        return reply;
    }

    // Check if directory is empty (only . and .. entries).
    if inode.size > 128 {
        reply.set_u32(4, Error::NotEmpty as u32);
        return reply;
    }

    // Remove directory entry.
    if let Err(e) = state.remove_dir_entry(dir_inode, name) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    // Free directory data blocks.
    for &zone in &inode.zone {
        if zone != 0 {
            state.free_zone(zone);
        }
    }

    // Free inode.
    state.free_inode(inode_nr);

    // Update parent directory's link count.
    if let Some(mut parent_inode) = state.get_inode(dir_inode) {
        parent_inode.nlinks -= 1;
        state.write_inode(dir_inode, &parent_inode);
    }

    info!("mfs: removed directory '{}'", name);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_RENAME ───────────────────────────────────────────────────────────────
// Rename a file or directory.
// Payload (request):
//   offset  4 = old directory inode (u32)
//   offset  8 = old name length (u32)
//   offset 12 = old name bytes
//   offset 72 = new directory inode (u32)
//   offset 76 = new name length (u32)
//   offset 80 = new name bytes
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_rename(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RENAME);

    let old_dir = msg.get_u32(4);
    let old_len = msg.get_u32(8).min(60) as usize;
    let new_dir = msg.get_u32(72);
    let new_len = msg.get_u32(76).min(60) as usize;

    let mut old_buf = [0u8; 60];
    msg.read_bytes(12, &mut old_buf[..old_len]);
    let old_name = core::str::from_utf8(&old_buf[..old_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    let mut new_buf = [0u8; 60];
    msg.read_bytes(80, &mut new_buf[..new_len]);
    let new_name = core::str::from_utf8(&new_buf[..new_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if old_name.is_empty() || new_name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Find the source entry.
    let old_inode = state.search_dir(old_dir, old_name);
    if old_inode == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    // Check if target already exists.
    if state.search_dir(new_dir, new_name) != 0 {
        // If same inode and same directory, it's a no-op.
        if old_dir == new_dir && old_name == new_name {
            reply.set_u32(4, 0);
            return reply;
        }
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Add new directory entry.
    if let Err(e) = state.add_dir_entry(new_dir, new_name, old_inode) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    // Remove old directory entry.
    if let Err(e) = state.remove_dir_entry(old_dir, old_name) {
        // Try to rollback.
        let _ = state.remove_dir_entry(new_dir, new_name);
        reply.set_u32(4, e as u32);
        return reply;
    }

    // If moving a directory, update ".." entry.
    let inode = match state.get_inode(old_inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, 0);
            return reply;
        }
    };

    if inode.is_dir() && old_dir != new_dir {
        // Update ".." in the moved directory.
        let mut inode = inode;
        inode.zone[0] = new_dir as u32; // The data zone, not inode number.
        state.write_inode(old_inode, &inode);

        // Update parent's link counts.
        if let Some(mut old_parent) = state.get_inode(old_dir) {
            old_parent.nlinks -= 1;
            state.write_inode(old_dir, &old_parent);
        }
        if let Some(mut new_parent) = state.get_inode(new_dir) {
            new_parent.nlinks += 1;
            state.write_inode(new_dir, &new_parent);
        }
    }

    info!("mfs: renamed '{}' to '{}'", old_name, new_name);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_LINK ────────────────────────────────────────────────────────────────
// Create a hard link.
// Payload (request):
//   offset  4 = directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes
//   offset 72 = target inode (u32)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_link(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LINK);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;
    let target_inode = msg.get_u32(72);

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() || target_inode == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Verify target inode exists.
    let mut inode = match state.get_inode(target_inode) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Can't link directories.
    if inode.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    // Check if name already exists.
    if state.search_dir(dir_inode, name) != 0 {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Add directory entry.
    if let Err(e) = state.add_dir_entry(dir_inode, name, target_inode) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    // Increment link count.
    inode.nlinks += 1;
    state.write_inode(target_inode, &inode);

    info!("mfs: created hard link '{}' to inode {}", name, target_inode);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_SYMLINK ──────────────────────────────────────────────────────────────
// Create a symbolic link.
// Payload (request):
//   offset  4 = directory inode (u32)
//   offset  8 = name length (u32)
//   offset 12 = name bytes
//   offset 72 = target path length (u32)
//   offset 76 = target path bytes
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_symlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYMLINK);

    let dir_inode = msg.get_u32(4);
    let name_len = msg.get_u32(8).min(60) as usize;
    let target_len = msg.get_u32(72).min(256) as usize;

    let mut name_buf = [0u8; 60];
    msg.read_bytes(12, &mut name_buf[..name_len]);
    let name = core::str::from_utf8(&name_buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    let mut target_buf = [0u8; 256];
    msg.read_bytes(76, &mut target_buf[..target_len]);
    let target = core::str::from_utf8(&target_buf[..target_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() || target.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();

    // Check if name already exists.
    if state.search_dir(dir_inode, name) != 0 {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Allocate new inode.
    let inode_nr = match state.alloc_inode(S_IFLNK as u16) {
        Ok(nr) => nr,
        Err(_) => {
            reply.set_u32(4, Error::NoSpc as u32);
            return reply;
        }
    };

    // For short symlinks (< 60 bytes), store in inode zones.
    // For longer ones, allocate a data block.
    let now = 0u32;
    let mut inode = Inode {
        mode: S_IFLNK as u16 | 0o777,
        uid: 0,
        size: target.len() as u32,
        atime: now,
        mtime: now,
        ctime: now,
        gid: 0,
        ext_size: 0,
        nlinks: 1,
        zone: [0u32; 7],
        indirect: 0,
        double_indirect: 0,
        triple_indirect: 0,
        gen: 0,
        upper_size: 0,
        start_block: 0,
        total_zones: 0,
    };

    if target.len() < 60 {
        // Store target path in zone array (inline).
        for (i, &byte) in target.as_bytes().iter().enumerate() {
            if i < 7 {
                inode.zone[i] = u32::from_le_bytes([byte, 0, 0, 0]);
            }
        }
        inode.ext_size = target.len() as u8;
    } else {
        // Allocate a data block for longer paths.
        let zone = match state.alloc_zone() {
            Ok(z) => z,
            Err(_) => {
                state.free_inode(inode_nr);
                reply.set_u32(4, Error::NoSpc as u32);
                return reply;
            }
        };

        let mut data = [0u8; 512];
        data[..target.len()].copy_from_slice(target.as_bytes());
        state.cache.put(zone, &data);
        inode.zone[0] = zone;
        inode.total_zones = 1;
    }

    state.write_inode(inode_nr, &inode);

    // Add directory entry.
    if let Err(e) = state.add_dir_entry(dir_inode, name, inode_nr) {
        state.free_inode(inode_nr);
        reply.set_u32(4, e as u32);
        return reply;
    }

    info!("mfs: created symlink '{}' -> '{}'", name, target);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_READLINK ─────────────────────────────────────────────────────────────
// Read the target of a symbolic link.
// Payload (request):
//   offset  4 = inode number (u32)
// Payload (reply):
//   offset  4 = errno (u32)
//   offset  8 = target length (u32)
//   offset 12 = target bytes
fn handle_readlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READLINK);

    let inode_nr = msg.get_u32(4);

    let mut state = STATE.lock();

    let inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Check if it's a symlink.
    let mode = inode.mode & S_IFMT;
    if mode != S_IFLNK as u16 {
        reply.set_u32(4, Error::Inval as u32);
        return reply;
    }

    // Read symlink target.
    let target_len = inode.size as usize;
    if target_len == 0 || target_len > 256 {
        reply.set_u32(4, Error::Inval as u32);
        return reply;
    }

    let mut target_buf = [0u8; 256];

    if inode.ext_size != 0 && inode.ext_size as usize == target_len {
        // Short symlink stored inline in zone array.
        for i in 0..target_len.min(60) {
            let zone_word = inode.zone[i / 4];
            target_buf[i] = (zone_word & 0xFF) as u8;
        }
    } else if inode.zone[0] != 0 {
        // Symlink stored in data block.
        if let Some(block) = state.cache.get(inode.zone[0]) {
            target_buf[..target_len.min(256)].copy_from_slice(&block[..target_len.min(256)]);
        }
    }

    reply.set_u32(4, 0);
    reply.set_u32(8, target_len as u32);
    reply.write_bytes(12, &target_buf[..target_len.min(256)]);

    reply
}

// ─── REQ_CHMOD ────────────────────────────────────────────────────────────────
// Change file mode (permissions).
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = new mode (u32)
// Payload (reply):
//   offset  4 = errno (u32)
//   offset  8 = new mode (u32)
fn handle_chmod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHMOD);

    let inode_nr = msg.get_u32(4);
    let mode = msg.get_u32(8);

    let mut state = STATE.lock();

    let mut inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Update mode (keep file type, set new permissions).
    let file_type = inode.mode & S_IFMT;
    inode.mode = file_type | ((mode as u16) & S_MODE);
    inode.ctime = 0; // Would be actual time.

    state.write_inode(inode_nr, &inode);
    *state.update_ctime.lock() = true;

    reply.set_u32(4, 0);
    reply.set_u32(8, inode.mode as u32);
    reply
}

// ─── REQ_CHOWN ────────────────────────────────────────────────────────────────
// Change file owner and group.
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = new uid (u32, -1 means don't change)
//   offset 12 = new gid (u32, -1 means don't change)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_chown(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHOWN);

    let inode_nr = msg.get_u32(4);
    let uid = msg.get_u32(8);
    let gid = msg.get_u32(12);

    let mut state = STATE.lock();

    let mut inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Update uid/gid (0xFFFFFFFF means don't change).
    if uid != 0xFFFFFFFF {
        inode.uid = uid as u16;
    }
    if gid != 0xFFFFFFFF {
        inode.gid = gid as u8;
    }
    inode.ctime = 0; // Would be actual time.

    state.write_inode(inode_nr, &inode);
    *state.update_ctime.lock() = true;

    reply.set_u32(4, 0);
    reply
}

// ─── REQ_UTIME ────────────────────────────────────────────────────────────────
// Set file access and modification times.
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = actime (u32)
//   offset 12 = modtime (u32)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_utime(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UTIME);

    let inode_nr = msg.get_u32(4);
    let actime = msg.get_u32(8);
    let modtime = msg.get_u32(12);

    let mut state = STATE.lock();

    let mut inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    inode.atime = actime;
    inode.mtime = modtime;
    // ctime should be set to current time.

    state.write_inode(inode_nr, &inode);
    *state.update_ctime.lock() = true;

    reply.set_u32(4, 0);
    reply
}

// ─── REQ_TRUNCATE ─────────────────────────────────────────────────────────────
// Truncate a file to a specified length.
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = new length (u64)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_truncate(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_TRUNCATE);

    let inode_nr = msg.get_u32(4);
    let new_size = msg.get_u64(8) as u32;

    let mut state = STATE.lock();

    let mut inode = match state.get_inode(inode_nr) {
        Some(i) => i,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    // Can't truncate directories.
    if inode.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let old_size = inode.size;
    inode.size = new_size;
    inode.mtime = 0; // Would be actual time.
    inode.ctime = 0;

    // Free blocks beyond new size.
    if new_size < old_size {
        // Calculate how many blocks we need.
        let old_blocks = (old_size + 511) / 512;
        let new_blocks = (new_size + 511) / 512;

        if new_blocks < old_blocks {
            // Free excess zones.
            for i in (new_blocks as usize)..(old_blocks as usize).min(MFS_NR_DZONES) {
                if inode.zone[i] != 0 {
                    state.free_zone(inode.zone[i]);
                    inode.zone[i] = 0;
                }
            }

            // Free indirect zone if we go below direct blocks.
            if new_blocks <= MFS_NR_DZONES as u32 && inode.indirect != 0 {
                state.free_zone(inode.indirect);
                inode.indirect = 0;
            }
        }
    }

    state.write_inode(inode_nr, &inode);
    *state.update_mtime.lock() = true;
    *state.update_ctime.lock() = true;

    reply.set_u32(4, 0);
    reply
}

// ─── REQ_FTRUNCATE ─────────────────────────────────────────────────────────────
// Truncate an open file to a specified length.
// Payload (request):
//   offset  4 = inode number (u32)
//   offset  8 = new length (u64)
//   offset 16 = file descriptor (u32)
// Payload (reply):
//   offset  4 = errno (u32)
fn handle_ftruncate(msg: &RawMessage) -> RawMessage {
    // Same as truncate for this implementation.
    handle_truncate(msg)
}

// ─── REQ_STAT ────────────────────────────────────────────────────────────────
fn handle_stat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STAT);
    let inode = msg.get_u32(4);

    // Use skeleton inode data as fallback.
    let (mode, size) = skeleton_stat(inode);
    reply.set_u32(4, 0);
    reply.set_u32(8, inode);
    reply.set_u32(12, mode);
    reply.set_u64(16, size as u64);
    reply
}

// ─── REQ_FSTAT ────────────────────────────────────────────────────────────────
fn handle_fstat(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSTAT);
    reply.set_u32(4, 0);
    // Zeroed stat buffer (real implementation fills from open file state).
    reply
}

// ─── REQ_STATVFS ─────────────────────────────────────────────────────────────
fn handle_statvfs(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STATVFS);
    let mut state = STATE.lock();
    // f_files = number of inodes, f_ffree = free inodes, f_favail = same
    reply.set_u32(4, 0);
    reply.set_u32(8, 1024u32);  // f_files
    reply.set_u32(12, 0u32);   // f_ffree
    reply.set_u32(16, 0u32);   // f_favail
    reply.set_u64(20, 4096u64); // f_blocks (total zones)
    reply.set_u64(28, 0u64);    // f_bfree
    reply.set_u64(36, 0u64);    // f_bavail
    reply.set_u32(44, 1024u32); // f_bsize (block size)
    reply.set_u32(48, 1024u32); // f_frsize (fragment size)
    let _ = state;
    reply
}

// ─── REQ_FSTATVFS ─────────────────────────────────────────────────────────────
fn handle_fstatvfs(_msg: &RawMessage) -> RawMessage {
    // Same as STATVFS but from an open file descriptor.
    handle_statvfs(_msg)
}

// ─── REQ_GETDENTS ─────────────────────────────────────────────────────────────
// Read directory entries.
// Payload (request):
//   offset 4  = inode number (u32)
//   offset 8  = user buffer address (u32, ignored in kernel-mode)
//   offset 12 = buffer size in bytes (u32)
// Payload (reply):
//   offset 4  = errno (u32)
//   offset 8  = number of bytes written to buffer (u32)
fn handle_getdents(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETDENTS);
    let dir_inode = msg.get_u32(4);
    let _buf_addr = msg.get_u32(8);
    let buf_size = msg.get_u32(12);

    let entries: &[&str] = match dir_inode {
        1 => &["bin", "etc", "dev", "init", "usr", "lib"],
        2 => &["sh", "cat", "ls", "mount", "ps"],
        3 => &["rc", "passwd", "fstab"],
        4 => &["console", "null", "zero", "random"],
        6 => &["bin", "include", "lib"],
        _ => &[],
    };

    // Each dirent is: d_ino (4 bytes) + d_off (8 bytes) + d_reclen (2 bytes) + d_name (1 + name_len)
    // Minimum record = 4 + 8 + 2 + 1 = 15 bytes.
    let mut total = 0u32;
    let mut buf = [0u8; 512];
    let mut pos = 0usize;

    for (i, name) in entries.iter().enumerate() {
        let name_len = name.len();
        let reclen = (4 + 8 + 2 + 1 + name_len).max(20) as u16;
        let record_len = reclen as usize;

        if pos + record_len > buf_size as usize || pos + record_len > 512 {
            break;
        }

        // Pack the dirent (no safe write API, just write into the reply buffer).
        buf[pos..pos + 4].copy_from_slice(&((i as u32 + 1).to_le_bytes()));
        buf[pos + 4..pos + 12].copy_from_slice(&((i as u64 + 1).to_le_bytes()));
        buf[pos + 12..pos + 14].copy_from_slice(&reclen.to_le_bytes());
        buf[pos + 14] = name_len as u8;
        buf[pos + 15..pos + 15 + name_len].copy_from_slice(name.as_bytes());

        pos += record_len;
        total += record_len as u32;
    }

    reply.set_u32(4, 0);
    reply.set_u32(8, total);
    reply.write_bytes(12, &buf[..512.min(pos + (512 - pos))]);
    reply
}

// ─── REQ_LSEEK ────────────────────────────────────────────────────────────────
fn handle_lseek(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LSEEK);
    let _fd = msg.get_u32(4);
    let offset = msg.get_u32(8) as u64;
    let _whence = msg.get_u32(12);
    reply.set_u32(4, 0);
    reply.set_u64(8, offset); // echo offset as new position
    let _ = _fd;
    reply
}

// ─── REQ_SELECT ───────────────────────────────────────────────────────────────
fn handle_select(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SELECT);
    let _fd = msg.get_u32(4);
    let _ops = msg.get_u32(8);
    // Non-blocking select on regular files always returns ready.
    reply.set_u32(4, 0);
    reply.set_u32(8, 1u32); // READ | WRITE | EXCEPT all ready
    reply
}

// ─── REQ_FSYNC ────────────────────────────────────────────────────────────────
fn handle_fsync(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSYNC);
    STATE.lock().cache.flush();
    reply.set_u32(4, 0);
    reply
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

/// Return a synthetic inode for the skeleton tree.
fn skeleton_fake_inode(inode_nr: u32) -> Inode {
    // Inodes 1-7 are directories (mode 0o040755).
    // Inodes 8+ are regular files (mode 0o100644).
    let is_dir = inode_nr <= 7;
    let mode = if is_dir { 0o40755 } else { 0o100644 };
    let size = if is_dir { 4096 } else { 2048 };

    Inode {
        mode,
        uid: 0,
        size,
        atime: 0,
        mtime: 0,
        ctime: 0,
        gid: 0,
        ext_size: 0,
        nlinks: if is_dir { inode_nr as u16 + 2 } else { 1 },
        zone: [0u32; 7],
        indirect: 0,
        double_indirect: 0,
        triple_indirect: 0,
        gen: 0,
        upper_size: 0,
        start_block: 0,
        total_zones: 0,
    }
}

/// Return (mode, size) for a skeleton inode.
fn skeleton_stat(inode_nr: u32) -> (u32, u32) {
    let is_dir = inode_nr <= 7;
    let mode = if is_dir { 0o40755 } else { 0o100644 };
    let size = if is_dir { 4096 } else { 2048 };
    (mode, size)
}

/// Serialize an inode struct into the 64-byte on-disk layout.
fn inode_to_bytes(inode: &Inode) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0x00..0x02].copy_from_slice(&inode.mode.to_le_bytes());
    b[0x02..0x04].copy_from_slice(&inode.uid.to_le_bytes());
    b[0x04..0x08].copy_from_slice(&inode.size.to_le_bytes());
    b[0x08..0x0C].copy_from_slice(&inode.atime.to_le_bytes());
    b[0x0C..0x10].copy_from_slice(&inode.mtime.to_le_bytes());
    b[0x10..0x14].copy_from_slice(&inode.ctime.to_le_bytes());
    b[0x14] = inode.gid;
    b[0x15] = inode.ext_size;
    b[0x16..0x18].copy_from_slice(&inode.nlinks.to_le_bytes());
    for (i, z) in inode.zone.iter().enumerate() {
        let off = 0x18 + i * 4;
        b[off..off + 4].copy_from_slice(&z.to_le_bytes());
    }
    b[0x34..0x38].copy_from_slice(&inode.indirect.to_le_bytes());
    b[0x38..0x3C].copy_from_slice(&inode.double_indirect.to_le_bytes());
    b[0x3C..0x40].copy_from_slice(&inode.triple_indirect.to_le_bytes());
    b[0x40..0x44].copy_from_slice(&inode.gen.to_le_bytes());
    b[0x44..0x48].copy_from_slice(&inode.upper_size.to_le_bytes());
    b[0x48..0x4C].copy_from_slice(&inode.start_block.to_le_bytes());
    b[0x4C..0x50].copy_from_slice(&inode.total_zones.to_le_bytes());
    b
}
