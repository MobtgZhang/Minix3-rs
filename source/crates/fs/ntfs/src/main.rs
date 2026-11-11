//! NTFS file system server.
//!
//! This module implements an NTFS filesystem server covering:
//! - Boot sector / BIOS information block parsing (cluster geometry, MFT LCN,
//!   MFT record size, index block size)
//! - MFT record reading with update-sequence (fixup) application, and MFT
//!   record writing with fixup generation
//! - Attribute enumeration (resident and non-resident), including
//!   $STANDARD_INFORMATION, $FILE_NAME, $DATA, $INDEX_ROOT,
//!   $INDEX_ALLOCATION and $BITMAP
//! - Data run list decoding and encoding (sparse encoding, sign-extended
//!   LCN deltas)
//! - Directory index handling: small directories in $INDEX_ROOT, larger ones
//!   spilled into $INDEX_ALLOCATION INDX blocks tracked by $BITMAP
//! - File read/write with resident-to-non-resident conversion and run-list
//!   extension, cluster allocation through the $Bitmap file (MFT record 6)
//! - MFT record allocation by scanning records 24 and above (skipping the
//!   system records), matching how in-kernel implementations bootstrap
//! - creat/mkdir/unlink/rmdir/rename/truncate/symlink/stat/statvfs/getdents
//!   with POSIX errno semantics
//!
//! Inode model: the inode number of a file is its MFT record number; the
//! root directory is record 5.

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

// Attribute parsing and UTF-16 name decoding need a small heap.
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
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

// ─── Boot sector / volume geometry ───────────────────────────────────────────

/// NTFS boot sector (BIOS information block), parsed from sector 0.
#[derive(Clone, Copy)]
struct Boot {
    bytes_per_sector: u16,
    /// Sectors per cluster (or log2 of cluster bytes when encoded >= 0x80).
    sectors_per_cluster_enc: u8,
    total_sectors: u64,
    /// LCN of the MFT.
    mft_lcn: u64,
    /// LCN of the MFT mirror.
    mft_mirror_lcn: u64,
    /// MFT record size encoding (byte at 0x44).
    record_size_enc: u8,
    /// Index block size encoding (byte at 0x4C).
    index_size_enc: u8,
}

impl Boot {
    fn parse(sector: &[u8; 512]) -> Option<Self> {
        if &sector[3..11] != b"NTFS    " {
            return None;
        }
        let bps = u16::from_le_bytes([sector[0x0B], sector[0x0C]]);
        let spc = sector[0x0D];
        if bps != 512 || spc == 0 {
            return None;
        }
        let reserved = u16::from_le_bytes([sector[0x0E], sector[0x0F]]);
        if reserved != 0 {
            return None;
        }
        let total_sectors = u64::from_le_bytes([
            sector[0x28], sector[0x29], sector[0x2A], sector[0x2B],
            sector[0x2C], sector[0x2D], sector[0x2E], sector[0x2F],
        ]);
        let mft_lcn = u64::from_le_bytes([
            sector[0x30], sector[0x31], sector[0x32], sector[0x33],
            sector[0x34], sector[0x35], sector[0x36], sector[0x37],
        ]);
        let mft_mirror_lcn = u64::from_le_bytes([
            sector[0x38], sector[0x39], sector[0x3A], sector[0x3B],
            sector[0x3C], sector[0x3D], sector[0x3E], sector[0x3F],
        ]);
        let record_size_enc = sector[0x44];
        let index_size_enc = sector[0x4C];

        if total_sectors == 0 {
            return None;
        }

        Some(Boot {
            bytes_per_sector: bps,
            sectors_per_cluster_enc: spc,
            total_sectors,
            mft_lcn,
            mft_mirror_lcn,
            record_size_enc,
            index_size_enc,
        })
    }

    /// Cluster size in bytes. Encodings below 0x80 count sectors; encodings
    /// at or above 0x80 are negative log2 of the byte count.
    fn cluster_size(&self) -> u64 {
        let spc = self.sectors_per_cluster_enc;
        if spc < 0x80 {
            self.bytes_per_sector as u64 * spc as u64
        } else {
            1u64 << (256u16 - spc as u16)
        }
    }

    fn sectors_per_cluster(&self) -> u64 {
        let spc = self.sectors_per_cluster_enc;
        if spc < 0x80 {
            spc as u64
        } else {
            (1u64 << (256u16 - spc as u16)) / self.bytes_per_sector as u64
        }
    }

    /// Size of an MFT record in bytes (usually 1024).
    fn record_size(&self) -> u64 {
        let enc = self.record_size_enc;
        if enc < 0x80 {
            enc as u64 * self.cluster_size()
        } else {
            1u64 << (256u16 - enc as u16)
        }
    }

    /// Size of an index allocation block in bytes (usually 4096).
    fn index_block_size(&self) -> u64 {
        let enc = self.index_size_enc;
        if enc < 0x80 {
            enc as u64 * self.cluster_size()
        } else {
            1u64 << (256u16 - enc as u16)
        }
    }
}

// ─── Data runs ───────────────────────────────────────────────────────────────

/// One decoded run of a data run list. `vcn` is the starting VCN (in
/// clusters), `lcn` the starting LCN (invalid when `sparse`), `len` the run
/// length in clusters.
#[derive(Clone, Copy, Debug)]
struct Run {
    vcn: u64,
    lcn: u64,
    len: u64,
    sparse: bool,
}

/// Sign-extend a little-endian two's-complement field of `n` bytes.
fn sign_extend_le(bytes: &[u8]) -> i64 {
    let mut v: i64 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        v |= (b as i64) << (8 * i);
    }
    // Sign-extend from the top byte.
    let bits = 8 * bytes.len();
    if bits < 64 && (v >> (bits - 1)) & 1 != 0 {
        v |= !0i64 << bits;
    }
    v
}

/// Minimal little-endian encoding of a non-negative value.
fn le_bytes_min(v: u64) -> Vec<u8> {
    let n = if v == 0 {
        1
    } else {
        (64 - v.leading_zeros() as usize + 7) / 8
    };
    let mut out = Vec::new();
    for i in 0..n {
        out.push((v >> (8 * i)) as u8);
    }
    out
}

/// Minimal signed little-endian encoding of a (possibly negative) value.
fn le_bytes_signed(v: i64) -> Vec<u8> {
    let mut n = 1usize;
    loop {
        let bits = 8 * n;
        let masked = if bits >= 64 { v } else { v >> bits };
        if masked == 0 || masked == -1 {
            break;
        }
        n += 1;
        if n >= 8 {
            break;
        }
    }
    let mut out = Vec::new();
    for i in 0..n {
        out.push((v >> (8 * i)) as u8);
    }
    out
}

/// Decode a data run list into runs.
fn parse_runs(data: &[u8]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut vcn: u64 = 0;
    let mut lcn: i64 = 0;
    let mut i = 0usize;

    while i < data.len() {
        let header = data[i];
        if header == 0 {
            break;
        }
        let len_f = (header & 0x0F) as usize;
        let off_f = ((header >> 4) & 0x07) as usize;
        i += 1;
        if len_f == 0 || len_f > 8 || i + len_f > data.len() {
            break;
        }
        let run_len = {
            let mut v = 0u64;
            for k in 0..len_f {
                v |= (data[i + k] as u64) << (8 * k);
            }
            v
        };
        i += len_f;

        if off_f > 0 {
            if off_f > 8 || i + off_f > data.len() {
                break;
            }
            let delta = sign_extend_le(&data[i..i + off_f]);
            i += off_f;
            lcn = lcn.wrapping_add(delta);
            runs.push(Run {
                vcn,
                lcn: lcn as u64,
                len: run_len,
                sparse: false,
            });
        } else {
            runs.push(Run {
                vcn,
                lcn: 0,
                len: run_len,
                sparse: true,
            });
        }
        vcn += run_len;
    }
    runs
}

/// Encode runs back into a data run list.
fn encode_runs(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prev_lcn: i64 = 0;
    for r in runs {
        if r.sparse {
            let len_b = le_bytes_min(r.len);
            out.push(len_b.len() as u8); // offset field 0 => sparse
            out.extend_from_slice(&len_b);
        } else {
            let len_b = le_bytes_min(r.len);
            let delta: i64 = (r.lcn as i64).wrapping_sub(prev_lcn);
            let off_b = le_bytes_signed(delta);
            out.push(((off_b.len() as u8) << 4) | len_b.len() as u8);
            out.extend_from_slice(&len_b);
            out.extend_from_slice(&off_b);
            prev_lcn = r.lcn as i64;
        }
    }
    out.push(0);
    out
}

/// Find the run containing VCN `v` (VCNs in clusters).
fn run_for_vcn(runs: &[Run], v: u64) -> Option<(Run, u64)> {
    for r in runs {
        if r.sparse {
            continue;
        }
        if v >= r.vcn && v < r.vcn + r.len {
            return Some((*r, v - r.vcn));
        }
    }
    None
}

// ─── Attribute parsing ───────────────────────────────────────────────────────

// Attribute type codes.
const AT_STANDARD_INFO: u32 = 0x10;
const AT_FILE_NAME: u32 = 0x30;
const AT_DATA: u32 = 0x80;
const AT_INDEX_ROOT: u32 = 0x90;
const AT_INDEX_ALLOCATION: u32 = 0xA0;
const AT_BITMAP: u32 = 0xB0;
const AT_REPARSE_POINT: u32 = 0xC0;
const AT_END: u32 = 0xFFFF_FFFF;

// MFT record flags.
const REC_IN_USE: u16 = 0x0001;
const REC_DIRECTORY: u16 = 0x0002;

/// First MFT record number available for user files (records 0..24 are the
/// system files: $MFT, $MFTMirr, ..., $Bitmap, $Boot, $BadClus...).
const FIRST_USER_RECORD: u32 = 24;

/// Root directory MFT record number.
const ROOT_INO: u32 = 5;

/// One attribute parsed out of an MFT record.
#[derive(Clone)]
struct AttrInfo {
    attr_type: u32,
    name_len: u8,
    attr_id: u16,
    /// Raw attribute bytes (including the header); used to rebuild records.
    raw: Vec<u8>,
    // Resident part.
    value: Vec<u8>,
    // Non-resident part.
    non_resident: bool,
    first_vcn: u64,
    last_vcn: u64,
    runs: Vec<Run>,
    alloc_size: u64,
    real_size: u64,
    init_size: u64,
}

impl AttrInfo {
    /// Find the first unnamed attribute of the given type.
    fn find<'a>(attrs: &'a [AttrInfo], attr_type: u32) -> Option<&'a AttrInfo> {
        attrs.iter().find(|a| a.attr_type == attr_type && a.name_len == 0)
    }

    /// Effective data length (resident value length or real size).
    fn data_len(&self) -> u64 {
        if self.non_resident {
            self.real_size
        } else {
            self.value.len() as u64
        }
    }
}

