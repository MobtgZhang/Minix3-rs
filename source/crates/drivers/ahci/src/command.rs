//! AHCI Command Structures
//!
//! This module implements the command structures needed for AHCI,
//! including the Command List and Command Tables.

use crate::fis::FisRegH2D;
use crate::hba::HbaPrd;

/// Maximum number of command slots (from AHCI spec)
pub const MAX_CMD_SLOTS: usize = 32;

/// Maximum PRD entries per command
pub const MAX_PRDS: usize = 65535;

/// Command Header flags
const CMD_HEADER_CFL_MASK: u16 = 0x1F; // Command FIS length (in DWORDS, max 16)
const CMD_HEADER_A: u16 = 1 << 5;      // ATAPI
const CMD_HEADER_W: u16 = 1 << 6;      // Write
const CMD_HEADER_P: u16 = 1 << 7;      // Prefetchable
const CMD_HEADER_R: u16 = 1 << 8;       // Reset
const CMD_HEADER_PM: u16 = 1 << 13;    // Port Multiplier
const CMD_HEADER_BIST: u16 = 1 << 9;   // BIST
const CMD_HEADER_CLR: u16 = 1 << 10;   // Clear busy upon R_OK

/// PRD Entry flags
const PRD_DBAC_IOC: u32 = 1 << 31;     // Interrupt on Completion
const PRD_I: u32 = 1 << 30;            // Ignored
const PRD_DRT: u32 = 1 << 21;          // Device Reset
const PRD_DI: u32 = 1 << 22;           // Double ITC
const PRD_ONO: u32 = 1 << 23;          // Odd Number of Bytes

/// Command Header
/// Size: 32 bytes (8 DWORDS)
#[repr(C)]
#[derive(Debug)]
pub struct CmdHeader {
    /// DW0: Description Information
    pub flags: u16,       // CFL (5 bits), A, W, P, R, PM, BIST, CLR, PMP (4 bits)
    /// PRDTL: Physical Region Descriptor Table Length
    pub prdtl: u16,
    /// DW1: PRD Byte Count
    pub prdbc: u32,
    /// DW2-3: Command Table Base Address
    pub ctba: u64,
    /// DW4-7: Reserved
    pub reserved: [u32; 4],
}

impl CmdHeader {
    /// Create a new command header
    pub const fn new() -> Self {
        Self {
            flags: 0,
            prdtl: 0,
            prdbc: 0,
            ctba: 0,
            reserved: [0; 4],
        }
    }
    
    /// Set command FIS length (in DWORDS)
    pub fn set_cfl(&mut self, len: u8) {
        self.flags = (self.flags & !CMD_HEADER_CFL_MASK) | ((len as u16) & CMD_HEADER_CFL_MASK);
    }
    
    /// Set ATAPI flag
    pub fn set_atapi(&mut self, value: bool) {
        if value {
            self.flags |= CMD_HEADER_A;
        } else {
            self.flags &= !CMD_HEADER_A;
        }
    }
    
    /// Set write flag
    pub fn set_write(&mut self, value: bool) {
        if value {
            self.flags |= CMD_HEADER_W;
        } else {
            self.flags &= !CMD_HEADER_W;
        }
    }
    
    /// Set prefetchable flag
    pub fn set_prefetch(&mut self, value: bool) {
        if value {
            self.flags |= CMD_HEADER_P;
        } else {
            self.flags &= !CMD_HEADER_P;
        }
    }
    
    /// Set port multiplier port
    pub fn set_pm_port(&mut self, port: u8) {
        self.flags = (self.flags & !(0xF << 12)) | (((port as u16) & 0xF) << 12);
    }
    
    /// Set PRD table length
    pub fn set_prdtl(&mut self, len: u16) {
        self.prdtl = len;
    }
    
    /// Get PRD table length
    pub fn get_prdtl(&self) -> u16 {
        self.prdtl
    }
    
    /// Set command table base address
    pub fn set_ctba(&mut self, addr: u64) {
        self.ctba = addr;
    }
    
    /// Get PRD byte count
    pub fn get_prdbc(&self) -> u32 {
        self.prdbc
    }
    
    /// Set PRD byte count
    pub fn set_prdbc(&mut self, count: u32) {
        self.prdbc = count;
    }
    
