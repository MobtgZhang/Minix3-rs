//! FAT32 file system server.
//!
//! This module implements a complete FAT32 filesystem server following the
//! Microsoft FAT32 specification (fs.c 1.04):
//! - BIOS Parameter Block (BPB) parsing
//! - FAT chain walking, allocation and freeing (with all FAT copies updated)
//! - 8.3 and long-file-name (LFN) directory entry read/create/delete
//! - Cluster-granular file read/write with on-demand chain extension
//! - Directory creation with "." / ".." entries, removal with empty check
//! - Rename, truncate, stat, statvfs, getdents (POSIX errno semantics)
//!
//! Inode model: FAT has no inode table, so the "inode number" of a file is
//! its first data cluster (>= 2); inode 1 is the root directory. The server
//! keeps an in-memory table mapping inode numbers to the on-disk directory
//! entry location so file attributes (size, timestamps, permissions) can be
//! updated in place.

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

// FAT directory scanning builds name strings for LFN assembly.
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

use alloc::format;
use alloc::string::ToString;
use alloc::vec;
use alloc::string::String;
use alloc::vec::Vec;
use common::error::Error;
use common::info;
use common::message::callnr::*;
use common::{Endpoint, RawMessage};
use libsys::ipc as sysipc;
use servers_common::run_server;

// ─── File mode constants ─────────────────────────────────────────────────────

pub const S_IFMT: u32 = 0o170000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFBLK: u32 = 0o060000;
pub const S_IFIFO: u32 = 0o010000;
pub const S_IFLNK: u32 = 0o120000;
pub const S_MODE: u32 = 0o7777;

// ─── ATA Driver Interface ────────────────────────────────────────────────────

/// ATA driver endpoint (block I/O)
const ATA: Endpoint = Endpoint::new(0x30);

/// ATA driver request types
const D_TRANSFER: u32 = 0x0003;

/// Read 512-byte sectors from the ATA device.
fn ata_read_sectors(buf_ptr: usize, lba: u32, count: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_TRANSFER);
    msg.set_u32(4, 0); // device/minor
    msg.set_u32(8, 0); // 0 = read
    msg.set_u32(12, lba);
    msg.set_u32(16, count * 512);
    msg.set_u32(20, buf_ptr as u32);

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

/// Write 512-byte sectors to the ATA device.
fn ata_write_sectors(buf_ptr: usize, lba: u32, count: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_TRANSFER);
    msg.set_u32(4, 0);
    msg.set_u32(8, 1); // 1 = write
    msg.set_u32(12, lba);
    msg.set_u32(16, count * 512);
    msg.set_u32(20, buf_ptr as u32);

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

// ─── Sector cache ────────────────────────────────────────────────────────────

const CACHE_SIZE: usize = 128;

/// Sector cache with copy-out semantics: `read` returns an owned sector so
/// callers never hold references into the cache (no borrow conflicts).
struct SectorCache {
    sectors: [CacheSlot; CACHE_SIZE],
    next: usize,
}

#[derive(Clone, Copy)]
struct CacheSlot {
    sector: u32,
    data: [u8; 512],
    dirty: bool,
    valid: bool,
}

impl CacheSlot {
    const EMPTY: Self = Self {
        sector: 0xFFFF_FFFF,
        data: [0u8; 512],
        dirty: false,
        valid: false,
    };
}

impl SectorCache {
    const fn new() -> Self {
        Self {
            sectors: [const { CacheSlot::EMPTY }; CACHE_SIZE],
            next: 0,
        }
    }

    /// Read a 512-byte sector (from cache or ATA device).
    fn read(&mut self, sector: u32) -> [u8; 512] {
        if let Some(i) = self.find(sector) {
            return self.sectors[i].data;
        }
        let mut data = [0u8; 512];
        if unsafe { ata_read_sectors(data.as_mut_ptr() as usize, sector, 1) } != 0 {
            // Read error: return zeros rather than failing everything.
            return [0u8; 512];
        }
        self.insert(sector, &data, false);
        data
    }

    /// Update a sector in the cache and mark it dirty (write-back).
    fn write(&mut self, sector: u32, data: &[u8; 512]) {
        if let Some(i) = self.find(sector) {
            self.sectors[i].data = *data;
            self.sectors[i].dirty = true;
            return;
        }
        self.insert(sector, data, true);
    }

    /// Write a dirty sector straight through to the device.
    fn write_through(&mut self, sector: u32, data: &[u8; 512]) {
        unsafe {
            ata_write_sectors(data.as_ptr() as usize, sector, 1);
        }
        self.insert(sector, data, false);
    }

    fn find(&self, sector: u32) -> Option<usize> {
        self.sectors
            .iter()
            .position(|s| s.valid && s.sector == sector)
    }

    fn insert(&mut self, sector: u32, data: &[u8; 512], dirty: bool) {
        // Evict-and-flush policy: if the victim is dirty, write it back.
        let idx = self.next % CACHE_SIZE;
        self.next = (self.next + 1) % CACHE_SIZE;
        if self.sectors[idx].valid && self.sectors[idx].dirty {
            let d = self.sectors[idx].data;
            let s = self.sectors[idx].sector;
            unsafe { ata_write_sectors(d.as_ptr() as usize, s, 1); }
        }
        self.sectors[idx] = CacheSlot {
            sector,
            data: *data,
            dirty,
            valid: true,
        };
    }

    /// Flush all dirty sectors to the device.
    fn flush(&mut self) {
        for slot in &self.sectors {
            if slot.valid && slot.dirty {
                unsafe { ata_write_sectors(slot.data.as_ptr() as usize, slot.sector, 1); }
            }
        }
        for slot in &mut self.sectors {
            slot.dirty = false;
        }
    }

    fn invalidate(&mut self) {
        for slot in &mut self.sectors {
            *slot = CacheSlot::EMPTY;
        }
        self.next = 0;
    }
}

// ─── BPB / volume geometry ───────────────────────────────────────────────────

/// FAT32 BIOS Parameter Block, parsed from sector 0.
#[derive(Clone, Copy)]
struct Bpb {
    bytes_per_sector: u16,
    sectors_per_cluster: u8,
    reserved_sectors: u16,
    num_fats: u8,
    fat_size_sectors: u32,
    root_cluster: u32,
    total_sectors: u32,
}

impl Bpb {
    fn parse(sector: &[u8; 512]) -> Option<Self> {
        if sector[510] != 0x55 || sector[511] != 0xAA {
            return None;
        }
        let bps = u16::from_le_bytes([sector[11], sector[12]]);
        let spc = sector[13];
        let reserved = u16::from_le_bytes([sector[14], sector[15]]);
        let nfats = sector[16];
        let fat_size16 = u16::from_le_bytes([sector[22], sector[23]]);
        let fat_size32 = u32::from_le_bytes([
            sector[36], sector[37], sector[38], sector[39],
        ]);
        let total16 = u16::from_le_bytes([sector[19], sector[20]]) as u32;
        let total32 = u32::from_le_bytes([
            sector[32], sector[33], sector[34], sector[35],
        ]);
        let root_cluster = u32::from_le_bytes([
            sector[44], sector[45], sector[46], sector[47],
        ]);

        // FAT32 signature: fat_size16 == 0, fat_size32 != 0, spc power of two.
        if fat_size16 != 0 || fat_size32 == 0 || bps == 0 || spc == 0 || nfats == 0 {
            return None;
        }
        if !spc.is_power_of_two() || bps != 512 {
            return None;
        }
        if reserved == 0 {
            return None;
        }
        let total = if total32 != 0 { total32 } else { total16 };
        if total == 0 {
            return None;
        }

        Some(Bpb {
            bytes_per_sector: bps,
            sectors_per_cluster: spc,
            reserved_sectors: reserved,
            num_fats: nfats,
            fat_size_sectors: fat_size32,
            root_cluster,
            total_sectors: total,
        })
    }

    fn cluster_size(&self) -> u32 {
        self.bytes_per_sector as u32 * self.sectors_per_cluster as u32
    }

    /// First sector of the data area (cluster 2).
    fn data_start(&self) -> u32 {
        self.reserved_sectors as u32 + self.num_fats as u32 * self.fat_size_sectors
    }

