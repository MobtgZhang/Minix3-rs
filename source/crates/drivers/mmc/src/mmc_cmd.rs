//! MMC/SD Command Definitions
//!
//! This module defines MMC and SD card commands.

/// MMC/SD command response types
#[derive(Debug, Clone, Copy)]
pub enum ResponseType {
    /// No response
    None,
    /// R1 response (48-bit)
    R1,
    /// R2 response (136-bit, CID/CSD)
    R2,
    /// R3 response (48-bit, OCR)
    R3,
    /// R6 response (RCA response)
    R6,
    /// R7 response (card interface condition)
    R7,
}

/// MMC command codes
#[derive(Debug, Clone, Copy)]
pub enum MmcCmd {
    /// Go idle state
    GoIdle = 0,
    /// Send operation condition
    SendOpCond = 1,
    /// All send CID
    AllSendCid = 2,
    /// Set relative address
    SetRelAddr = 3,
    /// Send relative address
    SendRelAddr = 3,
    /// Select card
    SelectCard = 7,
    /// Send CSD
    SendCsd = 9,
    /// Send CID
    SendCid = 10,
    /// Stop transmission
    StopTransmission = 12,
    /// Send status
    SendStatus = 13,
    /// Go inactive state
    GoInactive = 15,
    /// Set block length
    SetBlockLen = 16,
    /// Read single block
    ReadSingle = 17,
    /// Read multiple blocks
    ReadMultiple = 18,
    /// Write single block
    WriteSingle = 24,
    /// Write multiple blocks
    WriteMultiple = 25,
    /// Program CSD
    ProgramCsd = 27,
    /// Set write protect
    SetWriteProtect = 28,
    /// Clear write protect
    ClrWriteProtect = 29,
    /// Send write protect status
    SendWriteProtect = 30,
    /// Erase block start
    EraseBlockStart = 32,
    /// Erase block end
    EraseBlockEnd = 33,
    /// Erase
    Erase = 38,
    /// Lock unlock
    LockUnlock = 42,
    /// App command
    AppCmd = 55,
    /// Gen command
    GenCmd = 56,
    /// Read OCR
    ReadOcr = 58,
    /// CRC on/off
    CrcOnOff = 59,
}

/// SD command codes
#[derive(Debug, Clone, Copy)]
pub enum SdCmd {
    /// Go idle state
    GoIdle = 0,
    /// Send interface condition
    SendIfCond = 8,
    /// Send CSD
    SendCSD = 9,
    /// Send CID
    SendCID = 10,
    /// Stop transmission
    StopTransmission = 12,
    /// Send status
    SendStatus = 13,
    /// Set block length
    SetBlockLen = 16,
    /// Read single block
    ReadSingle = 17,
    /// Read multiple blocks
    ReadMultiple = 18,
    /// Send NUM blocks
    SendNumBlocks = 23,
    /// Write single block
    WriteSingle = 24,
    /// Write multiple blocks
    WriteMultiple = 25,
    /// Program CSD
    ProgramCSD = 27,
    /// Set write protect
    SetWriteProtect = 28,
    /// Clear write protect
    ClrWriteProtect = 29,
    /// Send write protect status
    SendWriteProtect = 30,
    /// App command
    AppCmd = 55,
    /// Gen command
    GenCmd = 56,
    /// Read OCR
    ReadOcr = 58,
    /// CRC on/off
    CrcOnOff = 59,
}

/// SD Application commands
#[derive(Debug, Clone, Copy)]
pub enum SdAppCmd {
    /// Send operation condition
    SendOpCond = 41,
    /// Set bus width
    SetBusWidth = 6,
    /// Send SD status
    SendSDStatus = 13,
    /// Set number of blocks
    SetNumBlocks = 22,
    /// Get PSD status
    GetPsdStatus = 13,
    /// Send wrapper command
    Cmd6 = 6,
}

/// R1 response status bits
#[derive(Debug, Clone, Copy)]
pub struct R1Status {
    /// Raw status value
    pub value: u32,
}

impl R1Status {
    pub fn new(value: u32) -> Self {
        Self { value }
    }
    
    /// Card is in idle state
    pub fn idle(&self) -> bool {
        (self.value & 0x01) != 0
    }
    
    /// Erase reset
    pub fn erase_reset(&self) -> bool {
        (self.value & 0x02) != 0
    }
    
    /// Illegal command
    pub fn illegal_cmd(&self) -> bool {
        (self.value & 0x04) != 0
    }
    
    /// Communication error
    pub fn comm_err(&self) -> bool {
        (self.value & 0x08) != 0
    }
    
    /// Erase sequence error
    pub fn erase_seq_err(&self) -> bool {
        (self.value & 0x10) != 0
    }
    
    /// Erase parameter error
    pub fn erase_param_err(&self) -> bool {
        (self.value & 0x20) != 0
    }
    
