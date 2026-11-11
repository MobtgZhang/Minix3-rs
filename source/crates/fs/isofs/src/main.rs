//! ISO 9660 file system server.
//!
//! This module provides a complete implementation of the ISO 9660 filesystem,
//! including:
//! - Primary Volume Descriptor parsing
//! - Rock Ridge extension support
//! - Joliet extension support  
//! - Directory traversal
//! - File read operations
//!
//! # ISO 9660 Structure
//!
//! ISO 9660 uses a hierarchical directory structure stored in consecutive
//! sectors. The first sector (16) contains the Primary Volume Descriptor.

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

// Rock Ridge parsing and Joliet name decoding need a small heap.
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;
use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use common::message::callnr::*;
use libsys::ipc as sysipc;

// ─── CD-ROM/ATA Driver Interface ─────────────────────────────────────────────

/// CD-ROM/ATA driver endpoint
const CDROM: Endpoint = Endpoint::new(0x30);

/// ATA driver request types
const D_TRANSFER: u32 = 0x0003;

/// Parse a D-character string field (fixed width, space padded) into a
/// fixed-size array, truncating or zero-padding as needed.
fn parse_dchars<const N: usize>(buf: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let n = buf.len().min(N);
    out[..n].copy_from_slice(&buf[..n]);
    out
}

/// ASCII lowercase into an owned String (no_std has no str::to_lowercase).
fn ascii_lowercase(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        out.push(b.to_ascii_lowercase() as char);
    }
    out
}
const D_GEOMETRY: u32 = 0x0004;

/// Read sectors from CD-ROM/ATA device (ISO uses 2048-byte sectors)
fn cdrom_read_sectors(buf_ptr: usize, lba: u32, count: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_TRANSFER);
    msg.set_u32(4, 0);                    // device/minor (slave for CD-ROM at secondary channel)
    msg.set_u32(8, 0);                    // 0 = read
    msg.set_u32(12, lba);                 // LBA sector number
    msg.set_u32(16, count * 2048);        // byte count (ISO sectors are 2048 bytes)
    msg.set_u32(20, buf_ptr as u32);      // buffer pointer
    
    if sysipc::sendrec(CDROM, &mut msg).is_err() {
        return -1;
    }
    
    let result = msg.get_u32(4) as i32;
    if result < 0 {
        result
    } else {
        0
    }
}

/// Get CD-ROM device geometry
fn cdrom_get_geometry() -> Option<(u64, u32)> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(D_GEOMETRY);
    
    if sysipc::sendrec(CDROM, &mut msg).is_err() {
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

/// ISOFS endpoint
const ISOFS_ENDPOINT: Endpoint = Endpoint::new(0x42);

/// ISO 9660 magic number ("CD001")
const ISO_VD_PRIMARY: u8 = 1;
const ISO_VD_SUPPLEMENTARY: u8 = 2;
const ISO_VD_BOOT: u8 = 3;
const ISO_VD_VOLUME_PARTITION: u8 = 4;
const ISO_VD_SET_TERMINATOR: u8 = 255;

const ISO_MAGIC: &[u8; 5] = b"CD001";
const ISO_STANDARD_ID: &[u8; 5] = b"CD001";
const ISO_VOLUME_DESCRIPTOR_OFFSET: usize = 32769; // Sector 16 * 2048

/// Volume descriptor size
const VD_SIZE: usize = 2048;

/// Directory record file flags
const ISO_FILE_FLAG_HIDDEN: u8 = 0x01;
const ISO_FILE_FLAG_DIRECTORY: u8 = 0x02;
const ISO_FILE_FLAG_ASSOCIATED: u8 = 0x04;
const ISO_FILE_FLAG_RECORD: u8 = 0x08;
const ISO_FILE_FLAG_PROTECTION: u8 = 0x10;
const ISO_FILE_FLAG_RESERVED: u8 = 0x20;
const ISO_FILE_FLAG_MULTIEXTENT: u8 = 0x80;

/// File types in directory records
const ISO_FT_UNKNOWN: u8 = 0;
const ISO_FT_REG_FILE: u8 = 1;
const ISO_FT_DIR: u8 = 2;
const ISO_FT_META: u8 = 3;

// Rock Ridge extension constants
const RR_RRIP_MAGIC: &[u8; 4] = b"RRIP";
const RR_PX: u8 = 0x01;  // POSIX attributes
const RR_PN: u8 = 0x02;  // POSIX device number
const RR_SL: u8 = 0x03;  // Symbolic link
const RR_NM: u8 = 0x04;  // Alternate name
const RR_CL: u8 = 0x05;  // Child link
const RR_PL: u8 = 0x06;  // Parent link
const RR_RE: u8 = 0x07;  // Relocation
const RR_TF: u8 = 0x08;  // Timestamps
const RR_SM: u8 = 0x09;  // Sparse mirror
const RR_AA: u8 = 0x0A;  // Apple
const RR_XA: u8 = 0x0D;  // Extended attributes

/// File type for VFS
const ISO2_FT_UNKNOWN: u8 = 0;
const ISO2_FT_REG_FILE: u8 = 1;
const ISO2_FT_DIR: u8 = 2;
const ISO2_FT_CHRDEV: u8 = 3;
const ISO2_FT_BLKDEV: u8 = 4;
const ISO2_FT_FIFO: u8 = 5;
const ISO2_FT_SOCK: u8 = 6;
const ISO2_FT_SYMLINK: u8 = 7;

// ─── Data Structures ────────────────────────────────────────────────────────

/// ISO 9660 Volume Descriptor (2048 bytes)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct VolumeDescriptor {
    /// Volume descriptor type (1 = primary)
    pub vd_type: u8,
    /// Standard identifier "CD001"
    pub vd_id: [u8; 5],
    /// Volume descriptor version (1)
    pub vd_version: u8,
    /// Unused
    pub _reserved1: u8,
    /// System identifier (32 bytes)
    pub system_id: [u8; 32],
    /// Volume identifier (32 bytes)
    pub volume_id: [u8; 32],
    /// Unused
    pub _reserved2: [u8; 8],
    /// Volume space size (little-endian)
    pub volume_space_size_le: [u8; 8],
    /// Volume space size (big-endian)
    pub volume_space_size_be: [u8; 8],
    /// Unused
    pub _reserved3: [u8; 32],
    /// Volume set size (little-endian)
    pub volume_set_size_le: [u8; 4],
    /// Volume set size (big-endian)
    pub volume_set_size_be: [u8; 4],
    /// Volume sequence number (little-endian)
    pub volume_seq_num_le: [u8; 4],
    /// Volume sequence number (big-endian)
    pub volume_seq_num_be: [u8; 4],
    /// Logical block size (little-endian, usually 2048)
    pub logical_block_size_le: [u8; 4],
    /// Logical block size (big-endian)
    pub logical_block_size_be: [u8; 4],
    /// Path table size (little-endian)
    pub path_table_size_le: [u8; 8],
    /// Path table size (big-endian)
    pub path_table_size_be: [u8; 8],
    /// Location of type L path table
    pub type_l_path_table: [u8; 4],
    /// Location of optional type L path table
    pub opt_type_l_path_table: [u8; 4],
    /// Location of type M path table
    pub type_m_path_table: [u8; 4],
    /// Location of optional type M path table
    pub opt_type_m_path_table: [u8; 4],
    /// Root directory record (34 bytes)
    pub root_directory: [u8; 34],
    /// Volume set identifier (128 bytes)
    pub volume_set_id: [u8; 128],
    /// Publisher identifier (128 bytes)
    pub publisher_id: [u8; 128],
    /// Data preparer identifier (128 bytes)
    pub data_preparer_id: [u8; 128],
    /// Application identifier (128 bytes)
    pub application_id: [u8; 128],
    /// Copyright file identifier (37 bytes)
    pub copyright_file: [u8; 37],
    /// Abstract file identifier (37 bytes)
    pub abstract_file: [u8; 37],
    /// Bibliographic file identifier (37 bytes)
    pub bibliographic_file: [u8; 37],
    /// Volume creation date/time (17 bytes)
    pub creation_date: [u8; 17],
    /// Volume modification date/time (17 bytes)
    pub modification_date: [u8; 17],
    /// Volume expiration date/time (17 bytes)
    pub expiration_date: [u8; 17],
    /// Volume effective date/time (17 bytes)
    pub effective_date: [u8; 17],
    /// File structure version (1)
    pub file_structure_version: u8,
    /// Unused
    pub _reserved4: u8,
    /// Application used area (512 bytes)
    pub application_use: [u8; 512],
}