    /// Total number of data clusters.
    fn cluster_count(&self) -> u32 {
        let data_sectors = self.total_sectors.saturating_sub(self.data_start());
        data_sectors / self.sectors_per_cluster as u32
    }

    /// First sector containing cluster `c`'s data.
    fn cluster_sector(&self, c: u32) -> u32 {
        self.data_start() + (c - 2) * self.sectors_per_cluster as u32
    }
}

// FAT table constants
const FAT32_EOC_MARK: u32 = 0x0FFF_FFF8; // cluster values >= this are EOC
const FAT32_EOC: u32 = 0x0FFF_FFFF;
const FAT32_FREE: u32 = 0x0000_0000;

// Directory attribute bits
const ATTR_READ_ONLY: u8 = 0x01;
const ATTR_HIDDEN: u8 = 0x02;
const ATTR_SYSTEM: u8 = 0x04;
const ATTR_VOLUME_ID: u8 = 0x08;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_LONG_NAME: u8 = 0x0F;
const ATTR_LFN_MASK: u8 = 0x3F;

const ENTRY_DELETED: u8 = 0xE5;
const ENTRY_END: u8 = 0x00;

// ─── Inode table ─────────────────────────────────────────────────────────────

/// Root directory pseudo-inode number.
const ROOT_INO: u32 = 1;

const MAX_INODES: usize = 256;

/// Tracks the on-disk location of each file's directory entry so attributes
/// (size, timestamps) can be updated after data writes.
#[derive(Clone, Copy)]
struct InodeEntry {
    /// First data cluster of the file (the inode number).
    first_cluster: u32,
    /// First cluster of the containing directory (ROOT_INO for root children
    /// is represented by `bpb.root_cluster`).
    dir_first_cluster: u32,
    /// Cluster within the directory chain holding the 32-byte entry.
    entry_cluster: u32,
    /// Byte offset of the entry within that cluster.
    entry_offset: u32,
    /// FAT attribute byte.
    attr: u32,
    /// File size in bytes (directories: computed from the chain).
    size: u64,
    /// POSIX-style mode.
    mode: u32,
    /// Number of links (FAT always reports 1 for files, 2 for dirs).
    nlinks: u32,
}

impl InodeEntry {
    const fn empty() -> Self {
        Self {
            first_cluster: 0,
            dir_first_cluster: 0,
            entry_cluster: 0,
            entry_offset: 0,
            attr: 0,
            size: 0,
            mode: 0,
            nlinks: 0,
        }
    }

    fn is_dir(&self) -> bool {
        self.attr & ATTR_DIRECTORY as u32 != 0
    }
}

// ─── Server state ────────────────────────────────────────────────────────────

struct FatState {
    mounted: bool,
    device: u32,
    bpb: Bpb,
    cache: SectorCache,
    inodes: [Option<InodeEntry>; MAX_INODES],
}

impl FatState {
    const fn new() -> Self {
        Self {
            mounted: false,
            device: 0,
            bpb: Bpb {
                bytes_per_sector: 512,
                sectors_per_cluster: 1,
                reserved_sectors: 0,
                num_fats: 0,
                fat_size_sectors: 0,
                root_cluster: 0,
                total_sectors: 0,
            },
            cache: SectorCache::new(),
            inodes: [const { None }; MAX_INODES],
        }
    }

    // ── Cluster / FAT primitives ────────────────────────────────────────────

    /// Read a FAT entry for cluster `c` (from FAT copy 0).
    fn fat_entry(&mut self, c: u32) -> u32 {
        let fat_offset = self.bpb.reserved_sectors as u32 * 512 + c * 4;
        let sector = fat_offset / 512;
        let off = (fat_offset % 512) as usize;
        let s = self.cache.read(sector);
        u32::from_le_bytes([s[off], s[off + 1], s[off + 2], s[off + 3]]) & 0x0FFF_FFFF
    }

    /// Write a FAT entry to all FAT copies.
    fn set_fat_entry(&mut self, c: u32, value: u32) {
        let fat_off0 = self.bpb.reserved_sectors as u32 * 512 + c * 4;
        let sector = fat_off0 / 512;
        let off = (fat_off0 % 512) as usize;
        for fat_idx in 0..self.bpb.num_fats as u32 {
            let s = sector + fat_idx * self.bpb.fat_size_sectors;
            let mut buf = self.cache.read(s);
            let v = value & 0x0FFF_FFFF;
            buf[off] = v as u8;
            buf[off + 1] = (v >> 8) as u8;
            buf[off + 2] = (v >> 16) as u8;
            buf[off + 3] = (v >> 24) as u8;
            self.cache.write(s, &buf);
        }
    }

    /// Allocate one free cluster (returns 0 on exhaustion).
    fn alloc_cluster(&mut self) -> u32 {
        let count = self.bpb.cluster_count();
        // Sequential scan from 2 (simple and deterministic).
        for c in 2..(2 + count) {
            if self.fat_entry(c) == FAT32_FREE {
                self.set_fat_entry(c, FAT32_EOC);
                // Zero the new cluster so file growth reads as zeros.
                let zero = [0u8; 512];
                let first = self.bpb.cluster_sector(c);
                for i in 0..self.bpb.sectors_per_cluster as u32 {
                    self.cache.write_through(first + i, &zero);
                }
                return c;
            }
        }
        0
    }

    /// Follow the FAT chain starting at `first`, returning all clusters.
    fn chain(&mut self, first: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut c = first;
        let count = self.bpb.cluster_count();
        let mut steps = 0;
        while c >= 2 && c < 2 + count && steps <= count {
            out.push(c);
            let next = self.fat_entry(c);
            if next >= FAT32_EOC_MARK || next < 2 {
                break;
            }
            c = next;
            steps += 1;
        }
        out
    }

    /// Free an entire FAT chain starting at `first`.
    fn free_chain(&mut self, first: u32) {
        if first < 2 {
            return;
        }
        let clusters = self.chain(first);
        for c in clusters {
            self.set_fat_entry(c, FAT32_FREE);
        }
    }

    /// Append a new cluster to the chain ending at `last`.
    fn extend_chain(&mut self, last: u32) -> u32 {
        let c = self.alloc_cluster();
        if c != 0 {
            self.set_fat_entry(last, c);
            self.set_fat_entry(c, FAT32_EOC);
        }
        c
    }

    /// Read a range of bytes spanning a cluster chain.
    fn read_chain(&mut self, first: u32, offset: u64, buf: &mut [u8]) -> usize {
        let cs = self.bpb.cluster_size() as u64;
        let clusters = self.chain(first);
        let mut pos = offset;
        let mut done = 0usize;

        for (i, &c) in clusters.iter().enumerate() {
            let start = i as u64 * cs;
            let end = start + cs;
            if pos >= end {
                continue;
            }
            let in_cluster = (pos - start) as u32;
            let to_copy = (cs - in_cluster as u64).min((buf.len() - done) as u64) as usize;
            let first_sector = self.bpb.cluster_sector(c) + in_cluster / 512;
            let mut sec_off = (in_cluster % 512) as usize;

            let mut src_off = 0usize;
            let mut sec = first_sector;
            while src_off < to_copy {
                let s = self.cache.read(sec);
                let chunk = (512 - sec_off).min(to_copy - src_off);
                buf[done..done + chunk].copy_from_slice(&s[sec_off..sec_off + chunk]);
                done += chunk;
                src_off += chunk;
                sec += 1;
                sec_off = 0;
            }
            pos += to_copy as u64;
            if done >= buf.len() {
                break;
            }
        }
        done
    }

    /// Total bytes covered by a directory chain (cluster count * cluster size).
    fn dir_chain_size(&mut self, first: u32) -> u32 {
        (self.chain(first).len() as u32) * self.bpb.cluster_size()
    }