    /// Address error
    pub fn addr_err(&self) -> bool {
        (self.value & 0x40) != 0
    }
    
    /// Parameter range error
    pub fn range_err(&self) -> bool {
        (self.value & 0x80) != 0
    }
    
    /// Command CRC error
    pub fn cmd_crc_err(&self) -> bool {
        (self.value & 0x200) != 0
    }
    
    /// Lock/unlock command failed
    pub fn lock_failed(&self) -> bool {
        (self.value & 0x400) != 0
    }
    
    /// Card is locked
    pub fn card_locked(&self) -> bool {
        (self.value & 0x800) != 0
    }
    
    /// WP erase skip
    pub fn wp_erase_skip(&self) -> bool {
        (self.value & 0x10000) != 0
    }
    
    /// Device error
    pub fn device_err(&self) -> bool {
        (self.value & 0x20000) != 0
    }
    
    /// CSD overwrite error
    pub fn csd_overwrite_err(&self) -> bool {
        (self.value & 0x40000) != 0
    }
    
    /// Card is ready
    pub fn ready(&self) -> bool {
        (self.value & 0x80000000) != 0
    }
    
    /// Any error occurred
    pub fn error(&self) -> bool {
        self.value & 0xFDFFE870 != 0
    }
}

/// Card status for response R2
#[derive(Debug, Clone, Copy)]
pub struct CardStatus {
    /// Raw status value
    pub value: u32,
}

impl CardStatus {
    pub fn new(value: u32) -> Self {
        Self { value }
    }
    
    /// Card is ready for data
    pub fn ready(&self) -> bool {
        (self.value & 0x01) != 0
    }
    
    /// Card is idle
    pub fn idle(&self) -> bool {
        (self.value & 0x02) != 0
    }
    
    /// HCS (Host Capacity Support) for SD
    pub fn hcs(&self) -> bool {
        (self.value & 0x40) != 0
    }
}

/// OCR register (Operation Conditions Register)
#[derive(Debug, Clone, Copy)]
pub struct Ocr {
    /// Raw OCR value
    pub value: u32,
}

impl Ocr {
    pub fn new(value: u32) -> Self {
        Self { value }
    }
    
    /// Low voltage range
    pub fn low_voltage(&self) -> bool {
        (self.value & 0x00800000) != 0
    }
    
    /// 2.7-2.8 V
    pub fn voltage_2_8(&self) -> bool {
        (self.value & 0x00400000) != 0
    }
    
    /// 2.8-2.9 V
    pub fn voltage_2_9(&self) -> bool {
        (self.value & 0x00200000) != 0
    }
    
    /// 2.9-3.0 V
    pub fn voltage_3_0(&self) -> bool {
        (self.value & 0x00100000) != 0
    }
    
    /// 3.0-3.1 V
    pub fn voltage_3_1(&self) -> bool {
        (self.value & 0x00080000) != 0
    }
    
    /// 3.1-3.2 V
    pub fn voltage_3_2(&self) -> bool {
        (self.value & 0x00040000) != 0
    }
    
    /// 3.2-3.3 V
    pub fn voltage_3_3(&self) -> bool {
        (self.value & 0x00020000) != 0
    }
    
    /// 3.3-3.4 V
    pub fn voltage_3_4(&self) -> bool {
        (self.value & 0x00010000) != 0
    }
    
    /// 3.4-3.5 V
    pub fn voltage_3_5(&self) -> bool {
        (self.value & 0x00008000) != 0
    }
    
    /// 3.5-3.6 V
    pub fn voltage_3_6(&self) -> bool {
        (self.value & 0x00004000) != 0
    }
    
    /// Card power up status (busy)
    pub fn busy(&self) -> bool {
        (self.value & 0x80000000) == 0
    }
    
    /// CCS (Card Capacity Status) for SDHC/SDXC
    pub fn ccs(&self) -> bool {
        (self.value & 0x40000000) != 0
    }
}

/// CID (Card Identification) register
#[repr(C)]
#[derive(Debug, Clone)]
pub struct Cid {
    /// Manufacturer ID
    pub mid: u8,
    /// OEM/Application ID
    pub oid: [u8; 2],
    /// Product name
    pub pnm: [u8; 5],
    /// Product revision
    pub prv: u8,
    /// Product serial number
    pub psn: u32,
    /// Reserved
    pub reserved: u16,
    /// Manufacturing date
    pub mdt: u16,
    /// CRC7 checksum
    pub crc: u8,
}

impl Cid {
    pub fn new() -> Self {
        Self {
            mid: 0,
            oid: [0; 2],
            pnm: [0; 5],
            prv: 0,
            psn: 0,
            reserved: 0,
            mdт: 0,
            crc: 0,
        }
    }
    