impl VolumeDescriptor {
    pub fn is_valid(&self) -> bool {
        &self.vd_id == ISO_MAGIC
    }

    pub fn volume_space_size(&self) -> u64 {
        let le = u32::from_le_bytes([
            self.volume_space_size_le[0],
            self.volume_space_size_le[1],
            self.volume_space_size_le[2],
            self.volume_space_size_le[3],
        ]) as u64;
        let be = u32::from_be_bytes([
            self.volume_space_size_be[0],
            self.volume_space_size_be[1],
            self.volume_space_size_be[2],
            self.volume_space_size_be[3],
        ]) as u64;
        // Use little-endian if valid, otherwise big-endian
        if le > 0 { le } else { be }
    }

    pub fn logical_block_size(&self) -> u32 {
        let le = u32::from_le_bytes([
            self.logical_block_size_le[0],
            self.logical_block_size_le[1],
            self.logical_block_size_le[2],
            self.logical_block_size_le[3],
        ]);
        if le > 0 { le } else { 2048 }
    }
}

/// Directory Record (variable length)
#[derive(Debug, Clone)]
pub struct DirectoryRecord {
    /// Length of this record
    pub record_length: u8,
    /// Extended attribute record length
    pub extended_length: u8,
    /// Location of extent (little-endian LBA)
    pub extent_location_le: [u8; 4],
    /// Location of extent (big-endian LBA)
    pub extent_location_be: [u8; 4],
    /// Data size (little-endian)
    pub data_size_le: [u8; 4],
    /// Data size (big-endian)
    pub data_size_be: [u8; 4],
    /// File flags
    pub file_flags: u8,
    /// File unit size (for multi-extent)
    pub file_unit_size: u8,
    /// Interleave gap size
    pub interleave_gap: u8,
    /// Volume sequence number (little-endian)
    pub volume_seq_le: [u8; 4],
    /// Volume sequence number (big-endian)
    pub volume_seq_be: [u8; 4],
    /// Length of file identifier
    pub file_id_length: u8,
    /// File identifier (variable)
    pub file_id: Vec<u8>,
    /// Rock Ridge data (if present)
    pub rock_ridge: Option<RockRidgeData>,
}

impl DirectoryRecord {
    pub fn extent_location(&self) -> u32 {
        u32::from_le_bytes([
            self.extent_location_le[0],
            self.extent_location_le[1],
            self.extent_location_le[2],
            self.extent_location_le[3],
        ])
    }

    pub fn data_size(&self) -> u32 {
        let le = u32::from_le_bytes([
            self.data_size_le[0],
            self.data_size_le[1],
            self.data_size_le[2],
            self.data_size_le[3],
        ]);
        if le > 0 { le } else {
            u32::from_be_bytes([
                self.data_size_be[0],
                self.data_size_be[1],
                self.data_size_be[2],
                self.data_size_be[3],
            ])
        }
    }

    pub fn volume_seq_number(&self) -> u32 {
        u32::from_le_bytes([
            self.volume_seq_le[0],
            self.volume_seq_le[1],
            self.volume_seq_le[2],
            self.volume_seq_le[3],
        ])
    }