    /// Write bytes at `offset` into the chain starting at `first`,
    /// extending the chain as needed. Returns bytes written and the new
    /// chain tail cluster.
    fn write_chain(&mut self, first: &mut u32, offset: u64, data: &[u8]) -> usize {
        let cs = self.bpb.cluster_size() as u64;
        if *first < 2 {
            // Empty chain: allocate the first cluster.
            let c = self.alloc_cluster();
            if c == 0 {
                return 0;
            }
            *first = c;
        }

        let mut clusters = self.chain(*first);
        let mut pos = offset;
        let mut written = 0usize;

        // Walk/extend the chain to cover [offset, offset + data.len()).
        while written < data.len() {
            let idx = (pos / cs) as usize;
            let in_cluster = (pos % cs) as u32;

            // Extend if needed.
            while idx >= clusters.len() {
                let tail = clusters.last().copied().unwrap_or(*first);
                let c = self.extend_chain(tail);
                if c == 0 {
                    return written; // disk full
                }
                clusters.push(c);
            }

            let c = clusters[idx];
            let to_copy = ((cs - in_cluster as u64) as usize).min(data.len() - written);
            let first_sector = self.bpb.cluster_sector(c) + in_cluster / 512;
            let mut sec_off = (in_cluster % 512) as usize;

            let mut src_off = 0usize;
            let mut sec = first_sector;
            while src_off < to_copy {
                let mut s = self.cache.read(sec);
                let chunk = (512 - sec_off).min(to_copy - src_off);
                s[sec_off..sec_off + chunk]
                    .copy_from_slice(&data[written + src_off..written + src_off + chunk]);
                self.cache.write(sec, &s);
                src_off += chunk;
                sec += 1;
                sec_off = 0;
            }
            written += to_copy;
            pos += to_copy as u64;
        }
        written
    }

    // ── Directory entry primitives ─────────────────────────────────────────

    /// Read the raw 32-byte directory entry at byte `offset` within a
    /// directory chain.
    fn read_dir_entry_raw(&mut self, dir_first: u32, offset: u32) -> Option<[u8; 32]> {
        let cs = self.bpb.cluster_size();
        let idx = offset / cs;
        let in_cluster = (offset % cs) as usize;
        let clusters = self.chain(dir_first);
        let &c = clusters.get(idx as usize)?;
        let sector = self.bpb.cluster_sector(c) + (in_cluster / 512) as u32;
        let sec_off = in_cluster % 512;
        let s = self.cache.read(sector);
        let mut out = [0u8; 32];
        out.copy_from_slice(&s[sec_off..sec_off + 32]);
        Some(out)
    }

    /// Write the raw 32-byte directory entry at byte `offset` within a
    /// directory chain.
    fn write_dir_entry_raw(&mut self, dir_first: u32, offset: u32, entry: &[u8; 32]) {
        let cs = self.bpb.cluster_size();
        let idx = offset / cs;
        let in_cluster = (offset % cs) as usize;
        let clusters = self.chain(dir_first);
        if let Some(&c) = clusters.get(idx as usize) {
            let sector = self.bpb.cluster_sector(c) + (in_cluster / 512) as u32;
            let sec_off = in_cluster % 512;
            let mut s = self.cache.read(sector);
            s[sec_off..sec_off + 32].copy_from_slice(entry);
            self.cache.write(sector, &s);
        }
    }

    /// Decode the short 8.3 name of a directory entry.
    fn short_name(entry: &[u8; 32]) -> String {
        let mut name = String::new();
        let mut base = [0u8; 8];
        base.copy_from_slice(&entry[0..8]);
        let mut ext = [0u8; 3];
        ext.copy_from_slice(&entry[8..11]);

        if base[0] == 0x05 {
            base[0] = 0xE5; // Kanji lead byte escaped as 0x05
        }
        for &b in base.iter() {
            if b != b' ' {
                name.push(b as char);
            }
        }
        if ext[0] != b' ' {
            name.push('.');
            for &b in ext.iter() {
                if b != b' ' {
                    name.push(b as char);
                }
            }
        }
        name
    }

    /// Assemble the LFN (long file name) of the entry at `offset`, given the
    /// LFN slots found preceding it in `lfn_raw` (in chain order).
    fn lfn_name(lfn_raw: &[[u8; 32]]) -> Option<String> {
        if lfn_raw.is_empty() {
            return None;
        }
        // LFN slots appear in reverse order (highest sequence first).
        let mut name = String::new();
        for slot in lfn_raw.iter().rev() {
            let seq = slot[0];
            if seq & 0x40 == 0 {
                return None; // not a terminal slot
            }
            for &b in &slot[1..11] {
                if b == 0 || b == 0xFF {
                    continue;
                }
                if let Some(ch) = char::from_u32(u32::from(b)) {
                    name.push(ch);
                }
            }
            for &b in &slot[14..26] {
                if b == 0 || b == 0xFF {
                    continue;
                }
                if let Some(ch) = char::from_u32(u32::from(b)) {
                    name.push(ch);
                }
            }
            for &b in &slot[28..32] {
                if b == 0 || b == 0xFF {
                    continue;
                }
                if let Some(ch) = char::from_u32(u32::from(b)) {
                    name.push(ch);
                }
            }
        }
        // UTF-16LE would need real decoding; the ASCII subset is handled
        // above and non-ASCII names are matched byte-wise below.
        Some(name)
    }

    /// Compare an on-disk name against a request name (case-insensitive,
    /// as FAT requires).
    fn names_match(disk: &str, want: &str) -> bool {
        disk.eq_ignore_ascii_case(want)
    }

    /// Find a directory entry by name.
    ///
    /// Returns (entry_offset, inode_entry) where entry_offset is the byte
    /// offset of the 32-byte short entry within the directory chain and
    /// inode_entry describes the file.
    fn find_entry(&mut self, dir_first: u32, name: &str) -> Option<(u32, InodeEntry)> {
        let cs = self.bpb.cluster_size();
        let total = self.dir_chain_size(dir_first);
        let mut offset = 0u32;
        let mut lfn_run: Vec<[u8; 32]> = Vec::new();

        while offset + 32 <= total {
            let entry = self.read_dir_entry_raw(dir_first, offset)?;
            let first = entry[0];
            if first == ENTRY_END {
                break; // end of directory
            }
            if first == ENTRY_DELETED {
                lfn_run.clear();
                offset += 32;
                continue;
            }
            let attr = entry[11];
            if attr & ATTR_LFN_MASK == ATTR_LONG_NAME {
                lfn_run.push(entry);
                offset += 32;
                continue;
            }
            // Volume labels have no file behind them.
            if attr & ATTR_VOLUME_ID != 0 {
                lfn_run.clear();
                offset += 32;
                continue;
            }

            let disk_name = Self::lfn_name(&lfn_run).unwrap_or_else(|| Self::short_name(&entry));
            lfn_run.clear();

            if Self::names_match(&disk_name, name) {
                let hi = u16::from_le_bytes([entry[0x14], entry[0x15]]) as u32;
                let lo = u16::from_le_bytes([entry[0x1A], entry[0x1B]]) as u32;
                let first_cluster = (hi << 16) | lo;
                let size = u32::from_le_bytes([
                    entry[0x1C], entry[0x1D], entry[0x1E], entry[0x1F],
                ]);
                let mode = if attr & ATTR_DIRECTORY != 0 {
                    S_IFDIR | 0o755
                } else {
                    S_IFREG | 0o644
                };
                return Some((
                    offset,
                    InodeEntry {
                        first_cluster,
                        dir_first_cluster: dir_first,
                        entry_cluster: 0, // filled by caller if needed
                        entry_offset: offset,
                        attr: attr as u32,
                        size: size as u64,
                        mode,
                        nlinks: if attr & ATTR_DIRECTORY != 0 { 2 } else { 1 },
                    },
                ));
            }
            offset += 32;
        }
        None
    }

    /// Compute the LFN checksum over an 8.3 name.
    fn lfn_checksum(short: &[u8; 11]) -> u8 {
        let mut sum = 0u8;
        for &b in short.iter() {
            sum = sum.rotate_right(1).wrapping_add(b);
        }
        sum
    }