/// Parse all attributes of an MFT record (fixup must already be applied).
fn parse_attrs(record: &[u8]) -> Vec<AttrInfo> {
    let mut attrs = Vec::new();
    if record.len() < 0x30 {
        return attrs;
    }
    let bytes_used = u32::from_le_bytes([
        record[0x18], record[0x19], record[0x1A], record[0x1B],
    ]) as usize;
    let mut off = u16::from_le_bytes([record[0x14], record[0x15]]) as usize;

    while off + 16 <= bytes_used && off + 16 <= record.len() {
        let attr_type = u32::from_le_bytes([
            record[off], record[off + 1], record[off + 2], record[off + 3],
        ]);
        if attr_type == AT_END {
            break;
        }
        let len = u32::from_le_bytes([
            record[off + 4], record[off + 5], record[off + 6], record[off + 7],
        ]) as usize;
        if len < 16 || off + len > record.len() {
            break;
        }
        let raw = Vec::from(&record[off..off + len]);
        let name_len = record[off + 9];
        let attr_id = u16::from_le_bytes([record[off + 14], record[off + 15]]);
        let non_resident = record[off + 8] != 0;

        let mut attr = AttrInfo {
            attr_type,
            name_len,
            attr_id,
            raw,
            value: Vec::new(),
            non_resident,
            first_vcn: 0,
            last_vcn: 0,
            runs: Vec::new(),
            alloc_size: 0,
            real_size: 0,
            init_size: 0,
        };

        if non_resident {
            if off + 0x40 <= record.len() {
                attr.first_vcn = u64::from_le_bytes(record[off + 0x10..off + 0x18]
                    .try_into()
                    .unwrap_or([0u8; 8]));
                attr.last_vcn = u64::from_le_bytes(record[off + 0x18..off + 0x20]
                    .try_into()
                    .unwrap_or([0u8; 8]));
                let runs_off = u16::from_le_bytes([
                    record[off + 0x20], record[off + 0x21],
                ]) as usize;
                attr.alloc_size = u64::from_le_bytes(record[off + 0x28..off + 0x30]
                    .try_into()
                    .unwrap_or([0u8; 8]));
                attr.real_size = u64::from_le_bytes(record[off + 0x30..off + 0x38]
                    .try_into()
                    .unwrap_or([0u8; 8]));
                attr.init_size = u64::from_le_bytes(record[off + 0x38..off + 0x40]
                    .try_into()
                    .unwrap_or([0u8; 8]));
                if off + runs_off <= record.len() {
                    attr.runs = parse_runs(&record[off + runs_off..off + len]);
                }
            }
        } else {
            let vlen = u32::from_le_bytes([
                record[off + 0x10], record[off + 0x11],
                record[off + 0x12], record[off + 0x13],
            ]) as usize;
            let voff = u16::from_le_bytes([
                record[off + 0x14], record[off + 0x15],
            ]) as usize;
            if voff <= len && vlen <= len.saturating_sub(voff) {
                attr.value = Vec::from(&record[off + voff..off + voff + vlen]);
            }
        }

        attrs.push(attr);
        off += len;
    }
    attrs
}

/// Build a resident attribute blob.
fn resident_blob(attr_type: u32, value: &[u8], attr_id: u16) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&attr_type.to_le_bytes());
    b.extend_from_slice(&((16 + value.len()) as u32).to_le_bytes());
    b.push(0); // non-resident flag
    b.push(0); // name length
    b.extend_from_slice(&16u16.to_le_bytes()); // value offset
    b.extend_from_slice(&0u16.to_le_bytes()); // flags
    b.extend_from_slice(&attr_id.to_le_bytes());
    b.extend_from_slice(value);
    b
}

/// Build a non-resident attribute blob (single-level run list).
fn nonresident_blob(
    attr_type: u32,
    first_vcn: u64,
    last_vcn: u64,
    runs: &[Run],
    alloc_size: u64,
    real_size: u64,
    init_size: u64,
    attr_id: u16,
) -> Vec<u8> {
    let run_bytes = encode_runs(runs);
    let mut b = Vec::new();
    b.extend_from_slice(&attr_type.to_le_bytes());
    b.extend_from_slice(&((0x40 + run_bytes.len()) as u32).to_le_bytes());
    b.push(1); // non-resident flag
    b.push(0); // name length
    b.extend_from_slice(&0x40u16.to_le_bytes()); // runs offset
    b.extend_from_slice(&0u16.to_le_bytes()); // flags
    b.extend_from_slice(&attr_id.to_le_bytes());
    b.extend_from_slice(&first_vcn.to_le_bytes());
    b.extend_from_slice(&last_vcn.to_le_bytes());
    b.extend_from_slice(&0x40u16.to_le_bytes()); // data runs offset
    b.extend_from_slice(&0u16.to_le_bytes()); // compression unit
    b.extend_from_slice(&0u32.to_le_bytes()); // padding
    b.extend_from_slice(&alloc_size.to_le_bytes());
    b.extend_from_slice(&real_size.to_le_bytes());
    b.extend_from_slice(&init_size.to_le_bytes());
    b.extend_from_slice(&run_bytes);
    b
}

// ─── Name / time helpers ─────────────────────────────────────────────────────