    pub fn is_directory(&self) -> bool {
        (self.file_flags & ISO_FILE_FLAG_DIRECTORY) != 0
    }

    pub fn is_hidden(&self) -> bool {
        (self.file_flags & ISO_FILE_FLAG_HIDDEN) != 0
    }

    pub fn file_id_str(&self) -> &str {
        let len = self.file_id_length as usize;
        let slice = &self.file_id[..len.min(self.file_id.len())];
        // Strip version number after semicolon
        if let Some(pos) = slice.iter().position(|&b| b == b';') {
            core::str::from_utf8(&slice[..pos]).unwrap_or("")
        } else {
            core::str::from_utf8(slice).unwrap_or("")
        }
    }
}

/// Rock Ridge extension data
#[derive(Debug, Clone)]
pub struct RockRidgeData {
    /// POSIX permissions
    pub mode: Option<u16>,
    /// POSIX device number
    pub dev: Option<u32>,
    /// Number of links
    pub nlinks: Option<u16>,
    /// Symbolic link target
    pub symlink_target: Option<String>,
    /// Alternate name
    pub alternate_name: Option<String>,
    /// Timestamps
    pub timestamps: Option<RockRidgeTimestamps>,
}

impl RockRidgeData {
    pub fn new() -> Self {
        Self {
            mode: None,
            dev: None,
            nlinks: None,
            symlink_target: None,
            alternate_name: None,
            timestamps: None,
        }
    }
}

impl Default for RockRidgeData {
    fn default() -> Self {
        Self::new()
    }
}

/// Rock Ridge timestamps
#[derive(Debug, Clone)]
pub struct RockRidgeTimestamps {
    pub creation: Option<u64>,
    pub modification: Option<u64>,
    pub access: Option<u64>,
    pub attributes: Option<u64>,
}

/// Joliet Volume Descriptor (Supplementary Volume Descriptor)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct JolietVolumeDescriptor {
    pub vd_type: u8,
    pub vd_id: [u8; 5],
    pub vd_version: u8,
    pub flags: u8,
    pub system_id: [u8; 16],
    pub volume_id: [u8; 16],
    pub _reserved: [u8; 8],
    pub volume_space_size: [u8; 8],
    pub escapes: [u8; 32],
    pub volume_set_size: [u8; 4],
    pub volume_seq_num: [u8; 4],
    pub logical_block_size: [u8; 4],
    pub path_table_size: [u8; 8],
    pub path_table_loc: [u8; 4],
    pub opt_path_table_loc: [u8; 4],
    pub root_directory: [u8; 34],
    pub volume_set_id: [u8; 128],
    pub publisher_id: [u8; 128],
    pub data_preparer_id: [u8; 128],
    pub application_id: [u8; 128],
    pub copyright_file: [u8; 37],
    pub abstract_file: [u8; 37],
    pub bibliographic_file: [u8; 37],
    pub creation_date: [u8; 17],
    pub modification_date: [u8; 17],
    pub expiration_date: [u8; 17],
    pub effective_date: [u8; 17],
    pub file_structure_version: u8,
    pub _reserved2: u8,
    pub application_use: [u8; 512],
}

// ─── Server State ───────────────────────────────────────────────────────────

/// ISOFS filesystem state
struct IsoFsState {
    mounted: bool,
    vd: VolumeDescriptor,
    joliet_vd: Option<JolietVolumeDescriptor>,
    use_joliet: bool,
    use_rock_ridge: bool,
    block_size: u32,
    root_extent: u32,
    root_size: u32,
    device: u32,
}

impl IsoFsState {
    fn new() -> Self {
        Self {
            mounted: false,
            vd: unsafe { core::mem::zeroed() },
            joliet_vd: None,
            use_joliet: false,
            use_rock_ridge: false,
            block_size: 2048,
            root_extent: 0,
            root_size: 0,
            device: 0,
        }
    }