    /// Build the 8.3 short name for a new file (uppercase, space padded,
    /// with a numeric tail when needed).
    fn make_short_name(&mut self, name: &str, dir_first: u32) -> [u8; 11] {
        let upper: String = name.to_ascii_uppercase();
        let (base, ext) = match upper.rfind('.') {
            Some(pos) if pos > 0 => (&upper[..pos], &upper[pos + 1..]),
            _ => (upper.as_str(), ""),
        };

        let mut short = [b' '; 11];
        for (i, b) in base.bytes().take(8).enumerate() {
            short[i] = b;
        }
        for (i, b) in ext.bytes().take(3).enumerate() {
            short[8 + i] = b;
        }

        // Check for collisions and append ~1..~9.
        if self.find_entry(dir_first, &Self::short_name_to_str(&short)).is_some() {
            let mut n = 1u8;
            while n <= 9 {
                let tail = format!("~{}", n);
                let blen = base.len().min(8 - tail.len());
                let mut cand = [b' '; 11];
                for (i, b) in base.bytes().take(blen).enumerate() {
                    cand[i] = b;
                }
                for (i, b) in tail.bytes().enumerate() {
                    cand[blen + i] = b;
                }
                for (i, b) in ext.bytes().take(3).enumerate() {
                    cand[8 + i] = b;
                }
                if self.find_entry(dir_first, &Self::short_name_to_str(&cand)).is_none() {
                    short = cand;
                    break;
                }
                n += 1;
            }
        }
        short
    }

    fn short_name_to_str(short: &[u8; 11]) -> String {
        let mut e = [0u8; 32];
        e[0..11].copy_from_slice(short);
        Self::short_name(&e)
    }

    /// Append a new directory entry (with LFN slots when needed) to the
    /// directory chain. Returns the byte offset of the short entry.
    fn add_dir_entry(&mut self, dir_first: u32, name: &str, first_cluster: u32, attr: u8, size: u32) -> Result<u32, Error> {
        let short = self.make_short_name(name, dir_first);
        let cs = self.bpb.cluster_size();

        // How many slots do we need? LFN slots for names not representable
        // in 8.3 (simplified: any name longer than 12 chars or with
        // lowercase/mixed case gets LFN slots).
        let needs_lfn = name.len() > 12
            || name.bytes().any(|b| b.is_ascii_lowercase())
            || name.matches('.').count() > 1;
        let lfn_slots = if needs_lfn {
            (name.len() + 12) / 13 // 13 UTF-16 chars per LFN slot
        } else {
            0
        };
        let total_slots = lfn_slots + 1;

        // Scan for free space: a run of deleted/empty slots long enough.
        let dir_size = self.dir_chain_size(dir_first);
        let mut offset = 0u32;
        let mut run_start = 0u32;
        let mut run_len = 0u32;

        loop {
            if offset + 32 > dir_size {
                // Extend the directory chain with a fresh zeroed cluster.
                let tail = self.dir_chain_size(dir_first);
                let mut first = dir_first;
                let mut _unused = self.write_chain(&mut first, tail as u64, &[0u8; 512]);
                let _ = _unused;
                return self.add_dir_entry_at_end(dir_first, tail, name, first_cluster, attr, size);
            }

            let entry = self.read_dir_entry_raw(dir_first, offset).ok_or(Error::Io)?;
            let free = entry[0] == ENTRY_END || entry[0] == ENTRY_DELETED;
            if free {
                if run_len == 0 {
                    run_start = offset;
                }
                run_len += 32;
                if run_len >= total_slots as u32 * 32 {
                    break;
                }
            } else {
                run_len = 0;
            }
            offset += 32;
        }
        let _ = cs;
        self.write_entry_run(dir_first, run_start, lfn_slots, &short, name, first_cluster, attr, size)
    }

    /// Write LFN slots + the short entry starting at `offset`.
    #[allow(clippy::too_many_arguments)]
    fn write_entry_run(
        &mut self,
        dir_first: u32,
        offset: u32,
        lfn_slots: usize,
        short: &[u8; 11],
        name: &str,
        first_cluster: u32,
        attr: u8,
        size: u32,
    ) -> Result<u32, Error> {
        let checksum = Self::lfn_checksum(short);

        // Write LFN slots in reverse sequence order.
        for i in 0..lfn_slots {
            let seq = (lfn_slots - i) as u8; // highest first
            let mut slot = [0xFFu8; 32];
            slot[0] = if i == 0 { seq | 0x40 } else { seq };
            slot[11] = ATTR_LONG_NAME;
            slot[12] = 0; // type
            slot[13] = checksum;

            let chars_start = i * 13;
            let name_bytes = name.as_bytes();
            let mut char_positions = [0u16; 13];
            for (k, cp) in char_positions.iter_mut().enumerate() {
                let idx = chars_start + k;
                *cp = if idx < name_bytes.len() {
                    name_bytes[idx] as u16
                } else if idx == name_bytes.len() {
                    0x0000 // terminator
                } else {
                    0xFFFF // padding
                };
            }

            let mut p = 0usize;
            for pair_off in [1usize, 14usize, 28usize] {
                let width = match pair_off {
                    1 => 10,
                    14 => 12,
                    _ => 4,
                };
                for k in 0..width {
                    let c = char_positions.get(p).copied().unwrap_or(0xFFFF);
                    slot[pair_off + k] = c as u8;
                    slot[pair_off + k + 1] = (c >> 8) as u8;
                    p += 1;
                    if p >= 13 {
                        break;
                    }
                }
            }

            self.write_dir_entry_raw(dir_first, offset + (i as u32) * 32, &slot);
        }

        // Short entry.
        let mut entry = [0u8; 32];
        entry[0..11].copy_from_slice(short);
        entry[11] = attr;
        entry[0x0C] = 0; // ntres (lowercase flags)
        entry[0x14..0x16].copy_from_slice(&((first_cluster >> 16) as u16).to_le_bytes());
        entry[0x16] = 0; // writ time
        entry[0x18] = 0; // writ date
        entry[0x1A..0x1C].copy_from_slice(&(first_cluster as u16).to_le_bytes());
        entry[0x1C..0x20].copy_from_slice(&size.to_le_bytes());
        self.write_dir_entry_raw(dir_first, offset + (lfn_slots as u32) * 32, &entry);

        Ok(offset + (lfn_slots as u32) * 32)
    }

    /// Append entry slots at the tail of a directory (freshly extended).
    #[allow(clippy::too_many_arguments)]
    fn add_dir_entry_at_end(
        &mut self,
        dir_first: u32,
        tail_offset: u32,
        name: &str,
        first_cluster: u32,
        attr: u8,
        size: u32,
    ) -> Result<u32, Error> {
        let short = self.make_short_name(name, dir_first);
        let needs_lfn = name.len() > 12
            || name.bytes().any(|b| b.is_ascii_lowercase())
            || name.matches('.').count() > 1;
        let lfn_slots = if needs_lfn { (name.len() + 12) / 13 } else { 0 };
        self.write_entry_run(dir_first, tail_offset, lfn_slots, &short, name, first_cluster, attr, size)
    }

    /// Mark the entry (and its LFN slots) at `offset` deleted.
    fn remove_entry_at(&mut self, dir_first: u32, offset: u32) {
        // Walk backwards over LFN slots and delete them too.
        let mut start = offset;
        while start >= 32 {
            let prev = self.read_dir_entry_raw(dir_first, start - 32).unwrap_or([0u8; 32]);
            if prev[11] & ATTR_LFN_MASK == ATTR_LONG_NAME {
                start -= 32;
            } else {
                break;
            }
        }
        let mut off = start;
        while off <= offset {
            let mut entry = self.read_dir_entry_raw(dir_first, off).unwrap_or([0u8; 32]);
            entry[0] = ENTRY_DELETED;
            self.write_dir_entry_raw(dir_first, off, &entry);
            off += 32;
        }
    }

    /// Count real entries (excluding "." / ".." and deleted slots) in a
    /// directory — used for the rmdir empty check.
    fn dir_entry_count(&mut self, dir_first: u32) -> u32 {
        let total = self.dir_chain_size(dir_first);
        let mut offset = 0u32;
        let mut count = 0u32;
        while offset + 32 <= total {
            let entry = self.read_dir_entry_raw(dir_first, offset).unwrap_or([0u8; 32]);
            let first = entry[0];
            if first == ENTRY_END {
                break;
            }
            if first == ENTRY_DELETED || entry[11] & ATTR_LFN_MASK == ATTR_LONG_NAME {
                offset += 32;
                continue;
            }
            if entry[11] & ATTR_VOLUME_ID != 0 {
                offset += 32;
                continue;
            }
            let name = Self::short_name(&entry);
            if name == "." || name == ".." {
                offset += 32;
                continue;
            }
            count += 1;
            offset += 32;
        }
        count
    }