/// Decode a UTF-16LE byte string into a String (surrogate pairs supported).
fn utf16_to_string(bytes: &[u8]) -> String {
    let mut units = Vec::new();
    for chunk in bytes.chunks(2) {
        if chunk.len() == 2 {
            units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
    }
    let mut out = String::new();
    let mut i = 0usize;
    while i < units.len() {
        let u = units[i];
        if (0xD800..0xDC00).contains(&u) && i + 1 < units.len() {
            let lo = units[i + 1];
            if (0xDC00..0xE000).contains(&lo) {
                let cp = 0x10000u32
                    + (((u as u32) & 0x3FF) << 10)
                    + ((lo as u32) & 0x3FF);
                if let Some(c) = char::from_u32(cp) {
                    out.push(c);
                }
                i += 2;
                continue;
            }
        }
        if let Some(c) = char::from_u32(u as u32) {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// Encode a string into UTF-16LE bytes.
fn string_to_utf16(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for c in s.chars() {
        let cp = c as u32;
        if cp < 0x10000 {
            out.extend_from_slice(&(cp as u16).to_le_bytes());
        } else {
            let v = cp - 0x10000;
            let hi = (0xD800 + (v >> 10)) as u16;
            let lo = (0xDC00 + (v & 0x3FF)) as u16;
            out.extend_from_slice(&hi.to_le_bytes());
            out.extend_from_slice(&lo.to_le_bytes());
        }
    }
    out
}

/// Extract the file name from a $FILE_NAME attribute value (index key).
fn name_from_file_name(value: &[u8]) -> Option<String> {
    if value.len() < 0x42 {
        return None;
    }
    let name_len = value[0x40] as usize;
    if 0x42 + name_len * 2 > value.len() {
        return None;
    }
    Some(utf16_to_string(&value[0x42..0x42 + name_len * 2]))
}

/// Parent MFT record number from a $FILE_NAME value.
fn parent_from_file_name(value: &[u8]) -> u32 {
    if value.len() < 8 {
        return ROOT_INO;
    }
    let mut b = [0u8; 8];
    b.copy_from_slice(&value[0..8]);
    (u64::from_le_bytes(b) & 0xFFFF_FFFF_FFFF) as u32
}

/// Windows FILETIME (100ns ticks since 1601) to POSIX seconds.
fn filetime_to_unix(t: u64) -> u32 {
    if t == 0 {
        return 0;
    }
    ((t / 10_000_000).saturating_sub(11_644_473_600)) as u32
}

// ─── Index entries ───────────────────────────────────────────────────────────

/// One directory entry collected from an index (root or INDX block).
#[derive(Clone)]
struct DirEntry {
    /// Target MFT record number (low 32 bits of the file reference).
    file_ref: u32,
    /// Raw $FILE_NAME key bytes of the entry.
    key: Vec<u8>,
}

impl DirEntry {
    fn name(&self) -> Option<String> {
        name_from_file_name(&self.key)
    }
}

const INDEX_ENTRY_HDR: usize = 16;

/// Parse index entries from a raw entry area (`area` starts at the first
/// entry; `count_bytes` bounds the scan).
fn parse_index_entries(area: &[u8], count_bytes: usize) -> Vec<DirEntry> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + INDEX_ENTRY_HDR <= count_bytes && pos + INDEX_ENTRY_HDR <= area.len() {
        let file_ref = u64::from_le_bytes(area[pos..pos + 8].try_into().unwrap_or([0u8; 8]));
        let size = u16::from_le_bytes([area[pos + 8], area[pos + 9]]) as usize;
        let key_len = u16::from_le_bytes([area[pos + 10], area[pos + 11]]) as usize;
        let flags = u32::from_le_bytes([
            area[pos + 12], area[pos + 13], area[pos + 14], area[pos + 15],
        ]);
        if file_ref == 0 || size < INDEX_ENTRY_HDR {
            break; // end entry / corrupt
        }
        if pos + size <= area.len() && pos + 16 + key_len <= area.len() {
            let key = Vec::from(&area[pos + 16..pos + 16 + key_len]);
            out.push(DirEntry {
                file_ref: (file_ref & 0xFFFF_FFFF) as u32,
                key,
            });
        }
        if flags & 0x02 != 0 {
            break; // last entry flag
        }
        pos += size;
    }
    out
}

/// Serialize one index entry (leaf, no sub-node).
fn index_entry_bytes(key: &[u8]) -> Vec<u8> {
    let payload = INDEX_ENTRY_HDR + key.len();
    let size = (payload + 7) & !7;
    let mut b = Vec::new();
    b.extend_from_slice(&0u64.to_le_bytes()); // file_ref patched by caller
    b.extend_from_slice(&(size as u16).to_le_bytes());
    b.extend_from_slice(&(key.len() as u16).to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // flags: leaf
    b.extend_from_slice(key);
    while b.len() < size {
        b.push(0);
    }
    b
}

/// Serialize the mandatory end entry.
fn index_end_entry() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0u64.to_le_bytes()); // file_ref = 0 => end
    b.extend_from_slice(&24u16.to_le_bytes()); // entry size
    b.extend_from_slice(&0u16.to_le_bytes()); // key size
    b.extend_from_slice(&0x02u32.to_le_bytes()); // flags: last
    b.extend_from_slice(&[0u8; 8]); // padding (sub-node VCN space)
    b
}

/// Build a $FILE_NAME key for `name` under `parent`, preserving the sizes
/// and times of an existing key when given.
fn make_file_name_key(parent: u32, name: &str, old_key: Option<&[u8]>) -> Vec<u8> {
    let name_u = string_to_utf16(name);
    let mut key = vec![0u8; 0x42 + name_u.len()];
    if let Some(old) = old_key {
        if old.len() >= 0x42 {
            key[..0x42].copy_from_slice(&old[..0x42]);
        }
    }
    key[0..8].copy_from_slice(&((parent as u64) | (1u64 << 48)).to_le_bytes());
    key[0x40] = name.len() as u8;
    key[0x41] = 3; // namespace: WIN32
    key[0x42..].copy_from_slice(&name_u);
    key
}

// ─── MFT record header constants ─────────────────────────────────────────────

const MFT_HDR_SIZE: usize = 0x30; // "FILE" header, before the USA
const ATTRS_OFF_SMALL: usize = 0x38;

/// Apply the update-sequence (fixup) check to a freshly read MFT record,
/// restoring the original sector-tail bytes from the USA array.
fn apply_fixup(record: &mut [u8]) -> bool {
    if record.len() < 0x30 {
        return false;
    }
    let usao = u16::from_le_bytes([record[0x04], record[0x05]]) as usize;
    let usac = u16::from_le_bytes([record[0x06], record[0x07]]) as usize;
    if usao < 0x30 || usac < 1 || usao + usac * 2 > record.len() {
        return false;
    }
    let seq = [record[usao], record[usao + 1]];
    for i in 1..usac {
        let tail = i * 512;
        if tail > record.len() {
            return false;
        }
        // The tail bytes must currently hold the sequence number.
        if record[tail - 2] != seq[0] || record[tail - 1] != seq[1] {
            return false;
        }
        record[tail - 2] = record[usao + i * 2];
        record[tail - 1] = record[usao + i * 2 + 1];
    }
    true
}

/// Re-apply the fixup on a modified record: store each sector's final two
/// bytes into the USA array and replace them with the sequence number.
fn generate_fixup(record: &mut [u8]) {
    let usao = u16::from_le_bytes([record[0x04], record[0x05]]) as usize;
    let usac = u16::from_le_bytes([record[0x06], record[0x07]]) as usize;
    if usao < 0x30 || usac < 1 || usao + usac * 2 > record.len() {
        return;
    }
    for i in 1..usac {
        let tail = i * 512;
        if tail > record.len() {
            return;
        }
        record[usao + i * 2] = record[tail - 2];
        record[usao + i * 2 + 1] = record[tail - 1];
        record[tail - 2] = record[usao];
        record[tail - 1] = record[usao + 1];
    }
}

// ─── Server state ────────────────────────────────────────────────────────────

const MAX_INODES: usize = 256;

/// In-memory inode record: attributes NTFS does not store natively (POSIX
/// mode) plus cached geometry so repeated lookups skip MFT rereads.
#[derive(Clone)]
struct CachedInode {
    parent: u32,
    is_dir: bool,
    size: u64,
    mode: u32,
    nlinks: u32,
    mtime: u32,
}

struct NtfsState {
    mounted: bool,
    device: u32,
    boot: Boot,
    cache: SectorCache,
    /// Run list of the $MFT $DATA attribute (record 0); None until first
    /// mount. Records outside the parsed runs are assumed contiguous.
    mft_runs: Option<Vec<Run>>,
    inodes: [Option<(u32, CachedInode)>; MAX_INODES],
}

impl NtfsState {
    const fn new() -> Self {
        Self {
            mounted: false,
            device: 0,
            boot: Boot {
                bytes_per_sector: 512,
                sectors_per_cluster_enc: 8,
                total_sectors: 0,
                mft_lcn: 0,
                mft_mirror_lcn: 0,
                record_size_enc: 0xF6,
                index_size_enc: 0x01,
            },
            cache: SectorCache::new(),
            mft_runs: None,
            inodes: [const { None }; MAX_INODES],
        }
    }

    fn cluster_size(&self) -> u64 {
        self.boot.cluster_size()
    }

    fn record_size(&self) -> u64 {
        self.boot.record_size()
    }

    fn index_block_size(&self) -> u64 {
        self.boot.index_block_size()
    }

    fn sectors_per_cluster(&self) -> u64 {
        self.boot.sectors_per_cluster()
    }

    /// Sector holding byte `byte_off` of the cluster at LCN `lcn`.
    fn lcn_sector(&self, lcn: u64, byte_off: u64) -> u32 {
        (lcn * self.sectors_per_cluster() + byte_off / 512) as u32
    }

    fn magic_eq(rec: &[u8], m: &[u8]) -> bool {
        rec.len() >= m.len() && &rec[..m.len()] == m
    }

    /// First sector of MFT record `n` (records are 512-aligned because the
    /// record size is a multiple of 512).
    fn mft_record_start_sector(&self, n: u32) -> Option<u32> {
        let off = n as u64 * self.record_size();
        let cs = self.cluster_size();
        let vcn = off / cs;
        let within = off % cs;
        let lcn = if let Some(runs) = &self.mft_runs {
            let (r, d) = run_for_vcn(runs, vcn)?;
            r.lcn + d
        } else {
            self.boot.mft_lcn + vcn
        };
        Some(self.lcn_sector(lcn, within))
    }

    /// Read `bytes` bytes starting at 512-byte-aligned sector `start`.
    fn read_bytes_at(&mut self, start: u32, bytes: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for i in 0..(bytes + 511) / 512 {
            out.extend_from_slice(&self.cache.read(start + i as u32));
        }
        out.truncate(bytes);
        Some(out)
    }

    /// Write `bytes` (len multiple of 512) starting at sector `start`.
    fn write_bytes_at(&mut self, start: u32, bytes: &[u8]) {
        for (i, chunk) in bytes.chunks(512).enumerate() {
            if chunk.len() != 512 {
                break;
            }
            let mut buf = [0u8; 512];
            buf.copy_from_slice(chunk);
            self.cache.write(start + i as u32, &buf);
        }
    }

    /// Read an MFT record with fixup applied. Returns the raw record (which
    /// may be all zeros for a never-used record slot).
    fn read_mft_record(&mut self, n: u32) -> Option<Vec<u8>> {
        let rs = self.record_size() as usize;
        if n == 0 && self.mft_runs.is_none() {
            // Bootstrap: $MFT record 0 is contiguous at mft_lcn.
            let start = (self.boot.mft_lcn * self.sectors_per_cluster()) as u32;
            let mut rec = self.read_bytes_at(start, rs)?;
            if !apply_fixup(&mut rec) {
                return None;
            }
            let attrs = parse_attrs(&rec);
            if let Some(d) = AttrInfo::find(&attrs, AT_DATA) {
                if d.non_resident {
                    self.mft_runs = Some(d.runs.clone());
                }
            }
            return Some(rec);
        }
        let start = self.mft_record_start_sector(n)?;
        let mut rec = self.read_bytes_at(start, rs)?;
        apply_fixup(&mut rec);
        Some(rec)
    }

    /// Write back a record previously read with `read_mft_record`: the USA
    /// array still holds the original sector tails, so only the tails need
    /// to be re-stamped with the sequence number.
    fn write_raw_record(&mut self, n: u32, rec: &[u8]) {
        let mut rec = Vec::from(rec);
        generate_fixup(&mut rec);
        if let Some(start) = self.mft_record_start_sector(n) {
            self.write_bytes_at(start, &rec);
        }
    }

    /// Build a complete MFT record from attribute blobs and write it.
    fn write_record(
        &mut self,
        n: u32,
        blobs: &[Vec<u8>],
        is_dir: bool,
        links: u16,
        seq: u16,
    ) -> Result<(), Error> {
        let rs = self.record_size() as usize;
        let usac = rs / 512 + 1;
        let attrs_off = ((0x30 + 2 * usac) + 7) & !7;
        let bytes_used = attrs_off
            + blobs.iter().map(|b| b.len()).sum::<usize>()
            + 8; // END marker

        if bytes_used > rs {
            return Err(Error::NoSpc);
        }

        let mut rec = vec![0u8; rs];
        rec[0..4].copy_from_slice(b"FILE");
        rec[4..6].copy_from_slice(&0x30u16.to_le_bytes()); // USA offset
        rec[6..8].copy_from_slice(&(usac as u16).to_le_bytes());
        // LSN (8 bytes) left zero.
        rec[0x10..0x12].copy_from_slice(&seq.to_le_bytes());
        rec[0x12..0x14].copy_from_slice(&links.to_le_bytes());
        rec[0x14..0x16].copy_from_slice(&(attrs_off as u16).to_le_bytes());
        let flags = REC_IN_USE | if is_dir { REC_DIRECTORY } else { 0 };
        rec[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
        rec[0x18..0x1C].copy_from_slice(&(bytes_used as u32).to_le_bytes());
        rec[0x1C..0x20].copy_from_slice(&(rs as u32).to_le_bytes());
        // Base record reference (8 bytes) left zero.
        rec[0x28..0x2A].copy_from_slice(&((blobs.len() as u16) + 4).to_le_bytes());
        rec[0x2C..0x30].copy_from_slice(&n.to_le_bytes());

        // USA area: sequence number first.
        rec[0x30..0x32].copy_from_slice(&seq.to_le_bytes());

        let mut off = attrs_off;
        for blob in blobs {
            rec[off..off + blob.len()].copy_from_slice(blob);
            off += blob.len();
        }
        rec[off..off + 4].copy_from_slice(&AT_END.to_le_bytes());

        generate_fixup(&mut rec);
        if let Some(start) = self.mft_record_start_sector(n) {
            self.write_bytes_at(start, &rec);
            Ok(())
        } else {
            Err(Error::Io)
        }
    }

    /// Look up (or fetch and cache) a file's inode record.
    fn get_inode(&mut self, n: u32) -> Option<CachedInode> {
        if let Some(slot) = self.inodes.iter().find(|s| matches!(s, Some((ino, _)) if *ino == n)) {
            if let Some((_, ie)) = slot {
                return Some(ie.clone());
            }
        }
        let rec = self.read_mft_record(n)?;
        if rec.len() < 0x30 || !Self::magic_eq(&rec, b"FILE") {
            return None;
        }
        let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
        let links = u16::from_le_bytes([rec[0x12], rec[0x13]]) as u32;
        let is_dir = flags & REC_DIRECTORY != 0;

        let attrs = parse_attrs(&rec);
        let mut size = 0u64;
        let mut mtime = 0u32;
        let mut parent = ROOT_INO;
        if let Some(d) = AttrInfo::find(&attrs, AT_DATA) {
            size = d.data_len();
        }
        if let Some(si) = AttrInfo::find(&attrs, AT_STANDARD_INFO) {
            if si.value.len() >= 16 {
                let t = u64::from_le_bytes(si.value[8..16].try_into().unwrap_or([0u8; 8]));
                mtime = filetime_to_unix(t);
            }
        }
        if let Some(fn_) = AttrInfo::find(&attrs, AT_FILE_NAME) {
            if fn_.value.len() >= 8 {
                parent = parent_from_file_name(&fn_.value);
            }
        }

        let mode = if is_dir {
            S_IFDIR | 0o755
        } else if AttrInfo::find(&attrs, AT_REPARSE_POINT).is_some() {
            S_IFLNK | 0o777
        } else {
            S_IFREG | 0o644
        };
        let nlinks = if is_dir { 2 } else { links.max(1) };

        let ie = CachedInode {
            parent,
            is_dir,
            size,
            mode,
            nlinks,
            mtime,
        };
        self.intern_inode(n, ie.clone());
        Some(ie)
    }

    /// Cache an inode record (keyed by MFT record number).
    fn intern_inode(&mut self, n: u32, ie: CachedInode) {
        if let Some(slot) = self.inodes.iter_mut().find(|s| matches!(s, Some((ino, _)) if *ino == n)) {
            if let Some((_, existing)) = slot {
                *existing = ie;
                return;
            }
        }
        for slot in &mut self.inodes {
            if slot.is_none() {
                *slot = Some((n, ie));
                return;
            }
        }
        // Table full: replace slot 0.
        self.inodes[0] = Some((n, ie));
    }
}

// ─── Directory index handling ────────────────────────────────────────────────

impl NtfsState {
    /// Collect every live directory entry (from $INDEX_ROOT and all valid
    /// $INDEX_ALLOCATION INDX blocks).
    fn list_index_entries(&mut self, dir_rec: u32) -> Result<Vec<DirEntry>, Error> {
        let rec = self.read_mft_record(dir_rec).ok_or(Error::Io)?;
        if !Self::magic_eq(&rec, b"FILE") {
            return Err(Error::NoEnt);
        }
        let attrs = parse_attrs(&rec);
        let mut entries = Vec::new();

        if let Some(root) = AttrInfo::find(&attrs, AT_INDEX_ROOT) {
            let v = &root.value;
            if v.len() >= 0x20 {
                let es = u32::from_le_bytes([
                    v[0x14], v[0x15], v[0x16], v[0x17],
                ]) as usize;
                entries.extend(parse_index_entries(&v[0x20..], es));
            }
        }

        if let Some(ia) = AttrInfo::find(&attrs, AT_INDEX_ALLOCATION) {
            if ia.non_resident {
                let block_size = self.index_block_size();
                let cs = self.cluster_size();
                let bpc = (block_size / cs).max(1) as u64;
                let nblocks = ia.alloc_size / block_size;

                // Directory $BITMAP: 1 bit per block.
                let bitmap = match AttrInfo::find(&attrs, AT_BITMAP) {
                    Some(bm) if !bm.non_resident => bm.value.clone(),
                    _ => Vec::new(),
                };

                for b in 0..nblocks {
                    let byte = (b / 8) as usize;
                    let bit = (b % 8) as u8;
                    if byte >= bitmap.len() || bitmap[byte] & (1 << bit) == 0 {
                        continue; // block not allocated
                    }
                    // Read the block via the $INDEX_ALLOCATION runs.
                    let mut block = Vec::new();
                    let mut ok = true;
                    for k in 0..bpc {
                        match run_for_vcn(&ia.runs, b * bpc + k) {
                            Some((r, d)) => {
                                let sec = self.lcn_sector(r.lcn + d, 0);
                                block.extend_from_slice(&self.cache.read(sec));
                            }
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok || block.len() < 0x28 {
                        continue;
                    }
                    if !Self::magic_eq(&block, b"INDX") {
                        continue;
                    }
                    apply_fixup(&mut block);
                    let es = u32::from_le_bytes([
                        block[0x1C], block[0x1D], block[0x1E], block[0x1F],
                    ]) as usize;
                    entries.extend(parse_index_entries(&block[0x28..], es));
                }
            }
        }

        Ok(entries)
    }

    /// Serialize a directory's entries into $INDEX_ROOT (when everything
    /// fits) or into $INDEX_ALLOCATION INDX blocks, and rewrite the
    /// directory's MFT record.
    fn rebuild_index(&mut self, dir_rec: u32, entries: Vec<DirEntry>) -> Result<(), Error> {
        let rec = self.read_mft_record(dir_rec).ok_or(Error::Io)?;
        if !Self::magic_eq(&rec, b"FILE") {
            return Err(Error::NoEnt);
        }
        let attrs = parse_attrs(&rec);
        let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
        let links = u16::from_le_bytes([rec[0x12], rec[0x13]]);
        let seq = u16::from_le_bytes([rec[0x10], rec[0x11]]);
        let rs = self.record_size() as usize;

        // Serialize all live entries.
        let mut entry_bytes = Vec::new();
        for e in &entries {
            let mut eb = index_entry_bytes(&e.key);
            // Patch the file reference into the entry.
            eb[0..8].copy_from_slice(&((e.file_ref as u64) | (1u64 << 48)).to_le_bytes());
            entry_bytes.extend_from_slice(&eb);
        }
        let total = entry_bytes.len();
        let end = index_end_entry();

        // Bytes of all non-index attributes (kept verbatim).
        let mut other_blobs: Vec<Vec<u8>> = Vec::new();
        for a in &attrs {
            if matches!(a.attr_type, AT_INDEX_ROOT | AT_INDEX_ALLOCATION | AT_BITMAP) {
                continue;
            }
            other_blobs.push(a.raw.clone());
        }

        let usac = rs / 512 + 1;
        let attrs_off = ((0x30 + 2 * usac) + 7) & !7;
        let other_bytes: usize = other_blobs.iter().map(|b| b.len()).sum();

        let block_size = self.index_block_size();
        let cs = self.cluster_size();
        let bpc = (block_size / cs).max(1) as u64;

        // Root-only serialization.
        let root_value_len = 0x20 + total + end.len();
        let root_attr_len = 16 + root_value_len;

        if attrs_off + other_bytes + root_attr_len + 8 <= rs {
            // Everything fits in $INDEX_ROOT: free any spilled blocks.
            self.free_dir_index_blocks(&attrs);

            let mut value = Vec::new();
            value.extend_from_slice(&AT_FILE_NAME.to_le_bytes()); // indexed attr
            value.extend_from_slice(&0u32.to_le_bytes()); // collation
            value.extend_from_slice(&(block_size as u32).to_le_bytes());
            value.push(bpc as u8);
            value.extend_from_slice(&[0u8; 3]);
            value.extend_from_slice(&0x10u32.to_le_bytes()); // entries offset
            value.extend_from_slice(&(total as u32).to_le_bytes()); // entries size
            value.extend_from_slice(&((total + 24) as u32).to_le_bytes()); // allocated
            value.extend_from_slice(&0u32.to_le_bytes()); // flags: leaf
            value.extend_from_slice(&entry_bytes);
            value.extend_from_slice(&end);

            let root_blob = resident_blob(AT_INDEX_ROOT, &value, 3);
            other_blobs.push(root_blob);
            return self.write_record(dir_rec, &other_blobs, true, links, seq);
        }

        // Spill into INDX blocks: free old allocation first.
        self.free_dir_index_blocks(&attrs);

        let capacity = (block_size - 0x28 - 24) as usize;
        let mut nblocks = 0usize;
        {
            let mut left = total;
            loop {
                if left == 0 {
                    nblocks = nblocks.max(1);
                    break;
                }
                left = left.saturating_sub(capacity);
                nblocks += 1;
                if left == 0 {
                    break;
                }
            }
        }

        // Allocate clusters for the blocks and build the run list.
        let mut runs: Vec<Run> = Vec::new();
        let mut allocated: Vec<u32> = Vec::new();
        for b in 0..(nblocks as u64) {
            for k in 0..bpc {
                let c = self.alloc_cluster().ok_or(Error::NoSpc)?;
                self.zero_cluster(c);
                allocated.push(c);
                runs.push(Run {
                    vcn: b * bpc + k,
                    lcn: c as u64,
                    len: 1,
                    sparse: false,
                });
            }
        }

        // Directory $BITMAP: one bit per block.
        let bitmap_len = ((nblocks + 7) / 8).max(8);
        let mut bitmap = vec![0u8; bitmap_len];
        for b in 0..nblocks {
            bitmap[b / 8] |= 1 << (b % 8);
        }

        // Write the INDX blocks.
        let mut pos = 0usize;
        for b in 0..nblocks {
            let chunk_end = ((b + 1) * capacity).min(total);
            let chunk = &entry_bytes[pos..chunk_end];
            pos = chunk_end;

            let usac_b = (block_size as usize) / 512 + 1;
            let mut block = vec![0u8; block_size as usize];
            block[0..4].copy_from_slice(b"INDX");
            block[4..6].copy_from_slice(&0x30u16.to_le_bytes());
            block[6..8].copy_from_slice(&(usac_b as u16).to_le_bytes());
            // LSN (8 bytes) zero.
            block[0x10..0x18].copy_from_slice(&((b as u64 * bpc)).to_le_bytes()); // VCN
            block[0x18..0x1C].copy_from_slice(&0x10u32.to_le_bytes()); // entries offset
            block[0x1C..0x20].copy_from_slice(&(chunk.len() as u32).to_le_bytes());
            block[0x20..0x24].copy_from_slice(&((block_size as usize - 0x28) as u32).to_le_bytes());
            block[0x24..0x28].copy_from_slice(&0u32.to_le_bytes()); // flags: leaf
            block[0x28..0x28 + chunk.len()].copy_from_slice(chunk);
            let end_off = 0x28 + chunk.len();
            block[end_off..end_off + end.len()].copy_from_slice(&end);

            generate_fixup(&mut block);
            // Write the block cluster by cluster.
            for k in 0..bpc {
                if let Some((r, d)) = run_for_vcn(&runs, b as u64 * bpc + k) {
                    let sec = self.lcn_sector(r.lcn + d, 0);
                    let start = k as usize * cs as usize;
                    let bytes = &block[start..(start + cs as usize).min(block.len())];
                    self.write_cluster_bytes(sec, bytes);
                }
            }
        }

        // $INDEX_ALLOCATION attribute.
        let ia_blob = nonresident_blob(
            AT_INDEX_ALLOCATION,
            0,
            (nblocks as u64 * bpc) - 1,
            &runs,
            nblocks as u64 * bpc * cs,
            nblocks as u64 * block_size,
            nblocks as u64 * block_size,
            2,
        );

        // Node $INDEX_ROOT pointing at block 0.
        let mut value = Vec::new();
        value.extend_from_slice(&AT_FILE_NAME.to_le_bytes());
        value.extend_from_slice(&0u32.to_le_bytes());
        value.extend_from_slice(&(block_size as u32).to_le_bytes());
        value.push(bpc as u8);
        value.extend_from_slice(&[0u8; 3]);

        let first = entries.first().cloned().unwrap_or(DirEntry {
            file_ref: 0,
            key: make_file_name_key(ROOT_INO, ".", None),
        });
        let key = &first.key;
        let payload = INDEX_ENTRY_HDR + key.len();
        let node_entry_size = ((payload + 7) & !7) + 8; // + sub-node VCN

        value.extend_from_slice(&0x10u32.to_le_bytes()); // entries offset
        value.extend_from_slice(&(node_entry_size as u32).to_le_bytes());
        value.extend_from_slice(&((node_entry_size + 24) as u32).to_le_bytes());
        value.extend_from_slice(&1u32.to_le_bytes()); // flags: node
        value.extend_from_slice(&((first.file_ref as u64) | (1u64 << 48)).to_le_bytes());
        value.extend_from_slice(&(node_entry_size as u16).to_le_bytes());
        value.extend_from_slice(&(key.len() as u16).to_le_bytes());
        value.extend_from_slice(&1u32.to_le_bytes()); // flags: sub-node
        value.extend_from_slice(key);
        while value.len() < 0x20 + ((payload + 7) & !7) {
            value.push(0);
        }
        value.extend_from_slice(&0u64.to_le_bytes()); // sub-node VCN = 0
        value.extend_from_slice(&end);

        let root_blob = resident_blob(AT_INDEX_ROOT, &value, 3);
        let bitmap_blob = resident_blob(AT_BITMAP, &bitmap, 1);

        other_blobs.push(ia_blob);
        other_blobs.push(bitmap_blob);
        other_blobs.push(root_blob);
        self.write_record(dir_rec, &other_blobs, true, links, seq)
    }

    /// Free the clusters backing a directory's $INDEX_ALLOCATION and drop
    /// the $INDEX_ALLOCATION / $BITMAP attributes.
    fn free_dir_index_blocks(&mut self, attrs: &[AttrInfo]) {
        if let Some(ia) = AttrInfo::find(attrs, AT_INDEX_ALLOCATION) {
            if ia.non_resident {
                for r in &ia.runs {
                    if !r.sparse {
                        for c in r.lcn..r.lcn + r.len {
                            self.free_cluster(c as u32);
                        }
                    }
                }
            }
        }
    }

    /// Find a directory entry by name (case-insensitive, matching the
    /// WIN32 namespace behaviour).
    fn find_entry(&mut self, dir_rec: u32, name: &str) -> Result<Option<DirEntry>, Error> {
        let entries = self.list_index_entries(dir_rec)?;
        for e in entries {
            if let Some(n) = e.name() {
                if n.eq_ignore_ascii_case(name) {
                    return Ok(Some(e));
                }
            }
        }
        Ok(None)
    }
}

// ─── Cluster bitmap ($Bitmap, MFT record 6) ──────────────────────────────────

const BITMAP_RECORD: u32 = 6;

impl NtfsState {
    /// Runs of the $Bitmap file's $DATA attribute.
    fn bitmap_data(&mut self) -> Option<(Vec<Run>, u64)> {
        let rec = self.read_mft_record(BITMAP_RECORD)?;
        if !Self::magic_eq(&rec, b"FILE") {
            return None;
        }
        let attrs = parse_attrs(&rec);
        let d = AttrInfo::find(&attrs, AT_DATA)?;
        if d.non_resident {
            Some((d.runs.clone(), d.real_size))
        } else {
            None
        }
    }

    /// Read the bitmap bit for cluster `c`.
    fn cluster_bit(&mut self, c: u32) -> bool {
        let byte_idx = (c / 8) as u64;
        let (runs, size) = match self.bitmap_data() {
            Some(x) => x,
            None => return true, // treat as used when the bitmap is unreadable
        };
        if byte_idx >= size {
            return true; // beyond bitmap => treat as used
        }
        let cs = self.cluster_size();
        let vcn = byte_idx / cs;
        let off = byte_idx % cs;
        match run_for_vcn(&runs, vcn) {
            Some((r, d)) => {
                let sec = self.lcn_sector(r.lcn + d, off);
                let s = self.cache.read(sec);
                (s[(off % 512) as usize] >> (c % 8)) & 1 != 0
            }
            None => true,
        }
    }

    /// Set or clear the bitmap bit for cluster `c`.
    fn set_cluster_bit(&mut self, c: u32, value: bool) {
        let byte_idx = (c / 8) as u64;
        let (runs, _size) = match self.bitmap_data() {
            Some(x) => x,
            None => return,
        };
        let cs = self.cluster_size();
        let vcn = byte_idx / cs;
        let off = byte_idx % cs;
        if let Some((r, d)) = run_for_vcn(&runs, vcn) {
            let sec = self.lcn_sector(r.lcn + d, off);
            let mut s = self.cache.read(sec);
            let mask = 1u8 << (c % 8);
            if value {
                s[(off % 512) as usize] |= mask;
            } else {
                s[(off % 512) as usize] &= !mask;
            }
            self.cache.write(sec, &s);
        }
    }

    /// Allocate one free data cluster (returns None when the volume is full).
    fn alloc_cluster(&mut self) -> Option<u32> {
        let total = (self.boot.total_sectors / self.sectors_per_cluster()) as u32;
        let _ = self.bitmap_data()?; // bail out when the bitmap is unavailable
        for c in 0..total {
            if !self.cluster_bit(c) {
                self.set_cluster_bit(c, true);
                return Some(c);
            }
        }
        None
    }

    fn free_cluster(&mut self, c: u32) {
        self.set_cluster_bit(c, false);
    }

    /// Zero all sectors of cluster `c` (write-through so the zeros persist
    /// even if the cache slot is evicted).
    fn zero_cluster(&mut self, c: u32) {
        let spc = self.sectors_per_cluster() as u32;
        let zero = [0u8; 512];
        let start = (c as u64 * spc as u64) as u32;
        for i in 0..spc {
            self.cache.write_through(start + i, &zero);
        }
    }

    /// Write a byte range at a 512-aligned position inside a cluster.
    fn write_cluster_bytes(&mut self, start_sector: u32, bytes: &[u8]) {
        let mut off = 0usize;
        let mut sec = start_sector;
        while off < bytes.len() {
            let chunk = (512usize).min(bytes.len() - off);
            let mut buf = [0u8; 512];
            buf[..chunk].copy_from_slice(&bytes[off..off + chunk]);
            if chunk == 512 {
                self.cache.write(sec, &buf);
            } else {
                let mut cur = self.cache.read(sec);
                cur[..chunk].copy_from_slice(&buf[..chunk]);
                self.cache.write(sec, &cur);
            }
            off += chunk;
            sec += 1;
        }
    }

    /// Allocate a free MFT record number (scan from the first user record;
    /// this mirrors how in-kernel implementations bootstrap record
    /// allocation without a separate MFT bitmap on disk). Returns the
    /// record number and its existing sequence number + 1.
    fn alloc_mft_record(&mut self) -> Result<(u32, u16), Error> {
        let rec_size = self.record_size();
        // Determine how many records exist from $MFT's $DATA size.
        let rec0 = self.read_mft_record(0).ok_or(Error::Io)?;
        let attrs0 = parse_attrs(&rec0);
        let total_records = match AttrInfo::find(&attrs0, AT_DATA) {
            Some(d) => (d.data_len() / rec_size) as u32,
            None => return Err(Error::Io),
        };
        if total_records == 0 {
            return Err(Error::Io);
        }

        for n in FIRST_USER_RECORD..total_records {
            let rec = match self.read_mft_record(n) {
                Some(r) => r,
                None => continue,
            };
            let free = if Self::magic_eq(&rec, b"FILE") {
                let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
                flags & REC_IN_USE == 0
            } else {
                // Zeroed or unknown: usable as a fresh record.
                rec.iter().all(|&b| b == 0)
            };
            if free {
                let seq = if Self::magic_eq(&rec, b"FILE") {
                    u16::from_le_bytes([rec[0x10], rec[0x11]]).wrapping_add(1)
                } else {
                    1
                };
                return Ok((n, seq));
            }
        }
        Err(Error::NoSpc)
    }

    /// Free an MFT record (clear the in-use flag).
    fn free_mft_record(&mut self, n: u32) {
        if let Some(mut rec) = self.read_mft_record(n) {
            if Self::magic_eq(&rec, b"FILE") {
                let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
                let flags = flags & !REC_IN_USE;
                rec[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
                self.write_raw_record(n, &rec);
            }
        }
    }
}

// ─── File data I/O ───────────────────────────────────────────────────────────

impl NtfsState {
    /// The (first unnamed) $DATA attribute of a file.
    fn data_attr(&mut self, n: u32) -> Result<Option<AttrInfo>, Error> {
        let rec = self.read_mft_record(n).ok_or(Error::Io)?;
        if !Self::magic_eq(&rec, b"FILE") {
            return Err(Error::NoEnt);
        }
        let attrs = parse_attrs(&rec);
        Ok(AttrInfo::find(&attrs, AT_DATA).cloned())
    }

    /// Read bytes from a $DATA attribute at `offset` into `buf`; returns the
    /// number of bytes read.
    fn read_data(&mut self, attr: &AttrInfo, offset: u64, buf: &mut [u8]) -> usize {
        if attr.non_resident {
            let cs = self.cluster_size();
            let real = attr.real_size;
            let mut pos = offset;
            let mut done = 0usize;

            while done < buf.len() && pos < real {
                let vcn = pos / cs;
                let in_cluster = (pos % cs) as usize;
                let to_copy = ((cs as usize) - in_cluster)
                    .min(buf.len() - done)
                    .min((real - pos) as usize);

                match run_for_vcn(&attr.runs, vcn) {
                    Some((r, d)) => {
                        let sec = self.lcn_sector(r.lcn + d, in_cluster as u64);
                        let mut src = in_cluster;
                        let mut sec = sec;
                        let mut got = 0usize;
                        while got < to_copy {
                            let s = self.cache.read(sec);
                            let chunk = (512 - (src % 512)).min(to_copy - got);
                            buf[done..done + chunk]
                                .copy_from_slice(&s[(src % 512)..(src % 512) + chunk]);
                            done += chunk;
                            got += chunk;
                            src += chunk;
                            sec += 1;
                        }
                    }
                    None => {
                        // Sparse hole: zeros.
                        for b in &mut buf[done..done + to_copy] {
                            *b = 0;
                        }
                        done += to_copy;
                    }
                }
                pos += to_copy as u64;
            }
            done
        } else {
            let v = &attr.value;
            if offset >= v.len() as u64 {
                return 0;
            }
            let start = offset as usize;
            let end = start + buf.len().min(v.len() - start);
            buf[..end - start].copy_from_slice(&v[start..end]);
            end - start
        }
    }

    /// Write bytes to a $DATA attribute at `offset`, converting from
    /// resident to non-resident or extending the run list as needed.
    /// Returns bytes written.
    fn write_data(&mut self, n: u32, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let rec = self.read_mft_record(n).ok_or(Error::Io)?;
        if !Self::magic_eq(&rec, b"FILE") {
            return Err(Error::NoEnt);
        }
        let attrs = parse_attrs(&rec);
        let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
        let links = u16::from_le_bytes([rec[0x12], rec[0x13]]);
        let seq = u16::from_le_bytes([rec[0x10], rec[0x11]]);
        let is_dir = flags & REC_DIRECTORY != 0;
        let rs = self.record_size() as usize;
        let cs = self.cluster_size();

        let data_attr_idx = attrs
            .iter()
            .position(|a| a.attr_type == AT_DATA && a.name_len == 0)
            .ok_or(Error::NoEnt)?;
        let attr = &attrs[data_attr_idx];

        if !attr.non_resident {
            // Resident: try to grow in-record first.
            let old_len = attr.value.len();
            let new_len = ((offset + data.len() as u64).max(old_len as u64)) as usize;
            let new_attr_len = 16 + new_len;
            let used_now = u32::from_le_bytes([
                rec[0x18], rec[0x19], rec[0x1A], rec[0x1B],
            ]) as usize;
            let slack = used_now - attr.raw.len();
            if attrs_off_of(&rec) + slack + new_attr_len + 8 <= rs {
                // Rewrite resident in place.
                let mut value = attr.value.clone();
                if value.len() < new_len {
                    value.resize(new_len, 0);
                }
                let off = offset as usize;
                value[off..off + data.len()].copy_from_slice(data);

                let mut blobs: Vec<Vec<u8>> = Vec::new();
                for (i, a) in attrs.iter().enumerate() {
                    if i == data_attr_idx {
                        blobs.push(resident_blob(AT_DATA, &value, a.attr_id));
                    } else {
                        blobs.push(a.raw.clone());
                    }
                }
                self.write_record(n, &blobs, is_dir, links, seq)?;
                self.update_inode_size(n, new_len as u64);
                return Ok(data.len());
            }
            // Convert to non-resident.
            let total = (offset + data.len() as u64).max(old_len as u64);
            let clusters = ((total + cs - 1) / cs) as u32;
            let mut runs: Vec<Run> = Vec::new();
            for k in 0..clusters {
                let c = self.alloc_cluster().ok_or(Error::NoSpc)?;
                self.zero_cluster(c);
                runs.push(Run {
                    vcn: k as u64,
                    lcn: c as u64,
                    len: 1,
                    sparse: false,
                });
            }
            let alloc = clusters as u64 * cs;
            let blob = nonresident_blob(
                AT_DATA, 0, clusters as u64 - 1, &runs, alloc, total, total,
                attrs[data_attr_idx].attr_id,
            );

            let mut blobs: Vec<Vec<u8>> = Vec::new();
            for (i, a) in attrs.iter().enumerate() {
                if i == data_attr_idx {
                    blobs.push(blob.clone());
                } else {
                    blobs.push(a.raw.clone());
                }
            }
            self.write_record(n, &blobs, is_dir, links, seq)?;

            // Write the data into the new clusters.
            self.write_nonresident_range(&runs, offset, data, total)?;
            self.update_inode_size(n, total);
            return Ok(data.len());
        }

        // Non-resident write.
        let runs = attr.runs.clone();
        let real = attr.real_size;
        let init = attr.init_size;
        let end = offset + data.len() as u64;

        if end <= real.min(init) {
            // Pure overwrite.
            self.write_nonresident_range(&runs, offset, data, real)?;
            return Ok(data.len());
        }

        // Growth: append clusters as single-cluster runs.
        let clusters_needed = ((end + cs - 1) / cs) as u32;
        let clusters_have = ((attr.alloc_size + cs - 1) / cs) as u32;
        let mut runs = runs;
        let mut alloc = attr.alloc_size;
        if clusters_needed > clusters_have {
            for k in clusters_have..clusters_needed {
                let c = self.alloc_cluster().ok_or(Error::NoSpc)?;
                self.zero_cluster(c);
                runs.push(Run {
                    vcn: k as u64,
                    lcn: c as u64,
                    len: 1,
                    sparse: false,
                });
            }
            alloc = clusters_needed as u64 * cs;
        }

        let blob = nonresident_blob(
            AT_DATA, 0, clusters_needed as u64 - 1, &runs, alloc, end, end,
            attr.attr_id,
        );
        let mut blobs: Vec<Vec<u8>> = Vec::new();
        for (i, a) in attrs.iter().enumerate() {
            if i == data_attr_idx {
                blobs.push(blob.clone());
            } else {
                blobs.push(a.raw.clone());
            }
        }
        self.write_record(n, &blobs, is_dir, links, seq)?;
        self.write_nonresident_range(&runs, offset, data, end)?;
        self.update_inode_size(n, end);
        Ok(data.len())
    }

    /// Write bytes at `offset` into an existing non-resident extent list.
    /// The range must already be covered by allocated clusters.
    fn write_nonresident_range(
        &mut self,
        runs: &[Run],
        offset: u64,
        data: &[u8],
        real: u64,
    ) -> Result<(), Error> {
        let cs = self.cluster_size();
        let mut pos = offset;
        let mut done = 0usize;
        while done < data.len() {
            let vcn = pos / cs;
            let in_cluster = (pos % cs) as usize;
            let to_copy = ((cs as usize) - in_cluster).min(data.len() - done);
            match run_for_vcn(runs, vcn) {
                Some((r, d)) => {
                    let sec = self.lcn_sector(r.lcn + d, in_cluster as u64);
                    let mut src = in_cluster;
                    let mut sec = sec;
                    let mut put = 0usize;
                    while put < to_copy {
                        let mut s = self.cache.read(sec);
                        let chunk = (512 - (src % 512)).min(to_copy - put);
                        s[(src % 512)..(src % 512) + chunk]
                            .copy_from_slice(&data[done..done + chunk]);
                        self.cache.write(sec, &s);
                        done += chunk;
                        put += chunk;
                        src += chunk;
                        sec += 1;
                    }
                }
                None => return Err(Error::Io),
            }
            pos += to_copy as u64;
        }
        let _ = real;
        Ok(())
    }

    /// Update the cached size of an inode.
    fn update_inode_size(&mut self, n: u32, size: u64) {
        if let Some(slot) = self.inodes.iter_mut().find(|s| matches!(s, Some((ino, _)) if *ino == n)) {
            if let Some((_, ie)) = slot {
                ie.size = size;
            }
        }
    }

    /// Free all clusters used by a file's non-resident $DATA.
    fn free_file_clusters(&mut self, n: u32) {
        if let Ok(Some(attr)) = self.data_attr(n) {
            if attr.non_resident {
                for r in &attr.runs {
                    if !r.sparse {
                        for c in r.lcn..r.lcn + r.len {
                            self.free_cluster(c as u32);
                        }
                    }
                }
            }
        }
    }
}

/// Attribute area start offset of a record (parsed from the header).
fn attrs_off_of(rec: &[u8]) -> usize {
    if rec.len() >= 0x16 {
        u16::from_le_bytes([rec[0x14], rec[0x15]]) as usize
    } else {
        ATTRS_OFF_SMALL
    }
}

// ─── REQ_READSUPER ───────────────────────────────────────────────────────────

fn handle_readsuper(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READSUPER);

    let device = msg.get_u32(4);
    let mut state = STATE.lock();

    if state.mounted {
        let total_clusters = (state.boot.total_sectors / state.sectors_per_cluster()) as u32;
        let cs = state.cluster_size() as u32;
        reply.set_u32(4, 0);
        reply.set_u32(8, total_clusters); // ninodes
        reply.set_u32(12, total_clusters); // nzones
        reply.set_u32(16, cs); // block_size
        reply.set_u32(20, 45); // NTFS version tag
        reply.set_u32(24, ROOT_INO);
        return reply;
    }

    state.device = device;
    let sector0 = state.cache.read(0);
    match Boot::parse(&sector0) {
        Some(boot) => {
            state.boot = boot;
            // Prime the $MFT run list (record 0).
            match state.read_mft_record(0) {
                Some(rec) if NtfsState::magic_eq(&rec, b"FILE") => {
                    state.mounted = true;
                    let total_clusters =
                        (boot.total_sectors / boot.sectors_per_cluster()) as u32;
                    let cs = boot.cluster_size() as u32;
                    info!(
                        "ntfs: mounted – cluster_size={}, mft_lcn={}, record_size={}",
                        boot.cluster_size(),
                        boot.mft_lcn,
                        boot.record_size()
                    );
                    reply.set_u32(4, 0);
                    reply.set_u32(8, total_clusters);
                    reply.set_u32(12, total_clusters);
                    reply.set_u32(16, cs);
                    reply.set_u32(20, 45);
                    reply.set_u32(24, ROOT_INO);
                }
                _ => {
                    reply.set_u32(4, Error::Io as u32);
                }
            }
        }
        None => {
            reply.set_u32(4, Error::NoDev as u32);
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
    state.mft_runs = None;
    state.cache.invalidate();
    info!("ntfs: unmounted");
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
    // One 4K block = 8 x 512-byte sectors.
    let mut buf = [0u8; 4096];
    for i in 0..8u32 {
        buf[(i * 512) as usize..((i + 1) * 512) as usize]
            .copy_from_slice(&state.cache.read(block * 8 + i));
    }
    reply.set_u32(4, 0);
    reply.set_u32(8, req_num);
    reply.write_bytes(12, &buf);
    reply
}

fn handle_bwrite(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BWRITE);
    let block = msg.get_u32(4);
    let req_num = msg.get_u32(8);

    let mut state = STATE.lock();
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

/// Serialize an inode into the 64-byte reply buffer (Minix inode layout).
fn inode_to_bytes(ino: u32, ie: &CachedInode) -> [u8; 64] {
    let mut b = [0u8; 64];
    b[0..2].copy_from_slice(&(ie.mode as u16).to_le_bytes());
    b[2..4].copy_from_slice(&0u16.to_le_bytes()); // uid
    b[4..8].copy_from_slice(&(ie.size as u32).to_le_bytes());
    b[8..12].copy_from_slice(&0u32.to_le_bytes()); // atime
    b[12..16].copy_from_slice(&ie.mtime.to_le_bytes());
    b[16..20].copy_from_slice(&ie.mtime.to_le_bytes()); // ctime
    b[20..22].copy_from_slice(&0u16.to_le_bytes()); // gid
    b[22..24].copy_from_slice(&(ie.nlinks as u16).to_le_bytes());
    b[24..28].copy_from_slice(&ino.to_le_bytes()); // zone[0] = record no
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
    let ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            // Unknown inode: report a generic regular file so VFS can still
            // operate on cached handles.
            CachedInode {
                parent: ROOT_INO,
                is_dir: false,
                size: 0,
                mode: S_IFREG | 0o644,
                nlinks: 1,
                mtime: 0,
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

// ─── Name helpers ────────────────────────────────────────────────────────────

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

// ─── REQ_LOOKUP ──────────────────────────────────────────────────────────────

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
        if dir_inode == ROOT_INO {
            reply.set_u32(4, 0);
            reply.set_u32(8, ROOT_INO);
            return reply;
        }
        // The cached inode records the parent (from its $FILE_NAME).
        let parent = state.get_inode(dir_inode).map(|ie| ie.parent).unwrap_or(ROOT_INO);
        reply.set_u32(4, 0);
        reply.set_u32(8, parent);
        return reply;
    }

    let dir_first = if dir_inode == 0 { ROOT_INO } else { dir_inode };
    match state.find_entry(dir_first, &name) {
        Ok(Some(entry)) => {
            let ino = entry.file_ref;
            if state.get_inode(ino).is_none() {
                reply.set_u32(4, Error::Io as u32);
                reply.set_u32(8, 0);
                return reply;
            }
            reply.set_u32(4, 0);
            reply.set_u32(8, ino);
        }
        Ok(None) => {
            reply.set_u32(4, Error::NoEnt as u32);
            reply.set_u32(8, 0);
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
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
    let mode = state.get_inode(inode).map(|ie| ie.mode).unwrap_or(0);
    reply.set_u32(4, 0);
    reply.set_u32(8, mode);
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

    if ie.is_dir {
        // Reading a directory as data is not supported (POSIX EISDIR).
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let file_size = ie.size;
    if offset >= file_size {
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        return reply;
    }

    let remaining = (file_size - offset).min(4096) as usize;
    let to_read = (count as usize).min(remaining).max(1);

    match state.data_attr(inode_nr) {
        Ok(Some(attr)) => {
            let mut buf = vec![0u8; to_read];
            let n = state.read_data(&attr, offset, &mut buf);
            reply.set_u32(4, 0);
            reply.set_u32(8, n as u32);
            reply.write_bytes(12, &buf[..n]);
        }
        _ => {
            reply.set_u32(4, Error::Io as u32);
        }
    }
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

    let ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };

    if ie.is_dir {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    let mut data = [0u8; 4096];
    let to_write = (count as usize).min(4096);
    msg.read_bytes(20, &mut data[..to_write]);

    match state.write_data(inode_nr, offset, &data[..to_write]) {
        Ok(written) => {
            reply.set_u32(4, 0);
            reply.set_u32(8, written as u32);
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
        }
    }
    reply
}

// ─── REQ_CREAT / REQ_MKDIR / REQ_MKNOD ───────────────────────────────────────

/// Attribute blobs for a brand-new file: $STANDARD_INFORMATION,
/// $FILE_NAME and an empty resident $DATA.
fn new_file_blobs(dir: u32, name: &str) -> Vec<Vec<u8>> {
    let si_value = [0u8; 48];
    let fn_key = make_file_name_key(dir, name, None);
    vec![
        resident_blob(AT_STANDARD_INFO, &si_value, 1),
        resident_blob(AT_FILE_NAME, &fn_key, 2),
        resident_blob(AT_DATA, &[], 4),
    ]
}

/// Attribute blobs for a brand-new directory: an empty $INDEX_ROOT.
fn new_dir_blobs(dir: u32, name: &str) -> Vec<Vec<u8>> {
    let si_value = [0u8; 48];
    let fn_key = make_file_name_key(dir, name, None);

    let mut state = STATE.lock();
    let block_size = state.index_block_size() as u32;
    let cs = state.cluster_size();
    let bpc = ((block_size as u64) / cs).max(1) as u8;
    drop(state);

    let mut value = Vec::new();
    value.extend_from_slice(&AT_FILE_NAME.to_le_bytes());
    value.extend_from_slice(&0u32.to_le_bytes());
    value.extend_from_slice(&block_size.to_le_bytes());
    value.push(bpc);
    value.extend_from_slice(&[0u8; 3]);
    value.extend_from_slice(&0x10u32.to_le_bytes());
    value.extend_from_slice(&0u32.to_le_bytes()); // entries size: empty
    value.extend_from_slice(&24u32.to_le_bytes());
    value.extend_from_slice(&0u32.to_le_bytes());
    value.extend_from_slice(&index_end_entry());

    vec![
        resident_blob(AT_STANDARD_INFO, &si_value, 1),
        resident_blob(AT_FILE_NAME, &fn_key, 2),
        resident_blob(AT_INDEX_ROOT, &value, 3),
    ]
}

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
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    if matches!(state.find_entry(dir, &name), Ok(Some(_))) {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let (rec, seq) = match state.alloc_mft_record() {
        Ok(x) => x,
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };

    let blobs = new_file_blobs(dir, &name);
    if let Err(e) = state.write_record(rec, &blobs, false, 1, seq) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    let entry = DirEntry {
        file_ref: rec,
        key: make_file_name_key(dir, &name, None),
    };
    match state.list_index_entries(dir).and_then(|mut entries| {
        entries.push(entry);
        state.rebuild_index(dir, entries)
    }) {
        Ok(()) => {}
        Err(e) => {
            state.free_mft_record(rec);
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    state.intern_inode(
        rec,
        CachedInode {
            parent: dir,
            is_dir: false,
            size: 0,
            mode: S_IFREG | ((msg.get_u32(72) & S_MODE) | 0o644),
            nlinks: 1,
            mtime: 0,
        },
    );

    info!("ntfs: created file '{}' (record {})", name, rec);
    reply.set_u32(4, 0);
    reply.set_u32(8, rec);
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
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    if matches!(state.find_entry(dir, &name), Ok(Some(_))) {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let (rec, seq) = match state.alloc_mft_record() {
        Ok(x) => x,
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };

    let blobs = new_dir_blobs(dir, &name);
    if let Err(e) = state.write_record(rec, &blobs, true, 1, seq) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    let entry = DirEntry {
        file_ref: rec,
        key: make_file_name_key(dir, &name, None),
    };
    match state.list_index_entries(dir).and_then(|mut entries| {
        entries.push(entry);
        state.rebuild_index(dir, entries)
    }) {
        Ok(()) => {}
        Err(e) => {
            state.free_mft_record(rec);
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    let dir_size = state.index_block_size();
    state.intern_inode(
        rec,
        CachedInode {
            parent: dir,
            is_dir: true,
            size: dir_size,
            mode: S_IFDIR | ((msg.get_u32(72) & S_MODE) | 0o755),
            nlinks: 2,
            mtime: 0,
        },
    );

    info!("ntfs: created directory '{}' (record {})", name, rec);
    reply.set_u32(4, 0);
    reply.set_u32(8, rec);
    reply
}

fn handle_mknod(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKNOD);

    let dir_inode = msg.get_u32(4);
    let (_len, name) = read_name(msg, 8, 12, 255);
    let mode = msg.get_u32(72);

    // NTFS cannot represent device/fifo nodes through this server.
    if mode & S_IFMT != S_IFREG {
        reply.set_u32(4, Error::Perm as u32);
        return reply;
    }

    let mut state = STATE.lock();
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    if matches!(state.find_entry(dir, &name), Ok(Some(_))) {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let (rec, seq) = match state.alloc_mft_record() {
        Ok(x) => x,
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };

    let blobs = new_file_blobs(dir, &name);
    if let Err(e) = state.write_record(rec, &blobs, false, 1, seq) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    let entry = DirEntry {
        file_ref: rec,
        key: make_file_name_key(dir, &name, None),
    };
    match state.list_index_entries(dir).and_then(|mut entries| {
        entries.push(entry);
        state.rebuild_index(dir, entries)
    }) {
        Ok(()) => {}
        Err(e) => {
            state.free_mft_record(rec);
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    state.intern_inode(
        rec,
        CachedInode {
            parent: dir,
            is_dir: false,
            size: 0,
            mode: S_IFREG | (mode & S_MODE),
            nlinks: 1,
            mtime: 0,
        },
    );
    reply.set_u32(4, 0);
    reply.set_u32(8, rec);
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
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    let entry = match state.find_entry(dir, &name) {
        Ok(Some(e)) => e,
        Ok(None) => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };
    let target = entry.file_ref;

    let ie = match state.get_inode(target) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };
    if ie.is_dir {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    // Remove the entry from the parent index.
    match state.list_index_entries(dir).and_then(|entries| {
        let kept: Vec<DirEntry> = entries
            .into_iter()
            .filter(|e| !(e.file_ref == target && e.name().as_deref() == Some(&name)))
            .collect();
        state.rebuild_index(dir, kept)
    }) {
        Ok(()) => {}
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    state.free_file_clusters(target);
    state.free_mft_record(target);

    info!("ntfs: unlinked '{}' (record {})", name, target);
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
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    let entry = match state.find_entry(dir, &name) {
        Ok(Some(e)) => e,
        Ok(None) => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };
    let target = entry.file_ref;

    let ie = match state.get_inode(target) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };
    if !ie.is_dir {
        reply.set_u32(4, Error::NotDir as u32);
        return reply;
    }

    // The directory must be empty.
    match state.list_index_entries(target) {
        Ok(entries) if entries.is_empty() => {}
        Ok(_) => {
            reply.set_u32(4, Error::NotEmpty as u32);
            return reply;
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    match state.list_index_entries(dir).and_then(|entries| {
        let kept: Vec<DirEntry> = entries
            .into_iter()
            .filter(|e| !(e.file_ref == target && e.name().as_deref() == Some(&name)))
            .collect();
        state.rebuild_index(dir, kept)
    }) {
        Ok(()) => {}
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    // Free the directory's index blocks and record.
    if let Some(rec) = state.read_mft_record(target) {
        if NtfsState::magic_eq(&rec, b"FILE") {
            let attrs = parse_attrs(&rec);
            state.free_dir_index_blocks(&attrs);
        }
    }
    state.free_mft_record(target);

    info!("ntfs: removed directory '{}' (record {})", name, target);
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
    let old_dir = if old_dir == 0 { ROOT_INO } else { old_dir };
    let new_dir = if new_dir == 0 { ROOT_INO } else { new_dir };

    let entry = match state.find_entry(old_dir, &old_name) {
        Ok(Some(e)) => e,
        Ok(None) => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };
    let target = entry.file_ref;

    if matches!(state.find_entry(new_dir, &new_name), Ok(Some(_))) {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let new_key = make_file_name_key(new_dir, &new_name, Some(&entry.key));

    if old_dir == new_dir {
        match state.list_index_entries(old_dir).and_then(|entries| {
            let kept: Vec<DirEntry> = entries
                .into_iter()
                .filter(|e| !(e.file_ref == target && e.name().as_deref() == Some(&old_name)))
                .collect();
            state.rebuild_index(old_dir, kept)
        }) {
            Ok(()) => {}
            Err(e) => {
                reply.set_u32(4, e as u32);
                return reply;
            }
        }
        // Re-add with the new name in the same directory.
        match state.list_index_entries(old_dir).and_then(|mut entries| {
            entries.push(DirEntry {
                file_ref: target,
                key: new_key.clone(),
            });
            state.rebuild_index(old_dir, entries)
        }) {
            Ok(()) => {}
            Err(e) => {
                reply.set_u32(4, e as u32);
                return reply;
            }
        }
    } else {
        match state.list_index_entries(old_dir).and_then(|entries| {
            let kept: Vec<DirEntry> = entries
                .into_iter()
                .filter(|e| !(e.file_ref == target && e.name().as_deref() == Some(&old_name)))
                .collect();
            state.rebuild_index(old_dir, kept)
        }) {
            Ok(()) => {}
            Err(e) => {
                reply.set_u32(4, e as u32);
                return reply;
            }
        }
        match state.list_index_entries(new_dir).and_then(|mut entries| {
            entries.push(DirEntry {
                file_ref: target,
                key: new_key.clone(),
            });
            state.rebuild_index(new_dir, entries)
        }) {
            Ok(()) => {}
            Err(e) => {
                reply.set_u32(4, e as u32);
                return reply;
            }
        }
    }

    // Patch the child's own $FILE_NAME (parent reference and name).
    if let Some(rec) = state.read_mft_record(target) {
        if NtfsState::magic_eq(&rec, b"FILE") {
            let attrs = parse_attrs(&rec);
            let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
            let links = u16::from_le_bytes([rec[0x12], rec[0x13]]);
            let seq = u16::from_le_bytes([rec[0x10], rec[0x11]]);
            let mut blobs: Vec<Vec<u8>> = Vec::new();
            for a in &attrs {
                if a.attr_type == AT_FILE_NAME && a.name_len == 0 {
                    blobs.push(resident_blob(AT_FILE_NAME, &new_key, a.attr_id));
                } else {
                    blobs.push(a.raw.clone());
                }
            }
            let is_dir = flags & REC_DIRECTORY != 0;
            let _ = state.write_record(target, &blobs, is_dir, links, seq);
        }
    }
    // Refresh the cached parent pointer.
    if let Some(mut ie) = state.get_inode(target) {
        ie.parent = new_dir;
        state.intern_inode(target, ie);
    }

    info!("ntfs: renamed '{}' -> '{}'", old_name, new_name);
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_LINK / REQ_SYMLINK / REQ_READLINK ───────────────────────────────────

fn handle_link(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LINK);
    // NTFS hard links via multiple $FILE_NAME attributes are not supported.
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
    if !state.mounted {
        reply.set_u32(4, Error::NoEnt as u32);
        return reply;
    }
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    if matches!(state.find_entry(dir, &name), Ok(Some(_))) {
        reply.set_u32(4, Error::Exist as u32);
        return reply;
    }

    let (rec, seq) = match state.alloc_mft_record() {
        Ok(x) => x,
        Err(e) => {
            reply.set_u32(4, e as u32);
            return reply;
        }
    };

    // Symlinks are stored as a file with resident $DATA = target plus a
    // $REPARSE_POINT marker so get_inode reports S_IFLNK.
    let si_value = [0u8; 48];
    let fn_key = make_file_name_key(dir, &name, None);
    let mut reparse = Vec::new();
    reparse.extend_from_slice(&0xA000_000Cu32.to_le_bytes()); // IO_REPARSE_TAG_SYMLINK
    reparse.extend_from_slice(&(target.len() as u16).to_le_bytes());
    reparse.extend_from_slice(target.as_bytes());

    let blobs = vec![
        resident_blob(AT_STANDARD_INFO, &si_value, 1),
        resident_blob(AT_FILE_NAME, &fn_key, 2),
        resident_blob(AT_REPARSE_POINT, &reparse, 3),
        resident_blob(AT_DATA, target.as_bytes(), 4),
    ];
    if let Err(e) = state.write_record(rec, &blobs, false, 1, seq) {
        reply.set_u32(4, e as u32);
        return reply;
    }

    let entry = DirEntry {
        file_ref: rec,
        key: fn_key.clone(),
    };
    match state.list_index_entries(dir).and_then(|mut entries| {
        entries.push(entry);
        state.rebuild_index(dir, entries)
    }) {
        Ok(()) => {}
        Err(e) => {
            state.free_mft_record(rec);
            reply.set_u32(4, e as u32);
            return reply;
        }
    }

    state.intern_inode(
        rec,
        CachedInode {
            parent: dir,
            is_dir: false,
            size: target.len() as u64,
            mode: S_IFLNK | 0o777,
            nlinks: 1,
            mtime: 0,
        },
    );
    reply.set_u32(4, 0);
    reply.set_u32(8, rec);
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

    match state.data_attr(inode_nr) {
        Ok(Some(attr)) => {
            let mut buf = vec![0u8; (ie.size.min(255)) as usize];
            let n = state.read_data(&attr, 0, &mut buf);
            reply.set_u32(4, 0);
            reply.set_u32(8, n as u32);
            reply.write_bytes(12, &buf[..n]);
        }
        _ => {
            reply.set_u32(4, Error::Io as u32);
        }
    }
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
        state.intern_inode(inode_nr, ie);
        reply.set_u32(4, 0);
        reply.set_u32(8, mode);
    } else {
        reply.set_u32(4, Error::NoEnt as u32);
    }
    reply
}

fn handle_chown(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHOWN);
    // NTFS stores a security descriptor; ownership changes are a no-op here.
    reply.set_u32(4, 0);
    reply
}

fn handle_utime(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UTIME);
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
    let ie = match state.get_inode(inode_nr) {
        Some(ie) => ie,
        None => {
            reply.set_u32(4, Error::NoEnt as u32);
            return reply;
        }
    };
    if ie.is_dir {
        reply.set_u32(4, Error::IsDir as u32);
        return reply;
    }

    match state.data_attr(inode_nr) {
        Ok(Some(attr)) => {
            if !attr.non_resident {
                // Resident: grow or shrink within the record.
                let rec = match state.read_mft_record(inode_nr) {
                    Some(r) => r,
                    None => {
                        reply.set_u32(4, Error::Io as u32);
                        return reply;
                    }
                };
                let attrs = parse_attrs(&rec);
                let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
                let links = u16::from_le_bytes([rec[0x12], rec[0x13]]);
                let seq = u16::from_le_bytes([rec[0x10], rec[0x11]]);
                let is_dir = flags & REC_DIRECTORY != 0;

                let idx = attrs
                    .iter()
                    .position(|a| a.attr_type == AT_DATA && a.name_len == 0);
                match idx {
                    Some(i) => {
                        let mut value = attrs[i].value.clone();
                        value.resize(new_size as usize, 0);
                        let blob = resident_blob(AT_DATA, &value, attrs[i].attr_id);
                        let mut blobs: Vec<Vec<u8>> = Vec::new();
                        for (k, a) in attrs.iter().enumerate() {
                            if k == i {
                                blobs.push(blob.clone());
                            } else {
                                blobs.push(a.raw.clone());
                            }
                        }
                        match state.write_record(inode_nr, &blobs, is_dir, links, seq) {
                            Ok(()) => {
                                state.update_inode_size(inode_nr, new_size);
                                reply.set_u32(4, 0);
                            }
                            Err(e) => {
                                reply.set_u32(4, e as u32);
                            }
                        }
                    }
                    None => {
                        reply.set_u32(4, Error::Io as u32);
                    }
                }
            } else {
                // Non-resident: shrink or grow the extent list.
                let cs = state.cluster_size();
                let rec = match state.read_mft_record(inode_nr) {
                    Some(r) => r,
                    None => {
                        reply.set_u32(4, Error::Io as u32);
                        return reply;
                    }
                };
                let attrs = parse_attrs(&rec);
                let flags = u16::from_le_bytes([rec[0x16], rec[0x17]]);
                let links = u16::from_le_bytes([rec[0x12], rec[0x13]]);
                let seq = u16::from_le_bytes([rec[0x10], rec[0x11]]);
                let is_dir = flags & REC_DIRECTORY != 0;

                let idx = attrs
                    .iter()
                    .position(|a| a.attr_type == AT_DATA && a.name_len == 0);
                match idx {
                    Some(i) => {
                        let attr = &attrs[i];
                        let keep_vcn = ((new_size + cs - 1) / cs) as u32;
                        let mut kept: Vec<Run> = Vec::new();
                        let mut dropped: Vec<u32> = Vec::new();
                        for r in &attr.runs {
                            if r.sparse {
                                kept.push(*r);
                                continue;
                            }
                            for c in 0..r.len as u32 {
                                let v = r.vcn as u32 + c;
                                if v < keep_vcn {
                                    kept.push(Run {
                                        vcn: r.vcn + c as u64,
                                        lcn: r.lcn + c as u64,
                                        len: 1,
                                        sparse: false,
                                    });
                                } else {
                                    dropped.push((r.lcn + c as u64) as u32);
                                }
                            }
                        }
                        // Merge adjacent single-cluster runs back together.
                        let mut merged: Vec<Run> = Vec::new();
                        for r in kept {
                            if let Some(last) = merged.last_mut() {
                                if !last.sparse
                                    && !r.sparse
                                    && last.lcn + last.len == r.lcn
                                    && last.vcn + last.len == r.vcn
                                {
                                    last.len += r.len;
                                    continue;
                                }
                            }
                            merged.push(r);
                        }
                        for c in dropped {
                            state.free_cluster(c);
                        }

                        let clusters = merged.iter().map(|r| r.len).sum::<u64>();
                        let blob = nonresident_blob(
                            AT_DATA,
                            0,
                            clusters.saturating_sub(1),
                            &merged,
                            clusters * cs,
                            new_size,
                            new_size,
                            attr.attr_id,
                        );
                        let mut blobs: Vec<Vec<u8>> = Vec::new();
                        for (k, a) in attrs.iter().enumerate() {
                            if k == i {
                                blobs.push(blob.clone());
                            } else {
                                blobs.push(a.raw.clone());
                            }
                        }
                        match state.write_record(inode_nr, &blobs, is_dir, links, seq) {
                            Ok(()) => {
                                state.update_inode_size(inode_nr, new_size);
                                reply.set_u32(4, 0);
                            }
                            Err(e) => {
                                reply.set_u32(4, e as u32);
                            }
                        }
                    }
                    None => {
                        reply.set_u32(4, Error::Io as u32);
                    }
                }
            }
        }
        _ => {
            reply.set_u32(4, Error::Io as u32);
        }
    }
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
        Some(ie) => {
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

    let cs = state.cluster_size();
    let total = state.boot.total_sectors / state.sectors_per_cluster();

    // Count free clusters by walking the $Bitmap file.
    let mut free = 0u64;
    for c in 0..(total as u32).min(1_000_000) {
        if !state.cluster_bit(c) {
            free += 1;
        }
    }

    reply.set_u32(4, 0);
    reply.set_u32(8, total as u32); // f_files (clusters as "inodes")
    reply.set_u32(12, free as u32);
    reply.set_u32(16, free as u32);
    reply.set_u64(20, total * cs / 512); // f_blocks (512B units)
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
    let dir = if dir_inode == 0 { ROOT_INO } else { dir_inode };

    match state.list_index_entries(dir) {
        Ok(entries) => {
            let mut buf = [0u8; 4096];
            let mut pos = 0usize;
            let mut total = 0u32;

            for (i, e) in entries.iter().enumerate() {
                let name = e.name().unwrap_or_default();
                let name_bytes = name.as_bytes();
                let name_len = name_bytes.len().min(255);
                let reclen = (4 + 8 + 2 + 1 + name_len).max(20) as u16;

                if pos + reclen as usize > buf_size || pos + reclen as usize > buf.len() {
                    break;
                }

                buf[pos..pos + 4].copy_from_slice(&e.file_ref.to_le_bytes());
                buf[pos + 4..pos + 12].copy_from_slice(&(i as u64).to_le_bytes());
                buf[pos + 12..pos + 14].copy_from_slice(&reclen.to_le_bytes());
                buf[pos + 14] = name_len as u8;
                buf[pos + 15..pos + 15 + name_len]
                    .copy_from_slice(&name_bytes[..name_len]);

                pos += reclen as usize;
                total += reclen as u32;
            }

            reply.set_u32(4, 0);
            reply.set_u32(8, total);
            reply.write_bytes(12, &buf[..pos]);
        }
        Err(e) => {
            reply.set_u32(4, e as u32);
        }
    }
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

static STATE: spin::Lazy<spin::Mutex<NtfsState>> =
    spin::Lazy::new(|| spin::Mutex::new(NtfsState::new()));

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ntfs: server starting");
    run_server(handle)
}