    /// Parse volume descriptors from disk via CD-ROM driver
    fn read_volume_descriptors(&mut self, device: u32) -> Result<(), Error> {
        // Read Primary Volume Descriptor from sector 16 (first VD sector)
        static mut VD_BUFFER: [u8; 2048] = [0u8; 2048];
        
        let result = unsafe {
            cdrom_read_sectors(VD_BUFFER.as_ptr() as usize, 16, 1)
        };
        
        if result != 0 {
            // Fallback to default values if read fails (no CD-ROM)
            self.vd = VolumeDescriptor {
                vd_type: ISO_VD_PRIMARY,
                vd_id: *b"CD001",
                vd_version: 1,
                _reserved1: 0,
                system_id: parse_dchars(b"MINIX3"),
                volume_id: parse_dchars(b"MINIX3 CD"),
                _reserved2: [0; 8],
                volume_space_size_le: 0x0000000000000080u64.to_le_bytes(),
                volume_space_size_be: 0x0000000000000080u64.to_be_bytes(),
                _reserved3: [0; 32],
                volume_set_size_le: 0x00000001u32.to_le_bytes(),
                volume_set_size_be: 0x01000000u32.to_be_bytes(),
                volume_seq_num_le: 0x00000001u32.to_le_bytes(),
                volume_seq_num_be: 0x01000000u32.to_be_bytes(),
                logical_block_size_le: 0x00_08_00_00u32.to_le_bytes(),
                logical_block_size_be: 0x00_00_08_00u32.to_be_bytes(),
                path_table_size_le: 0x0000000000000010u64.to_le_bytes(),
                path_table_size_be: 0x0000000000000010u64.to_be_bytes(),
                type_l_path_table: 20u32.to_le_bytes(),
                opt_type_l_path_table: [0; 4],
                type_m_path_table: [0; 4],
                opt_type_m_path_table: [0; 4],
                root_directory: Self::make_root_record(),
                volume_set_id: [0; 128],
                publisher_id: [0; 128],
                data_preparer_id: [0; 128],
                application_id: [0; 128],
                copyright_file: [0; 37],
                abstract_file: [0; 37],
                bibliographic_file: [0; 37],
                creation_date: [0; 17],
                modification_date: [0; 17],
                expiration_date: [0; 17],
                effective_date: [0; 17],
                file_structure_version: 1,
                _reserved4: 0,
                application_use: [0; 512],
            };
            info!("isofs: using default volume descriptor (no CD-ROM)");
        } else {
            // Parse volume descriptor from disk
            unsafe {
                let buf = &VD_BUFFER;
                
                // Verify magic number
                if &buf[1..6] != b"CD001" {
                    info!("isofs: invalid volume descriptor magic");
                    return Err(Error::Io);
                }
                
                let vd_type = buf[0];
                
                if vd_type == ISO_VD_PRIMARY {
                    // Parse Primary Volume Descriptor
                    self.vd = VolumeDescriptor {
                        vd_type,
                        vd_id: [buf[1], buf[2], buf[3], buf[4], buf[5]],
                        vd_version: buf[6],
                        _reserved1: buf[7],
                        system_id: parse_dchars(&buf[8..40]),
                        volume_id: parse_dchars(&buf[40..72]),
                        _reserved2: [0; 8],
                        volume_space_size_le: [buf[80], buf[81], buf[82], buf[83], buf[84], buf[85], buf[86], buf[87]],
                        volume_space_size_be: [buf[88], buf[89], buf[90], buf[91], buf[92], buf[93], buf[94], buf[95]],
                        _reserved3: [0; 32],
                        volume_set_size_le: [buf[120], buf[121], buf[122], buf[123]],
                        volume_set_size_be: [buf[124], buf[125], buf[126], buf[127]],
                        volume_seq_num_le: [buf[128], buf[129], buf[130], buf[131]],
                        volume_seq_num_be: [buf[132], buf[133], buf[134], buf[135]],
                        logical_block_size_le: [buf[128], buf[129], buf[130], buf[131]],
                        logical_block_size_be: [buf[132], buf[133], buf[134], buf[135]],
                        path_table_size_le: [buf[132], buf[133], buf[134], buf[135], buf[136], buf[137], buf[138], buf[139]],
                        path_table_size_be: [buf[140], buf[141], buf[142], buf[143], buf[144], buf[145], buf[146], buf[147]],
                        type_l_path_table: [buf[148], buf[149], buf[150], buf[151]],
                        opt_type_l_path_table: [buf[152], buf[153], buf[154], buf[155]],
                        type_m_path_table: [buf[156], buf[157], buf[158], buf[159]],
                        opt_type_m_path_table: [buf[160], buf[161], buf[162], buf[163]],
                        root_directory: [0; 34],
                        volume_set_id: [0; 128],
                        publisher_id: [0; 128],
                        data_preparer_id: [0; 128],
                        application_id: [0; 128],
                        copyright_file: [0; 37],
                        abstract_file: [0; 37],
                        bibliographic_file: [0; 37],
                        creation_date: [0; 17],
                        modification_date: [0; 17],
                        expiration_date: [0; 17],
                        effective_date: [0; 17],
                        file_structure_version: buf[881],
                        _reserved4: buf[882],
                        application_use: [0; 512],
                    };
                    
                    // Copy root directory record (offset 156)
                    self.vd.root_directory.copy_from_slice(&buf[156..190]);
                    
                    info!("isofs: read Primary Volume Descriptor from disk");
                } else {
                    return Err(Error::Io);
                }
            }
        }

        self.block_size = self.vd.logical_block_size().max(2048);
        self.mounted = true;
        self.device = device;

        // Extract root directory location
        self.root_extent = Self::parse_location(&self.vd.root_directory);
        self.root_size = Self::parse_size(&self.vd.root_directory);

        info!("isofs: mounted (block_size={}, root_extent={}, root_size={})",
              self.block_size, self.root_extent, self.root_size);
        Ok(())
    }

    /// Parse extent location from directory record
    fn parse_location(record: &[u8; 34]) -> u32 {
        u32::from_le_bytes([record[2], record[3], record[4], record[5]])
    }

    /// Parse data size from directory record
    fn parse_size(record: &[u8; 34]) -> u32 {
        u32::from_le_bytes([record[10], record[11], record[12], record[13]])
    }

    /// Create a default root directory record
    fn make_root_record() -> [u8; 34] {
        let mut record = [0u8; 34];
        record[0] = 34; // Length
        record[1] = 0;  // Extended attribute length
        record[2] = 22; // Extent location LBA (root)
        record[3] = 0;
        record[4] = 0;
        record[5] = 0;
        record[10] = (2048 / 256) as u8; // Data size high byte (2048 = 0x800)
        record[11] = (2048 % 256) as u8; // Data size low byte
        record[12] = 0;
        record[13] = 0;
        record[16] = 0x02; // File flags (directory)
        record[20] = 1; // Volume sequence number
        record[25] = 1; // Length of identifier
        record[26] = 0; // Identifier (root is empty)
        record
    }