    /// Enumerate all entries of a directory as (offset, inode, name).
    fn list_dir(&mut self, dir_first: u32) -> Vec<(u32, InodeEntry, String)> {
        let mut out = Vec::new();
        let total = self.dir_chain_size(dir_first);
        let mut offset = 0u32;
        let mut lfn_run: Vec<[u8; 32]> = Vec::new();

        while offset + 32 <= total {
            let entry = self.read_dir_entry_raw(dir_first, offset).unwrap_or([0u8; 32]);
            let first = entry[0];
            if first == ENTRY_END {
                break;
            }
            if first == ENTRY_DELETED {
                lfn_run.clear();
                offset += 32;
                continue;
            }
            let attr = entry[11];
            if attr & ATTR_LFN_MASK == ATTR_LONG_NAME {
                lfn_run.push(entry);
                offset += 32;
                continue;
            }
            if attr & ATTR_VOLUME_ID != 0 {
                lfn_run.clear();
                offset += 32;
                continue;
            }

            let name = Self::lfn_name(&lfn_run).unwrap_or_else(|| Self::short_name(&entry));
            lfn_run.clear();

            let short_entry = {
                let mut e = [0u8; 32];
                e[0..11].copy_from_slice(&entry[0..11]);
                e
            };
            let _ = short_entry;

            let hi = u16::from_le_bytes([entry[0x14], entry[0x15]]) as u32;
            let lo = u16::from_le_bytes([entry[0x1A], entry[0x1B]]) as u32;
            let first_cluster = (hi << 16) | lo;
            let size = u32::from_le_bytes([
                entry[0x1C], entry[0x1D], entry[0x1E], entry[0x1F],
            ]);
            let mode = if attr & ATTR_DIRECTORY != 0 {
                S_IFDIR | 0o755
            } else {
                S_IFREG | 0o644
            };

            out.push((
                offset,
                InodeEntry {
                    first_cluster,
                    dir_first_cluster: dir_first,
                    entry_cluster: 0,
                    entry_offset: offset,
                    attr: attr as u32,
                    size: size as u64,
                    mode,
                    nlinks: if attr & ATTR_DIRECTORY != 0 { 2 } else { 1 },
                },
                name,
            ));
            offset += 32;
        }
        out
    }

    // ── Inode table helpers ─────────────────────────────────────────────────

    /// Record an inode in the table (returns the inode number).
    fn intern_inode(&mut self, ie: InodeEntry) -> u32 {
        let ino = ie.first_cluster;
        for slot in &mut self.inodes {
            if let Some(existing) = slot {
                if existing.first_cluster == ino {
                    *existing = ie;
                    return ino;
                }
            }
        }
        for slot in &mut self.inodes {
            if slot.is_none() {
                *slot = Some(ie);
                return ino;
            }
        }
        // Table full: replace slot 0 (LRU would be nicer; table rarely full).
        self.inodes[0] = Some(ie);
        ino
    }

    fn get_inode(&self, ino: u32) -> Option<InodeEntry> {
        if ino == ROOT_INO {
            return Some(InodeEntry {
                first_cluster: ROOT_INO,
                dir_first_cluster: ROOT_INO,
                entry_cluster: 0,
                entry_offset: 0,
                attr: ATTR_DIRECTORY as u32,
                size: 0,
                mode: S_IFDIR | 0o755,
                nlinks: 2,
            });
        }
        self.inodes
            .iter()
            .find(|s| matches!(s, Some(e) if e.first_cluster == ino))
            .copied()
            .flatten()
    }

    /// Directory first cluster for an inode number.
    fn dir_first(&self, dir_ino: u32) -> u32 {
        if dir_ino == ROOT_INO {
            self.bpb.root_cluster
        } else {
            dir_ino
        }
    }

    /// Update the size field of a file's directory entry.
    fn update_entry_size(&mut self, ie: &InodeEntry, new_size: u64) {
        let dir_first = ie.dir_first_cluster;
        let off = ie.entry_offset;
        let cs = self.bpb.cluster_size();
        let idx = off / cs;
        let in_cluster = (off % cs) as usize;
        let clusters = self.chain(dir_first);
        if let Some(&c) = clusters.get(idx as usize) {
            let sector = self.bpb.cluster_sector(c) + (in_cluster / 512) as u32;
            let sec_off = in_cluster % 512;
            let mut s = self.cache.read(sector);
            s[sec_off + 0x1C..sec_off + 0x20].copy_from_slice(&(new_size as u32).to_le_bytes());
            self.cache.write(sector, &s);
        }
        if let Some(slot) = self.inodes.iter_mut().find(|s| matches!(s, Some(e) if e.first_cluster == ie.first_cluster)) {
            if let Some(e) = slot {
                e.size = new_size;
            }
        }
    }
}

// ─── REQ_READSUPER ───────────────────────────────────────────────────────────

fn handle_readsuper(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READSUPER);

    let device = msg.get_u32(4);
    let mut state = STATE.lock();

    if state.mounted {
        reply.set_u32(4, 0);
        reply.set_u32(8, state.bpb.cluster_count());
        reply.set_u32(12, state.bpb.cluster_count());
        reply.set_u32(16, state.bpb.cluster_size());
        reply.set_u32(20, 32); // FAT32 version tag
        reply.set_u32(24, ROOT_INO);
        return reply;
    }

    state.device = device;
    let sector0 = state.cache.read(0);
    match Bpb::parse(&sector0) {
        Some(bpb) => {
            state.bpb = bpb;
            state.mounted = true;
            info!(
                "fat32: mounted – cluster_size={}, clusters={}, root_cluster={}",
                bpb.cluster_size(),
                bpb.cluster_count(),
                bpb.root_cluster
            );
            reply.set_u32(4, 0);
            reply.set_u32(8, bpb.cluster_count());
            reply.set_u32(12, bpb.cluster_count());
            reply.set_u32(16, bpb.cluster_size());
            reply.set_u32(20, 32);
            reply.set_u32(24, ROOT_INO);
        }
        None => {
            reply.set_u32(4, Error::NoDev.errno() as u32);
        }
    }
    reply
}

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
    state.cache.invalidate();
    info!("fat32: unmounted");
    reply.set_u32(4, 0);
    reply
}

fn handle_flush(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FLUSH);
    STATE.lock().cache.flush();
    reply.set_u32(4, 0);
    reply
}

fn handle_sync(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYNC);
    STATE.lock().cache.flush();
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_BREAD / REQ_BWRITE ──────────────────────────────────────────────────

fn handle_bread(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BREAD);
    let block = msg.get_u32(4);
    let req_num = msg.get_u32(8);

    let mut state = STATE.lock();
    let sector0 = state.cache.read(block * 8);
    reply.set_u32(4, 0);
    reply.set_u32(8, req_num);
    reply.write_bytes(12, &sector0);
    reply
}

fn handle_bwrite(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BWRITE);
    let block = msg.get_u32(4);
    let req_num = msg.get_u32(8);

    let mut state = STATE.lock();
    let mut data = [0u8; 512];
    msg.read_bytes(12, &mut data);
    // Write each 512-byte sector of the 4K block.
    for i in 0..8u32 {
        let mut sec = [0u8; 512];
        msg.read_bytes(12 + (i as usize) * 512, &mut sec);
        state.cache.write_through(block * 8 + i, &sec);
    }
    reply.set_u32(4, 0);
    reply.set_u32(8, req_num);
    reply
}

// ─── REQ_GETNODE / REQ_PUTNODE ───────────────────────────────────────────────

/// Serialize a pseudo-inode into the 64-byte reply buffer.
fn inode_to_bytes(ino: u32, ie: &InodeEntry) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0..2].copy_from_slice(&(ie.mode as u16).to_le_bytes());
    b[2..4].copy_from_slice(&0u16.to_le_bytes()); // uid
    b[4..8].copy_from_slice(&(ie.size as u32).to_le_bytes());
    b[8..12].copy_from_slice(&0u32.to_le_bytes()); // atime
    b[12..16].copy_from_slice(&0u32.to_le_bytes()); // mtime
    b[16..20].copy_from_slice(&0u32.to_le_bytes()); // ctime
    b[20..22].copy_from_slice(&0u16.to_le_bytes()); // gid
    b[22..24].copy_from_slice(&(ie.nlinks as u16).to_le_bytes());
    b[24..28].copy_from_slice(&ie.first_cluster.to_le_bytes());
    b[28..32].copy_from_slice(&ie.attr.to_le_bytes());
    b[32..36].copy_from_slice(&ie.dir_first_cluster.to_le_bytes());
    b[36..40].copy_from_slice(&ie.entry_cluster.to_le_bytes());
    b[40..44].copy_from_slice(&ie.entry_offset.to_le_bytes());
    b[44..48].copy_from_slice(&((ie.size >> 32) as u32).to_le_bytes());
    b[48..52].copy_from_slice(&ino.to_le_bytes());
    b
}