    /// Mark as complete
    pub fn is_complete(&self) -> bool {
        self.prdbc != 0xFFFFFFFF
    }
}

/// Physical Region Descriptor Entry
/// Size: 16 bytes
#[repr(C)]
#[derive(Debug)]
pub struct PrdEntry {
    /// DBA: Data Base Address
    pub dba: u64,
    /// Reserved
    reserved: u32,
    /// DBC & IOC: Byte Count & Interrupt on Completion
    /// Bits 0-21: Byte count (0 = 2MB)
    /// Bit 31: Interrupt on Completion
    pub dbc_ioc: u32,
}

impl PrdEntry {
    /// Create a new PRD entry
    pub fn new() -> Self {
        Self {
            dba: 0,
            reserved: 0,
            dbc_ioc: 0,
        }
    }
    
    /// Set data base address
    pub fn set_dba(&mut self, addr: u64) {
        self.dba = addr;
    }
    
    /// Set byte count (0 means 2^22 = 4MB)
    pub fn set_byte_count(&mut self, count: u32) {
        // 0 in byte count field means 2^22 bytes (4MB)
        // But we use the actual count, so 0 would be invalid
        // Maximum is 4MB - 1 = 0x3FFFFF
        self.dbc_ioc = (count - 1) & 0x3FFFFF;
    }
    
    /// Enable interrupt on completion
    pub fn enable_ioc(&mut self) {
        self.dbc_ioc |= PRD_DBAC_IOC;
    }
    
    /// Disable interrupt on completion
    pub fn disable_ioc(&mut self) {
        self.dbc_ioc &= !PRD_DBAC_IOC;
    }
}

/// Command Table
/// Contains the FIS and PRD table for a command
/// Size: 128 bytes + (16 * prdtl)
#[repr(C)]
#[derive(Debug)]
pub struct CommandTable {
    /// Command FIS (up to 64 bytes = 16 DWORDS)
    pub cfis: [u8; 64],
    /// ATAPI command (up to 32 bytes)
    pub acmd: [u8; 32],
    /// Physical Region Descriptor Table (16 bytes per entry)
    pub prdt: [PrdEntry; 1], // Variable size
}

impl CommandTable {
    /// Create a new command table
    pub fn new() -> Self {
        Self {
            cfis: [0; 64],
            acmd: [0; 32],
            prdt: [PrdEntry::new(); 1],
        }
    }
    
    /// Get the command FIS
    pub fn cfis_data(&mut self) -> &mut [u8; 64] {
        &mut self.cfis
    }
    
    /// Get the ATAPI command
    pub fn acmd_data(&mut self) -> &mut [u8; 32] {
        &mut self.acmd
    }
    
    /// Set a PRD entry
    pub fn set_prdt_entry(&mut self, index: usize, addr: u64, byte_count: u32, ioc: bool) {
        if index < MAX_PRDS {
            self.prdt[0].dba = addr;
            self.prdt[0].dbc_ioc = (byte_count - 1) & 0x3FFFFF;
            if ioc {
                self.prdt[0].dbc_ioc |= PRD_DBAC_IOC;
            }
        }
    }
}

/// Command List
/// Array of command headers
/// Must be 1KB aligned
#[repr(C)]
#[derive(Debug)]
pub struct CommandList {
    /// Command headers
    pub headers: [CmdHeader; MAX_CMD_SLOTS],
}

impl CommandList {
    /// Create a new command list
    pub fn new() -> Self {
        Self {
            headers: [const { CmdHeader::new() }; MAX_CMD_SLOTS],
        }
    }
    
    /// Get a header by slot
    pub fn header(&mut self, slot: usize) -> Option<&mut CmdHeader> {
        if slot < MAX_CMD_SLOTS {
            Some(&mut self.headers[slot])
        } else {
            None
        }
    }
    
    /// Find the first available command slot
    pub fn find_free_slot(&self) -> Option<usize> {
        for i in 0..MAX_CMD_SLOTS {
            if self.headers[i].prdbc == 0 {
                return Some(i);
            }
        }
        None
    }
    
    /// Clear all slots
    pub fn clear(&mut self) {
        for header in self.headers.iter_mut() {
            *header = CmdHeader::new();
        }
    }
}