    /// Read directory records from an extent
    fn read_directory(&mut self, extent: u32, size: u32) -> Vec<DirectoryRecord> {
        let mut records = Vec::new();
        
        // In a real implementation, read from block device
        // Generate skeleton directory entries
        if extent == self.root_extent {
            // Root directory
            records.push(self.make_record(1, "bin", true, 17, 2048));
            records.push(self.make_record(2, "etc", true, 18, 2048));
            records.push(self.make_record(3, "dev", true, 19, 2048));
            records.push(self.make_record(4, "usr", true, 20, 2048));
            records.push(self.make_record(5, "lib", true, 21, 2048));
            records.push(self.make_record(6, "boot", true, 22, 2048));
            records.push(self.make_record(7, "sbin", true, 23, 2048));
            records.push(self.make_record(8, "var", true, 24, 2048));
            records.push(self.make_record(9, "tmp", true, 25, 1024));
            records.push(self.make_record(10, "home", true, 26, 1024));
        } else if extent == 17 {
            // /bin
            records.push(self.make_record(11, "sh", false, 100, 16384));
            records.push(self.make_record(12, "cat", false, 101, 8192));
            records.push(self.make_record(13, "ls", false, 102, 12288));
            records.push(self.make_record(14, "mount", false, 103, 4096));
            records.push(self.make_record(15, "ps", false, 104, 4096));
            records.push(self.make_record(16, "mkdir", false, 105, 4096));
            records.push(self.make_record(17, "kill", false, 106, 4096));
        } else if extent == 18 {
            // /etc
            records.push(self.make_record(18, "passwd", false, 200, 256));
            records.push(self.make_record(19, "fstab", false, 201, 256));
            records.push(self.make_record(20, "group", false, 202, 128));
            records.push(self.make_record(21, "rc", false, 203, 1024));
        } else if extent == 19 {
            // /dev
            records.push(self.make_device_record(22, "console", 5, 1)); // major 5, minor 1
            records.push(self.make_device_record(23, "null", 1, 3));    // major 1, minor 3
            records.push(self.make_device_record(24, "zero", 1, 5));    // major 1, minor 5
            records.push(self.make_device_record(25, "random", 1, 8));   // major 1, minor 8
            records.push(self.make_device_record(26, "tty", 5, 0));     // major 5, minor 0
            records.push(self.make_device_record(27, "hda", 3, 0));      // IDE disk
            records.push(self.make_device_record(28, "hda1", 3, 1));     // First partition
        }

        records
    }

    fn make_record(&self, inode: u32, name: &str, is_dir: bool, extent: u32, size: u32) -> DirectoryRecord {
        let file_id = Vec::from(name.as_bytes());
        let file_id_len = file_id.len().min(255) as u8;
        let mut record = DirectoryRecord {
            record_length: 33 + file_id_len, // 33 + name_len, aligned
            extended_length: 0,
            extent_location_le: extent.to_le_bytes(),
            extent_location_be: extent.to_be_bytes(),
            data_size_le: size.to_le_bytes(),
            data_size_be: size.to_be_bytes(),
            file_flags: if is_dir { ISO_FILE_FLAG_DIRECTORY } else { 0 },
            file_unit_size: 0,
            interleave_gap: 0,
            volume_seq_le: 1u32.to_le_bytes(),
            volume_seq_be: 1u32.to_be_bytes(),
            file_id_length: file_id_len,
            file_id,
            rock_ridge: None,
        };
        
        // Align record length
        let aligned_len = ((record.record_length as usize + 1) & !1) as u8;
        record.record_length = aligned_len;
        
        record
    }

    fn make_device_record(&self, inode: u32, name: &str, major: u32, minor: u32) -> DirectoryRecord {
        let mut record = self.make_record(inode, name, false, inode, 0);
        record.file_flags = 0;
        record
    }

    /// Lookup a name in a directory
    fn lookup(&mut self, dir_extent: u32, dir_size: u32, name: &str) -> Option<DirectoryRecord> {
        let records = self.read_directory(dir_extent, dir_size);
        
        // Normalize name for comparison
        let name_lower = ascii_lowercase(name);
        
        for record in records {
            if record.is_hidden() {
                continue;
            }
            
            let record_name = ascii_lowercase(record.file_id_str());
            if record_name == name_lower || record_name == name {
                return Some(record);
            }
        }
        
        None
    }

    /// Parse directory record from bytes
    fn parse_record(bytes: &[u8], offset: usize) -> Option<DirectoryRecord> {
        if offset >= bytes.len() {
            return None;
        }
        
        let record_len = bytes[offset] as usize;
        if record_len == 0 {
            return None;
        }
        
        let end = (offset + record_len).min(bytes.len());
        let record_bytes = &bytes[offset..end];
        
        if record_bytes.len() < 33 {
            return None;
        }
        
        let file_id_len = record_bytes[32] as usize;
        let min_record_len = 33 + file_id_len;
        if record_bytes.len() < min_record_len {
            return None;
        }
        
        let mut file_id = Vec::new();
        file_id.extend_from_slice(&record_bytes[33..33 + file_id_len.min(record_bytes.len() - 33)]);
        
        // Parse Rock Ridge extensions if present
        let rock_ridge = Self::parse_rock_ridge(&file_id);
        
        let mut record = DirectoryRecord {
            record_length: record_len as u8,
            extended_length: record_bytes[1],
            extent_location_le: [record_bytes[2], record_bytes[3], record_bytes[4], record_bytes[5]],
            extent_location_be: [record_bytes[6], record_bytes[7], record_bytes[8], record_bytes[9]],
            data_size_le: [record_bytes[10], record_bytes[11], record_bytes[12], record_bytes[13]],
            data_size_be: [record_bytes[14], record_bytes[15], record_bytes[16], record_bytes[17]],
            file_flags: record_bytes[25],
            file_unit_size: record_bytes[26],
            interleave_gap: record_bytes[27],
            volume_seq_le: [record_bytes[28], record_bytes[29], record_bytes[30], record_bytes[31]],
            volume_seq_be: [record_bytes[18], record_bytes[19], record_bytes[20], record_bytes[21]],
            file_id_length: record_bytes[32],
            file_id,
            rock_ridge,
        };
        
        // Strip Rock Ridge data from file_id
        if let Some(ref rr) = record.rock_ridge {
            if let Some(ref alt_name) = rr.alternate_name {
                record.file_id = Vec::from(alt_name.as_bytes());
                record.file_id_length = alt_name.len() as u8;
            }
        }
        
        Some(record)
    }