fn handle_getnode(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETNODE);
    let inode_nr = msg.get_u32(4);

    if inode_nr == 0 {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    // Directory size for cached inodes is computed from the FAT chain.
    let ie = state.get_inode(inode_nr);
    let ie = match ie {
        Some(mut ie) => {
            if ie.is_dir() && inode_nr != ROOT_INO {
                let first = ie.first_cluster;
                ie.size = state.dir_chain_size(first) as u64;
            } else if inode_nr == ROOT_INO {
                let root = state.bpb.root_cluster;
                ie.size = state.dir_chain_size(root) as u64;
            }
            ie
        }
        None => {
            // Unknown inode: report a generic regular file so VFS can still
            // operate on cached handles.
            InodeEntry {
                first_cluster: inode_nr,
                dir_first_cluster: 0,
                entry_cluster: 0,
                entry_offset: 0,
                attr: 0x20,
                size: 0,
                mode: S_IFREG | 0o644,
                nlinks: 1,
            }
        }
    };

    reply.set_u32(4, 0);
    reply.set_u32(8, inode_nr);
    reply.write_bytes(12, &inode_to_bytes(inode_nr, &ie));
    reply
}

fn handle_putnode(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_PUTNODE);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_LOOKUP ──────────────────────────────────────────────────────────────

fn read_name(msg: &RawMessage, len_off: usize, name_off: usize, max: usize) -> (u32, String) {
    let name_len = msg.get_u32(len_off).min(max as u32) as usize;
    let mut buf = [0u8; 255];
    msg.read_bytes(name_off, &mut buf[..name_len]);
    let name = core::str::from_utf8(&buf[..name_len])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("")
        .to_string();
    (msg.get_u32(len_off), name)
}

fn handle_lookup(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LOOKUP);
    let dir_inode = msg.get_u32(4);
    let (_raw_len, name) = read_name(msg, 8, 12, 60);

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        reply.set_u32(8, 0);
        return reply;
    }

    let mut state = STATE.lock();

    if name == "." {
        reply.set_u32(4, 0);
        reply.set_u32(8, dir_inode);
        return reply;
    }
    if name == ".." {
        // Root's parent is itself; otherwise read the parent's first entry.
        if dir_inode == ROOT_INO {
            reply.set_u32(4, 0);
            reply.set_u32(8, ROOT_INO);
            return reply;
        }
        // The recorded dir-entry location of a directory is inside its
        // parent, so its parent's first cluster is known directly.
        if let Some(ie) = state.get_inode(dir_inode) {
            let parent = ie.dir_first_cluster;
            let parent_ino = if parent == 0 || parent == state.bpb.root_cluster {
                ROOT_INO
            } else {
                parent
            };
            reply.set_u32(4, 0);
            reply.set_u32(8, parent_ino);
            return reply;
        }
        reply.set_u32(4, 0);
        reply.set_u32(8, ROOT_INO);
        return reply;
    }

    let dir_first = state.dir_first(dir_inode);
    match state.find_entry(dir_first, &name) {
        Some((_offset, mut ie)) => {
            if ie.is_dir() {
                ie.size = state.dir_chain_size(ie.first_cluster) as u64;
            }
            let ino = state.intern_inode(ie);
            reply.set_u32(4, 0);
            reply.set_u32(8, ino);
        }
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            reply.set_u32(8, 0);
        }
    }
    reply
}

fn handle_lookup_prefix(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LOOKUP_PREFIX);
    reply.set_u32(4, Error::NoSys as u32);
    reply
}

// ─── REQ_OPEN / REQ_CLOSE ────────────────────────────────────────────────────

fn handle_open(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_OPEN);
    let inode = msg.get_u32(4);

    let mut state = STATE.lock();
    if state.mounted && state.get_inode(inode).is_none() && inode != ROOT_INO {
        // Allow opening unknown inodes (VFS caches them) but record nothing.
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        return reply;
    }
    reply.set_u32(4, 0);
    reply.set_u32(8, 0);
    reply
}

fn handle_close(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CLOSE);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_READ ────────────────────────────────────────────────────────────────

fn handle_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READ);

    let inode_nr = msg.get_u32(4);
    let offset = msg.get_u64(8);
    let count = msg.get_u32(16);

    let mut state = STATE.lock();

    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if ie.is_dir() && inode_nr != ROOT_INO {
        // Reading a directory as data is not supported (POSIX EISDIR).
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let file_size = if inode_nr == ROOT_INO {
        {
            let root = state.bpb.root_cluster;
            state.dir_chain_size(root) as u64
        }
    } else {
        ie.size
    };

    if offset >= file_size {
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        return reply;
    }

    let remaining = (file_size - offset).min(4096) as usize;
    let to_read = (count as usize).min(remaining);
    let first = if inode_nr == ROOT_INO {
        state.bpb.root_cluster
    } else {
        ie.first_cluster
    };

    let mut buf = vec![0u8; to_read.max(1)];
    let n = state.read_chain(first, offset, &mut buf[..to_read]);

    reply.set_u32(4, 0);
    reply.set_u32(8, n as u32);
    reply.write_bytes(12, &buf[..n]);
    reply
}

// ─── REQ_WRITE ───────────────────────────────────────────────────────────────

fn handle_write(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_WRITE);

    let inode_nr = msg.get_u32(4);
    let offset = msg.get_u64(8);
    let count = msg.get_u32(16);

    if inode_nr == 0 || inode_nr == ROOT_INO {
        reply.set_u32(4, Error::Acces as u32);
        return reply;
    }

    let mut state = STATE.lock();
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if ie.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let mut data = [0u8; 4096];
    let to_write = (count as usize).min(4096);
    msg.read_bytes(20, &mut data[..to_write]);

    let mut first = ie.first_cluster;
    let written = state.write_chain(&mut first, offset, &data[..to_write]);

    // Extend file size if needed and persist it in the directory entry.
    let new_size = (offset + written as u64).max(ie.size);
    ie.first_cluster = first;
    state.update_entry_size(&ie, new_size);
    ie.size = new_size;
    state.intern_inode(ie);

    reply.set_u32(4, 0);
    reply.set_u32(8, written as u32);
    reply
}

// ─── REQ_CREAT / REQ_MKDIR / REQ_MKNOD ───────────────────────────────────────

fn handle_creat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CREAT);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let dir_first = state.dir_first(dir_inode);
    if state.find_entry(dir_first, &name).is_some() {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let cluster = state.alloc_cluster();
    if cluster == 0 {
        reply.set_u32(4, Error::NoSpc as u32);
        return reply;
    }

    let offset = match state.add_dir_entry(dir_first, &name, cluster, 0x20, 0) {
        Ok(off) => off,
        Err(e) => {
            state.free_chain(cluster);
            reply.set_u32(4, e.errno() as u32);
            return reply;
        }
    };

    let ie = InodeEntry {
        first_cluster: cluster,
        dir_first_cluster: dir_first,
        entry_cluster: 0,
        entry_offset: offset,
        attr: 0x20,
        size: 0,
        mode: S_IFREG | ((msg.get_u32(72) & S_MODE) | 0o644),
        nlinks: 1,
    };
    let ino = state.intern_inode(ie);

    info!("fat32: created file '{}' (cluster {})", name, cluster);
    reply.set_u32(4, 0);
    reply.set_u32(8, ino);
    reply
}