    /// Get manufacturer name (placeholder)
    pub fn manufacturer(&self) -> &'static str {
        match self.mid {
            0x01 => "SanDisk",
            0x02 => "Kingston",
            0x03 => "Samsung",
            0x06 => "Ritek",
            0x13 => "Kingmax",
            0x19 => "Dynacard",
            0x1A => "Proscan",
            0x1B => "Samsung",
            0x1D => "ATP",
            0x24 => "STMicroelectronics",
            0x28 => "Lexar",
            0x2C => "Micron",
            0x31 => "Sony",
            0x33 => "SKHynix",
            0x41 => "Kingston",
            0x45 => "Team",
            0x5D => "SwissBit",
            0x61 => "Netlist",
            0x63 => "Cactus",
            0x73 => "Fujifilm",
            0x76 => "Patriot",
            0x86 => "Cactus",
            0x89 => "Intel",
            0x9C => "Sandisk",
            _ => "Unknown",
        }
    }
}

/// CSD (Card Specific Data) register structure
#[repr(C)]
#[derive(Debug, Clone)]
pub struct Csd {
    /// CSD structure version
    pub csd_struct: u8,
    /// System specification version
    pub spec_vers: u8,
    /// Data read access time 1
    pub taac: u8,
    /// Data read access time 2 (in CLK cycles)
    pub nsac: u8,
    /// Max bus clock frequency
    pub tran_speed: u8,
    /// Card command classes
    pub ccc: u16,
    /// Max read block length
    pub read_bl_len: u16,
    /// Partial blocks for read
    pub read_bl_partial: u16,
    /// Write block misalignment
    pub write_blk_misalign: u16,
    /// Read block misalignment
    pub read_blk_misalign: u16,
    /// DSR implemented
    pub dsr_imp: u16,
    /// Reserved
    pub reserved: u16,
    /// Device size high
    pub c_size_high: u16,
    /// Device size middle
    pub c_size_low: u16,
    /// Max read current @VDD min
    pub vdd_r_curr_min: u8,
    /// Max read current @VDD max
    pub vdd_r_curr_max: u8,
    /// Max write current @VDD min
    pub vdd_w_curr_min: u8,
    /// Max write current @VDD max
    pub vdd_w_curr_max: u8,
    /// Device size multiplier
    pub c_size_mult: u8,
    /// Erase group size
    pub erase_grp_size: u8,
    /// Erase group size multiplier
    pub erase_grp_mult: u8,
    /// Write protect group size
    pub wp_grp_size: u8,
    /// Write protect group enable
    pub wp_grp_enable: u8,
    /// Manufacturer default ECC
    pub default_ecc: u8,
    /// Write speed factor
    pub r2w_factor: u8,
    /// Max write block length
    pub write_bl_len: u16,
    /// Partial blocks for write
    pub write_bl_partial: u16,
    /// Reserved
    pub reserved2: u32,
    /// File format group
    pub file_format_grp: u8,
    /// Copy flag
    pub copy: u8,
    /// Permanent write protection
    pub perm_write_protect: u8,
    /// Temporary write protection
    pub tmp_write_protect: u8,
    /// File format
    pub file_format: u8,
    /// ECC
    pub ecc: u8,
    /// CRC
    pub crc: u8,
}

impl Csd {
    pub fn new() -> Self {
        Self {
            csd_struct: 0,
            spec_vers: 0,
            taac: 0,
            nsac: 0,
            tran_speed: 0,
            ccc: 0,
            read_bl_len: 0,
            read_bl_partial: 0,
            write_blk_misalign: 0,
            read_blk_misalign: 0,
            dsr_imp: 0,
            reserved: 0,
            c_size_high: 0,
            c_size_low: 0,
            vdd_r_curr_min: 0,
            vdd_r_curr_max: 0,
            vdd_w_curr_min: 0,
            vdd_w_curr_max: 0,
            c_size_mult: 0,
            erase_grp_size: 0,
            erase_grp_mult: 0,
            wp_grp_size: 0,
            wp_grp_enable: 0,
            default_ecc: 0,
            r2w_factor: 0,
            write_bl_len: 0,
            write_bl_partial: 0,
            reserved2: 0,
            file_format_grp: 0,
            copy: 0,
            perm_write_protect: 0,
            tmp_write_protect: 0,
            file_format: 0,
            ecc: 0,
            crc: 0,
        }
    }
    
    /// Get card capacity in bytes
    pub fn capacity(&self) -> u64 {
        let c_size = ((self.c_size_high as u32) << 10) | ((self.c_size_low as u32) << 2) |
                     ((self.reserved >> 6) as u32);
        let c_size_mult = ((self.erase_grp_size as u32) << 1) | ((self.erase_grp_mult >> 7) as u32);
        let block_len = 1u32 << (self.read_bl_len as u32);
        let mult = 1u32 << (c_size_mult as u32 + 2);
        let block_count = (c_size as u32 + 1) * mult;
        (block_count as u64) * (block_len as u64)
    }
    
    /// Get block size
    pub fn block_size(&self) -> u32 {
        1u32 << (self.read_bl_len as u32)
    }
}