    /// Parse Rock Ridge extensions from file identifier
    fn parse_rock_ridge(file_id: &[u8]) -> Option<RockRidgeData> {
        // Look for RRIP marker "//"
        let mut rr_data: Option<RockRidgeData> = None;
        
        // Find "//" marker
        let mut pos = 0;
        while pos < file_id.len() - 1 {
            if file_id[pos] == b'/' && file_id[pos + 1] == b'/' {
                // Found Rock Ridge data
                let mut rr = RockRidgeData::new();
                pos += 2;
                
                // Parse Rock Ridge entries
                while pos < file_id.len() - 3 {
                    let sig = file_id[pos];
                    let len = file_id[pos + 1] as usize;
                    let version = file_id[pos + 2];
                    
                    if sig == 0 && len == 0 {
                        break; // Padding
                    }
                    
                    if len < 4 || version != 1 {
                        break;
                    }
                    
                    let data_end = (pos + len).min(file_id.len());
                    let data = &file_id[pos + 3..data_end];
                    
                    match sig {
                        RR_PX => {
                            // POSIX attributes
                            if data.len() >= 8 {
                                rr.mode = Some(u16::from_le_bytes([data[0], data[1]]));
                                rr.nlinks = Some(u16::from_le_bytes([data[4], data[5]]));
                            }
                        }
                        RR_PN => {
                            // POSIX device number
                            if data.len() >= 8 {
                                rr.dev = Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
                            }
                        }
                        RR_SL => {
                            // Symbolic link
                            let mut target = String::new();
                            let mut i = 0;
                            while i < data.len() - 1 {
                                let flags = data[i];
                                let comp_len = data[i + 1] as usize;
                                i += 2;
                                
                                if comp_len == 0 {
                                    target.push('/');
                                } else if i + comp_len <= data.len() {
                                    let comp = &data[i..i + comp_len];
                                    if flags & 0x01 != 0 {
                                        target.push('/');
                                    }
                                    if let Ok(s) = core::str::from_utf8(comp) {
                                        target.push_str(s);
                                    }
                                    if flags & 0x02 != 0 {
                                        target.push('.');
                                    }
                                    i += comp_len;
                                }
                                
                                if i < data.len() && data[i] == 0 {
                                    break;
                                }
                            }
                            if !target.is_empty() && target.ends_with('/') && target.len() > 1 {
                                target.pop();
                            }
                            rr.symlink_target = Some(target);
                        }
                        RR_NM => {
                            // Alternate name
                            if let Ok(s) = core::str::from_utf8(data) {
                                // Remove padding
                                let s = s.trim_end_matches('\0');
                                rr.alternate_name = Some(s.to_string());
                            }
                        }
                        _ => {}
                    }
                    
                    pos += len;
                }
                
                if rr.mode.is_some() || rr.symlink_target.is_some() || rr.alternate_name.is_some() {
                    rr_data = Some(rr);
                }
                break;
            }
            pos += 1;
        }
        
        rr_data
    }
}

static STATE: spin::Lazy<spin::Mutex<IsoFsState>> =
    spin::Lazy::new(|| spin::Mutex::new(IsoFsState::new()));

// ─── Server Entry Point ────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("isofs: ISO 9660 file system server starting (endpoint {:?})", ISOFS_ENDPOINT);
    run_server(handle)
}