/// ATA Commands
pub const ATA_CMD_READ_DMA: u8 = 0xC8;
pub const ATA_CMD_READ_DMA_EXT: u8 = 0x25;
pub const ATA_CMD_WRITE_DMA: u8 = 0xCA;
pub const ATA_CMD_WRITE_DMA_EXT: u8 = 0x35;
pub const ATA_CMD_READ_FPDMA_QUEUED: u8 = 0x60;  // NCQ Read
pub const ATA_CMD_WRITE_FPDMA_QUEUED: u8 = 0x61; // NCQ Write
pub const ATA_CMD_IDENTIFY: u8 = 0xEC;
pub const ATA_CMD_IDENTIFY_PACKET: u8 = 0xA1;
pub const ATA_CMD_SET_FEATURES: u8 = 0xEF;
pub const ATA_CMD_FLUSH_CACHE: u8 = 0xE7;
pub const ATA_CMD_FLUSH_CACHE_EXT: u8 = 0xEA;
pub const ATA_CMD_PACKET: u8 = 0xA0;
pub const ATA_CMD_STANDBY_IMMEDIATE: u8 = 0xE0;
pub const ATA_CMD_IDLE_IMMEDIATE: u8 = 0xE1;
pub const ATA_CMD_SLEEP: u8 = 0xE6;
pub const ATA_CMD_SECURITY_SET_PASSWORD: u8 = 0xF1;
pub const ATA_CMD_SECURITY_UNLOCK: u8 = 0xF2;
pub const ATA_CMD_SECURITY_FREEZE_LOCK: u8 = 0xF5;
pub const ATA_CMD_SMART: u8 = 0xB0;
pub const ATA_CMD_READ_NATIVE_MAX_EXT: u8 = 0x27;
pub const ATA_CMD_TRIM: u8 = 0x06; // Data Set Management

/// ATA Identify data structure (partial)
/// This is a subset of the 512-byte IDENTIFY data
#[repr(C)]
#[derive(Debug)]
pub struct AtaIdentify {
    pub words: [u16; 256],
}

impl AtaIdentify {
    /// Create a new identify buffer
    pub fn new() -> Self {
        Self {
            words: [0; 256],
        }
    }
    
    /// Get device type (word 0)
    pub fn device_type(&self) -> u16 {
        self.words[0]
    }
    
    /// Check if LBA supported
    pub fn supports_lba(&self) -> bool {
        (self.words[49] & (1 << 9)) != 0
    }
    
    /// Check if 48-bit LBA supported
    pub fn supports_lba48(&self) -> bool {
        (self.words[83] & (1 << 10)) != 0
    }
    
    /// Get total sectors (28-bit)
    pub fn total_sectors_28(&self) -> u32 {
        ((self.words[60] as u32) | ((self.words[61] as u32) << 16)) & 0x0FFFFFFF
    }
    
    /// Get total sectors (48-bit)
    pub fn total_sectors_48(&self) -> u64 {
        ((self.words[100] as u64) |
         ((self.words[101] as u64) << 16) |
         ((self.words[102] as u64) << 32) |
         ((self.words[103] as u64) << 48)) & 0x00FFFF_FFFFFFFFFFFF
    }
    
    /// Get model string (words 27-46)
    pub fn model(&self) -> [u8; 40] {
        let mut model = [0u8; 40];
        for i in 0..20 {
            let w = self.words[27 + i];
            model[i * 2] = (w >> 8) as u8;
            model[i * 2 + 1] = w as u8;
        }
        model
    }
    
    /// Get serial number (words 10-19)
    pub fn serial(&self) -> [u8; 20] {
        let mut serial = [0u8; 20];
        for i in 0..10 {
            let w = self.words[10 + i];
            serial[i * 2] = (w >> 8) as u8;
            serial[i * 2 + 1] = w as u8;
        }
        serial
    }
    
    /// Get firmware revision (words 23-26)
    pub fn firmware_rev(&self) -> [u8; 8] {
        let mut rev = [0u8; 8];
        for i in 0..4 {
            let w = self.words[23 + i];
            rev[i * 2] = (w >> 8) as u8;
            rev[i * 2 + 1] = w as u8;
        }
        rev
    }
}