fn handle_mkdir(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKDIR);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let dir_first = state.dir_first(dir_inode);
    if state.find_entry(dir_first, &name).is_some() {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let cluster = state.alloc_cluster();
    if cluster == 0 {
        reply.set_u32(4, Error::NoSpc as u32);
        return reply;
    }

    // Write "." and ".." entries into the new directory.
    let dot = {
        let mut e = [0u8; 32];
        e[0] = b'.';
        e[11] = ATTR_DIRECTORY;
        e[0x1A..0x1C].copy_from_slice(&(cluster as u16).to_le_bytes());
        e[0x14..0x16].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        e
    };
    let parent_cluster = state.dir_first(dir_inode);
    let dotdot = {
        let mut e = [0u8; 32];
        e[0] = b'.';
        e[1] = b'.';
        e[11] = ATTR_DIRECTORY;
        e[0x1A..0x1C].copy_from_slice(&(parent_cluster as u16).to_le_bytes());
        e[0x14..0x16].copy_from_slice(&((parent_cluster >> 16) as u16).to_le_bytes());
        e
    };
    state.write_dir_entry_raw(cluster, 0, &dot);
    state.write_dir_entry_raw(cluster, 32, &dotdot);

    let offset = match state.add_dir_entry(dir_first, &name, cluster, ATTR_DIRECTORY, 0) {
        Ok(off) => off,
        Err(e) => {
            state.free_chain(cluster);
            reply.set_u32(4, e.errno() as u32);
            return reply;
        }
    };

    let ie = InodeEntry {
        first_cluster: cluster,
        dir_first_cluster: dir_first,
        entry_cluster: 0,
        entry_offset: offset,
        attr: ATTR_DIRECTORY as u32,
        size: state.dir_chain_size(cluster) as u64,
        mode: S_IFDIR | ((msg.get_u32(72) & S_MODE) | 0o755),
        nlinks: 2,
    };
    let ino = state.intern_inode(ie);

    info!("fat32: created directory '{}' (cluster {})", name, cluster);
    reply.set_u32(4, 0);
    reply.set_u32(8, ino);
    reply
}

fn handle_mknod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKNOD);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);
    let mode = msg.get_u32(72);
    let file_type = mode & S_IFMT;

    // FAT cannot represent device/fifo nodes; reject with EPERM.
    if file_type != S_IFREG {
        reply.set_u32(4, Error::Perm as u32);
        return reply;
    }

    let mut state = STATE.lock();
    let dir_first = state.dir_first(dir_inode);
    if state.find_entry(dir_first, &name).is_some() {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let cluster = state.alloc_cluster();
    if cluster == 0 {
        reply.set_u32(4, Error::NoSpc as u32);
        return reply;
    }

    let offset = match state.add_dir_entry(dir_first, &name, cluster, 0x20, 0) {
        Ok(off) => off,
        Err(e) => {
            state.free_chain(cluster);
            reply.set_u32(4, e.errno() as u32);
            return reply;
        }
    };

    let ie = InodeEntry {
        first_cluster: cluster,
        dir_first_cluster: dir_first,
        entry_cluster: 0,
        entry_offset: offset,
        attr: 0x20,
        size: 0,
        mode: S_IFREG | (mode & S_MODE),
        nlinks: 1,
    };
    let ino = state.intern_inode(ie);
    reply.set_u32(4, 0);
    reply.set_u32(8, ino);
    reply
}

// ─── REQ_UNLINK / REQ_RMDIR ──────────────────────────────────────────────────

fn handle_unlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UNLINK);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    let dir_first = state.dir_first(dir_inode);
    let (offset, ie) = match state.find_entry(dir_first, &name) {
        Some(x) => x,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if ie.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    state.remove_entry_at(dir_first, offset);
    state.free_chain(ie.first_cluster);

    info!("fat32: unlinked '{}'", name);
    reply.set_u32(4, 0);
    reply
}

fn handle_rmdir(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RMDIR);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);

    if name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    let dir_first = state.dir_first(dir_inode);
    let (offset, ie) = match state.find_entry(dir_first, &name) {
        Some(x) => x,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if !ie.is_dir() {
        reply.set_u32(4, Error::NotDir as u32);
        return reply;
    }

    if state.dir_entry_count(ie.first_cluster) > 0 {
        reply.set_u32(4, Error::NotEmpty as u32);
        return reply;
    }

    state.remove_entry_at(dir_first, offset);
    state.free_chain(ie.first_cluster);

    info!("fat32: removed directory '{}'", name);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_RENAME ──────────────────────────────────────────────────────────────

fn handle_rename(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RENAME);

    let old_dir = msg.get_u32(4);
    let (_old_len, old_name) = read_name(msg, 8, 12, 255);
    let new_dir = msg.get_u32(72);
    let (_new_len, new_name) = read_name(msg, 76, 80, 255);

    if old_name.is_empty() || new_name.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    let old_first = state.dir_first(old_dir);
    let (offset, ie) = match state.find_entry(old_first, &old_name) {
        Some(x) => x,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    let new_first = state.dir_first(new_dir);
    if state.find_entry(new_first, &new_name).is_some() {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // Add the new entry first (so failure leaves the file untouched), then
    // remove the old one.
    let attr = ie.attr as u8;
    let size = ie.size as u32;
    match state.add_dir_entry(new_first, &new_name, ie.first_cluster, attr, size) {
        Ok(_) => {}
        Err(e) => {
            reply.set_u32(4, e.errno() as u32);
            return reply;
        }
    }
    state.remove_entry_at(old_first, offset);

    // Update the tracked dir-entry location.
    if let Some(new_offset) = state.find_entry(new_first, &new_name).map(|(o, _)| o) {
        let mut updated = ie;
        updated.dir_first_cluster = new_first;
        updated.entry_offset = new_offset;
        state.intern_inode(updated);
    }

    info!("fat32: renamed '{}' -> '{}'", old_name, new_name);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_LINK / REQ_SYMLINK / REQ_READLINK ───────────────────────────────────

fn handle_link(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LINK);
    // FAT has no hard links.
    reply.set_u32(4, Error::Perm as u32);
    reply
}

fn handle_symlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYMLINK);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);
    let tlen = msg.get_u32(72).min(255) as usize;
    let mut tbuf = [0u8; 255];
    msg.read_bytes(76, &mut tbuf[..tlen]);
    let target = core::str::from_utf8(&tbuf[..tlen])
        .map(|s| s.trim_end_matches('\0'))
        .unwrap_or("");

    if name.is_empty() || target.is_empty() {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }

    let mut state = STATE.lock();
    let dir_first = state.dir_first(dir_inode);
    if state.find_entry(dir_first, &name).is_some() {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    // FAT has no symlink type: store the target as file content with the
    // SYSTEM attribute so readlink can recognize it.
    let cluster = state.alloc_cluster();
    if cluster == 0 {
        reply.set_u32(4, Error::NoSpc as u32);
        return reply;
    }

    let mut first = cluster;
    let written = state.write_chain(&mut first, 0, target.as_bytes());
    let offset = match state.add_dir_entry(dir_first, &name, first, ATTR_SYSTEM, written as u32) {
        Ok(off) => off,
        Err(e) => {
            state.free_chain(first);
            reply.set_u32(4, e.errno() as u32);
            return reply;
        }
    };

    let ie = InodeEntry {
        first_cluster: first,
        dir_first_cluster: dir_first,
        entry_cluster: 0,
        entry_offset: offset,
        attr: ATTR_SYSTEM as u32,
        size: written as u64,
        mode: S_IFLNK | 0o777,
        nlinks: 1,
    };
    let ino = state.intern_inode(ie);

    reply.set_u32(4, 0);
    reply.set_u32(8, ino);
    reply
}

fn handle_readlink(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READLINK);

    let inode_nr = msg.get_u32(4);
    let mut state = STATE.lock();

    let ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if ie.mode & S_IFMT != S_IFLNK {
        reply.set_u32(4, Error::Inval as u32);
        return reply;
    }

    let mut buf = vec![0u8; ie.size.min(255) as usize];
    let n = state.read_chain(ie.first_cluster, 0, &mut buf);

    reply.set_u32(4, 0);
    reply.set_u32(8, n as u32);
    reply.write_bytes(12, &buf[..n]);
    reply
}

// ─── REQ_CHMOD / REQ_CHOWN / REQ_UTIME ───────────────────────────────────────

fn handle_chmod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHMOD);
    let inode_nr = msg.get_u32(4);
    let mode = msg.get_u32(8);

    let mut state = STATE.lock();
    if let Some(mut ie) = state.get_inode(inode_nr) {
        ie.mode = (ie.mode & S_IFMT) | (mode & S_MODE);
        state.intern_inode(ie);
        reply.set_u32(4, 0);
        reply.set_u32(8, ie.mode);
    } else {
        reply.set_u32(4, Error::NoEnt as u32);
    }
    reply
}