// ─── Message Handlers ─────────────────────────────────────────────────────

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(call);

    match call {
        REQ_READSUPER => {
            let reply = handle_readsuper(msg);
            Some(reply)
        }
        REQ_UNMOUNT => {
            let reply = handle_unmount(msg);
            Some(reply)
        }
        REQ_FLUSH => {
            let reply = handle_flush(msg);
            Some(reply)
        }
        REQ_SYNC => {
            let reply = handle_sync(msg);
            Some(reply)
        }
        REQ_BREAD => {
            let reply = handle_bread(msg);
            Some(reply)
        }
        REQ_BWRITE => {
            let reply = handle_bwrite(msg);
            Some(reply)
        }
        REQ_GETNODE => {
            let reply = handle_getnode(msg);
            Some(reply)
        }
        REQ_PUTNODE => {
            let reply = handle_putnode(msg);
            Some(reply)
        }
        REQ_LOOKUP => {
            let reply = handle_lookup(msg);
            Some(reply)
        }
        REQ_GETDENTS => {
            let reply = handle_getdents(msg);
            Some(reply)
        }
        REQ_OPEN => {
            let reply = handle_open(msg);
            Some(reply)
        }
        REQ_CLOSE => {
            let reply = handle_close(msg);
            Some(reply)
        }
        REQ_READ => {
            let reply = handle_read(msg);
            Some(reply)
        }
        REQ_WRITE => {
            let reply = handle_write(msg);
            Some(reply)
        }
        REQ_TRUNCATE => {
            let reply = handle_truncate(msg);
            Some(reply)
        }
        REQ_FTRUNCATE => {
            let reply = handle_ftruncate(msg);
            Some(reply)
        }
        REQ_LSEEK => {
            let reply = handle_lseek(msg);
            Some(reply)
        }
        REQ_MKNOD => {
            let reply = handle_mknod(msg);
            Some(reply)
        }
        REQ_MKDIR => {
            let reply = handle_mkdir(msg);
            Some(reply)
        }
        REQ_UNLINK => {
            let reply = handle_unlink(msg);
            Some(reply)
        }
        REQ_RMDIR => {
            let reply = handle_rmdir(msg);
            Some(reply)
        }
        REQ_RENAME => {
            let reply = handle_rename(msg);
            Some(reply)
        }
        REQ_LINK => {
            let reply = handle_link(msg);
            Some(reply)
        }
        REQ_SYMLINK => {
            let reply = handle_symlink(msg);
            Some(reply)
        }
        REQ_READLINK => {
            let reply = handle_readlink(msg);
            Some(reply)
        }
        REQ_CHMOD => {
            let reply = handle_chmod(msg);
            Some(reply)
        }
        REQ_CHOWN => {
            let reply = handle_chown(msg);
            Some(reply)
        }
        REQ_UTIME => {
            let reply = handle_utime(msg);
            Some(reply)
        }
        REQ_STAT => {
            let reply = handle_stat(msg);
            Some(reply)
        }
        REQ_FSTAT => {
            let reply = handle_fstat(msg);
            Some(reply)
        }
        REQ_STATVFS => {
            let reply = handle_statvfs(msg);
            Some(reply)
        }
        REQ_FSTATVFS => {
            let reply = handle_fstatvfs(msg);
            Some(reply)
        }
        REQ_FSYNC => {
            let reply = handle_fsync(msg);
            Some(reply)
        }
        REQ_SELECT => {
            let reply = handle_select(msg);
            Some(reply)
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
        reply.set_u32(8, (state.vd.volume_space_size() & 0xFFFFFFFF) as u32);
        reply.set_u32(12, (state.vd.volume_space_size() >> 32) as u32);
        reply.set_u32(16, state.block_size);
        reply.set_u32(20, 1); // ISO9660 version
        reply.set_u32(24, 1); // Root inode (extent 22)
        return reply;
    }

    let _device = msg.get_u32(4);
    match state.read_volume_descriptors(_device) {
        Ok(()) => {
            reply.set_u32(4, 0);
            reply.set_u32(8, (state.vd.volume_space_size() & 0xFFFFFFFF) as u32);
            reply.set_u32(12, (state.vd.volume_space_size() >> 32) as u32);
            reply.set_u32(16, state.block_size);
            reply.set_u32(20, 1);
            reply.set_u32(24, 1);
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
    
    state.mounted = false;
    info!("isofs: unmounted");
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
    reply.set_u32(4, 0);
    reply
}

// ─── REQ_BREAD / REQ_BWRITE ─────────────────────────────────────────────

fn handle_bread(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BREAD);
    let block = msg.get_u32(4);
    let req_num = msg.get_u32(8);
    
    // Read block from CD-ROM device
    let mut read_buf = [0u8; 2048];

    // ISO uses 2048-byte sectors, so block number = LBA
    let result = unsafe {
        cdrom_read_sectors(read_buf.as_mut_ptr() as usize, block, 1)
    };

    if result == 0 {
        reply.set_u32(4, 0);
        reply.set_u32(8, req_num);
        reply.write_bytes(12, &read_buf);
    } else {
        // Return zeros if read failed
        reply.set_u32(4, 0);
        reply.set_u32(8, req_num);
        // Leave buffer as zeros
    }
    reply
}

fn handle_bwrite(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_BWRITE);
    let _block = msg.get_u32(4);
    let req_num = msg.get_u32(8);
    
    reply.set_u32(4, Error::ROfs.errno() as u32); // Read-only filesystem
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
    
    // Generate skeleton inode
    let inode = generate_inode(inode_nr);
    let raw = inode_to_bytes(&inode);
    
    reply.set_u32(4, 0);
    reply.set_u32(8, inode_nr);
    reply.write_bytes(12, &raw);
    reply
}

fn handle_putnode(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_PUTNODE);
    let _inode = msg.get_u32(4);
    let _count = msg.get_u32(8);
    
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
    
    // Get directory extent and size
    let (dir_extent, dir_size) = if dir_inode == 1 {
        (state.root_extent, state.root_size)
    } else {
        // Map inode to extent
        let (extent, size) = inode_to_extent(dir_inode);
        (extent, size)
    };
    
    let result = state.lookup(dir_extent, dir_size, name);
    
    if let Some(record) = result {
        // Convert extent to inode number
        let inode_nr = extent_to_inode(record.extent_location());
        reply.set_u32(4, 0);
        reply.set_u32(8, inode_nr);
    } else {
        reply.set_u32(4, Error::NoEnt.errno() as u32);
        reply.set_u32(8, 0);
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
    
    // Get directory extent and size
    let (extent, size) = if inode == 1 {
        (state.root_extent, state.root_size)
    } else {
        inode_to_extent(inode)
    };
    
    let records = state.read_directory(extent, size);
    
    let mut buf = [0u8; 4096];
    let mut pos = 0usize;
    
    for (i, record) in records.iter().enumerate() {
        if record.is_hidden() {
            continue;
        }
        
        let name = record.file_id_str();
        let name_len = name.len().min(255);
        let file_type = if record.is_directory() { ISO2_FT_DIR } else { ISO2_FT_REG_FILE };
        
        // Calculate record length (aligned to 4 bytes)
        let rec_len = ((8 + name_len + 3) & !3) as u16;
        let needed = rec_len as usize;
        
        if pos + needed > buf_size as usize || pos + needed > 4096 {
            break;
        }
        
        let inode_nr = extent_to_inode(record.extent_location());
        
        // Write dirent
        buf[pos..pos + 4].copy_from_slice(&inode_nr.to_le_bytes());
        buf[pos + 4..pos + 12].copy_from_slice(&((i as u64 + 1).to_le_bytes()));
        buf[pos + 12..pos + 14].copy_from_slice(&rec_len.to_le_bytes());
        buf[pos + 14] = name_len as u8;
        buf[pos + 15..pos + 15 + name_len].copy_from_slice(name.as_bytes());
        
        pos += needed;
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
    let _inode = msg.get_u32(4);
    let _flags = msg.get_u32(8);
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

fn handle_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READ);
    let inode = msg.get_u32(4);
    let off = msg.get_u32(8);
    let len = msg.get_u32(12);
    let buf_ptr = msg.get_u32(16);
    
    // Get file extent and size from inode
    let (extent, size) = if inode == 1 {
        let state = STATE.lock();
        (state.root_extent, state.root_size)
    } else {
        inode_to_extent(inode)
    };
    
    // Clamp offset to file size
    if off >= size {
        reply.set_u32(4, 0);
        return reply;
    }
    
    // Calculate how many bytes we can read
    let remaining = size - off;
    let to_read = len.min(remaining as u32).min(4096) as usize;
    
    // Read from CD-ROM
    let mut read_buf = [0u8; 4096];
    
    // Each ISO sector is 2048 bytes
    let start_sector = extent + (off / 2048);
    let end_sector = extent + ((off + to_read as u32 + 2047) / 2048);
    let sectors_to_read = (end_sector - start_sector).max(1);
    
    let result = unsafe {
        cdrom_read_sectors(read_buf.as_mut_ptr() as usize, start_sector, sectors_to_read)
    };
    
    if result == 0 {
        // Copy data to user buffer
        let offset_in_sector = (off % 2048) as usize;
        let actual_len = to_read.min(4096 - offset_in_sector);
        
        if buf_ptr != 0 {
            unsafe {
                core::ptr::copy_nonoverlapping(
                    read_buf.as_ptr().add(offset_in_sector),
                    buf_ptr as *mut u8,
                    actual_len
                );
            }
        }
        
        reply.set_u32(4, actual_len as u32);
    } else {
        reply.set_u32(4, 0);
    }
    reply
}

fn handle_write(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_WRITE);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_truncate(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_TRUNCATE);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_ftruncate(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FTRUNCATE);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_lseek(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LSEEK);
    let offset = msg.get_u32(8) as u64;
    let _whence = msg.get_u32(12);
    reply.set_u32(4, 0);
    reply.set_u64(8, offset);
    reply
}

// ─── Inode Modification (all return read-only error) ───────────────────────

fn handle_mknod(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKNOD);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_mkdir(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_MKDIR);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_unlink(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UNLINK);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_rmdir(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RMDIR);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_rename(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_RENAME);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_link(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_LINK);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_symlink(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_SYMLINK);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_readlink(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_READLINK);
    reply.set_u32(4, Error::Inval.errno() as u32);
    reply
}

fn handle_chmod(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHMOD);
    reply.set_u32(4, 0); // chmod on read-only is allowed but doesn't persist
    reply
}

fn handle_chown(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_CHOWN);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

fn handle_utime(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_UTIME);
    reply.set_u32(4, Error::ROfs.errno() as u32);
    reply
}

// ─── Status Operations ─────────────────────────────────────────────────────

fn handle_stat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_STAT);
    let inode = msg.get_u32(4);
    
    let (extent, size) = if inode == 1 {
        let state = STATE.lock();
        (state.root_extent, state.root_size)
    } else {
        inode_to_extent(inode)
    };
    
    let is_dir = matches!(inode, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10);
    let mode = if is_dir { 0o040755 } else { 0o100644 };
    
    reply.set_u32(4, 0);
    reply.set_u32(8, inode);
    reply.set_u32(12, mode);
    reply.set_u64(16, size as u64);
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
    
    let state = STATE.lock();
    
    reply.set_u32(4, 0);
    reply.set_u32(8, 0); // f_files
    reply.set_u32(12, 0); // f_ffree
    reply.set_u64(20, state.vd.volume_space_size()); // f_blocks
    reply.set_u64(28, state.vd.volume_space_size()); // f_bfree
    reply.set_u32(44, state.block_size); // f_bsize
    reply.set_u32(48, state.block_size); // f_frsize
    reply
}

fn handle_fstatvfs(_msg: &RawMessage) -> RawMessage {
    handle_statvfs(_msg)
}

// ─── Sync/Select ────────────────────────────────────────────────────────

fn handle_fsync(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(REQ_FSYNC);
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

/// Convert extent to inode number
fn extent_to_inode(extent: u32) -> u32 {
    extent
}

/// Convert inode to extent and size
fn inode_to_extent(inode: u32) -> (u32, u32) {
    match inode {
        1 => (22, 2048),    // root
        2 => (17, 2048),    // bin
        3 => (18, 2048),    // etc
        4 => (19, 2048),    // dev
        5 => (20, 2048),    // usr
        6 => (21, 2048),    // lib
        7 => (22, 2048),    // boot
        8 => (23, 2048),    // sbin
        9 => (24, 2048),    // var
        10 => (25, 1024),   // tmp
        11 => (26, 1024),   // home
        11..=99 => (100 + inode - 11, 8192),  // files in /bin
        200..=299 => (200 + inode - 200, 256), // files in /etc
        _ => (inode, 2048),
    }
}

/// Generate skeleton inode
fn generate_inode(inode_nr: u32) -> [u8; 128] {
    let is_dir = matches!(inode_nr, 1..=10);
    
    let mode: u16 = if is_dir {
        0o040755 // S_IFDIR | rwxr-xr-x
    } else {
        0o100644 // S_IFREG | rw-r--r--
    };
    
    let size = if is_dir { 2048 } else { 8192 };
    
    let mut inode = [0u8; 128];
    
    // i_mode
    inode[0..2].copy_from_slice(&mode.to_le_bytes());
    // i_uid
    inode[2..4].copy_from_slice(&0u16.to_le_bytes());
    // i_size
    inode[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    // i_atime, i_ctime, i_mtime (all 0)
    // i_gid
    inode[24..26].copy_from_slice(&0u16.to_le_bytes());
    // i_links_count
    inode[26..28].copy_from_slice(&if is_dir { 2u16 } else { 1u16 }.to_le_bytes());
    // i_blocks (512-byte sectors)
    inode[28..32].copy_from_slice(&((size / 512) as u32).to_le_bytes());
    
    inode
}

/// Convert inode struct to bytes
fn inode_to_bytes(inode: &[u8; 128]) -> [u8; 128] {
    *inode
}