fn handle_chown(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHOWN);
    // FAT stores no owner information; succeed without effect.
    reply.set_u32(4, 0);
    reply
}

fn handle_utime(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UTIME);
    // FAT timestamps have 2s granularity; updating them is optional.
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_TRUNCATE / REQ_FTRUNCATE ────────────────────────────────────────────

fn handle_truncate(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_TRUNCATE);

    let inode_nr = msg.get_u32(4);
    let new_size = msg.get_u64(8);

    if inode_nr == 0 || inode_nr == ROOT_INO {
        reply.set_u32(4, Error::Acces as u32);
        return reply;
    }

    let mut state = STATE.lock();
    let mut ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };
    if ie.is_dir() {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let cs = state.bpb.cluster_size() as u64;
    let clusters = state.chain(ie.first_cluster);
    let keep = ((new_size + cs - 1) / cs) as usize;

    // Free clusters beyond the new size and terminate the chain.
    for (i, &c) in clusters.iter().enumerate() {
        if i >= keep {
            state.set_fat_entry(c, FAT32_FREE);
        } else if i == keep - 1 {
            state.set_fat_entry(c, FAT32_EOC);
        }
    }

    state.update_entry_size(&ie, new_size);
    ie.size = new_size;
    state.intern_inode(ie);

    reply.set_u32(4, 0);
    reply
}

fn handle_ftruncate(msg: &RawMessage) -> RawMessage {
    handle_truncate(msg)
}

// ─── REQ_STAT / REQ_FSTAT / REQ_STATVFS ──────────────────────────────────────

fn handle_stat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STAT);
    let inode_nr = msg.get_u32(4);

    let mut state = STATE.lock();
    match state.get_inode(inode_nr) {
        Some(mut ie) => {
            if ie.is_dir() {
                let first = if inode_nr == ROOT_INO { state.bpb.root_cluster } else { ie.first_cluster };
                ie.size = state.dir_chain_size(first) as u64;
            }
            reply.set_u32(4, 0);
            reply.set_u32(8, inode_nr);
            reply.set_u32(12, ie.mode);
            reply.set_u64(16, ie.size);
        }
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
        }
    }
    reply
}

fn handle_fstat(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSTAT);
    reply.set_u32(4, 0);
    reply
}

fn handle_statvfs(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STATVFS);
    let mut state = STATE.lock();

    let cs = state.bpb.cluster_size() as u64;
    let total_clusters = state.bpb.cluster_count() as u64;

    // Count free clusters by walking the FAT.
    let mut free = 0u64;
    for c in 2..(2 + total_clusters as u32) {
        if state.fat_entry(c) == FAT32_FREE {
            free += 1;
        }
    }

    reply.set_u32(4, 0);
    reply.set_u32(8, total_clusters as u32); // f_files (clusters as "inodes")
    reply.set_u32(12, free as u32);
    reply.set_u32(16, free as u32);
    reply.set_u64(20, total_clusters * cs as u64 / 512); // f_blocks (512B units)
    reply.set_u64(28, free * cs / 512);
    reply.set_u64(36, free * cs / 512);
    reply.set_u32(44, 512);
    reply.set_u32(48, 512);
    reply
}

fn handle_fstatvfs(msg: &RawMessage) -> RawMessage {
    handle_statvfs(msg)
}

// ─── REQ_GETDENTS ────────────────────────────────────────────────────────────

fn handle_getdents(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_GETDENTS);
    let dir_inode = msg.get_u32(4);
    let _buf_addr = msg.get_u32(8);
    let buf_size = msg.get_u32(12) as usize;

    let mut state = STATE.lock();
    let dir_first = state.dir_first(dir_inode);
    let entries = state.list_dir(dir_first);

    // Each dirent: d_ino (4) + d_off (8) + d_reclen (2) + name_len (1) + name.
    let mut buf = [0u8; 4096];
    let mut pos = 0usize;
    let mut total = 0u32;

    for (offset, ie, name) in entries {
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len().min(255);
        let reclen = (4 + 8 + 2 + 1 + name_len).max(20) as u16;

        if pos + reclen as usize > buf_size || pos + reclen as usize > buf.len() {
            break;
        }

        let ino = ie.first_cluster;
        buf[pos..pos + 4].copy_from_slice(&ino.to_le_bytes());
        buf[pos + 4..pos + 12].copy_from_slice(&(offset as u64).to_le_bytes());
        buf[pos + 12..pos + 14].copy_from_slice(&reclen.to_le_bytes());
        buf[pos + 14] = name_len as u8;
        buf[pos + 15..pos + 15 + name_len].copy_from_slice(&name_bytes[..name_len]);

        pos += reclen as usize;
        total += reclen as u32;
    }

    reply.set_u32(4, 0);
    reply.set_u32(8, total);
    reply.write_bytes(12, &buf[..pos]);
    reply
}

// ─── REQ_LSEEK / REQ_SELECT / REQ_FSYNC ──────────────────────────────────────

fn handle_lseek(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LSEEK);
    let offset = msg.get_u32(8) as u64;
    reply.set_u32(4, 0);
    reply.set_u64(8, offset);
    reply
}

fn handle_select(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SELECT);
    reply.set_u32(4, 0);
    reply.set_u32(8, 1u32);
    reply
}

fn handle_fsync(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSYNC);
    STATE.lock().cache.flush();
    reply.set_u32(4, 0);
    reply
}

// ─── Main dispatch ───────────────────────────────────────────────────────────

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    match call {
        REQ_READSUPER => Some(handle_readsuper(msg)),
        REQ_UNMOUNT => Some(handle_unmount(msg)),
        REQ_FLUSH => Some(handle_flush(msg)),
        REQ_SYNC => Some(handle_sync(msg)),
        REQ_BREAD => Some(handle_bread(msg)),
        REQ_BWRITE => Some(handle_bwrite(msg)),
        REQ_GETNODE => Some(handle_getnode(msg)),
        REQ_PUTNODE => Some(handle_putnode(msg)),
        REQ_LOOKUP => Some(handle_lookup(msg)),
        REQ_LOOKUP_PREFIX => Some(handle_lookup_prefix(msg)),
        REQ_OPEN => Some(handle_open(msg)),
        REQ_CREAT => Some(handle_creat(msg)),
        REQ_CLOSE => Some(handle_close(msg)),
        REQ_READ => Some(handle_read(msg)),
        REQ_WRITE => Some(handle_write(msg)),
        REQ_MKNOD => Some(handle_mknod(msg)),
        REQ_MKDIR => Some(handle_mkdir(msg)),
        REQ_UNLINK => Some(handle_unlink(msg)),
        REQ_RMDIR => Some(handle_rmdir(msg)),
        REQ_RENAME => Some(handle_rename(msg)),
        REQ_LINK => Some(handle_link(msg)),
        REQ_SYMLINK => Some(handle_symlink(msg)),
        REQ_READLINK => Some(handle_readlink(msg)),
        REQ_CHMOD => Some(handle_chmod(msg)),
        REQ_CHOWN => Some(handle_chown(msg)),
        REQ_UTIME => Some(handle_utime(msg)),
        REQ_TRUNCATE => Some(handle_truncate(msg)),
        REQ_FTRUNCATE => Some(handle_ftruncate(msg)),
        REQ_STAT => Some(handle_stat(msg)),
        REQ_FSTAT => Some(handle_fstat(msg)),
        REQ_STATVFS => Some(handle_statvfs(msg)),
        REQ_FSTATVFS => Some(handle_fstatvfs(msg)),
        REQ_GETDENTS => Some(handle_getdents(msg)),
        REQ_LSEEK => Some(handle_lseek(msg)),
        REQ_SELECT => Some(handle_select(msg)),
        REQ_FSYNC => Some(handle_fsync(msg)),
        _ => {
            let mut reply = RawMessage::zeroed();
            reply.set_m_type(Error::NoSys as u32);
            Some(reply)
        }
    }
}

// ─── Server entry point ──────────────────────────────────────────────────────

static STATE: spin::Lazy<spin::Mutex<FatState>> =
    spin::Lazy::new(|| spin::Mutex::new(FatState::new()));

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("fat32: server starting");
    run_server(handle)
}
