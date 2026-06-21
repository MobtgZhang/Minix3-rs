//! SCSI Command Translator
//!
//! This module translates between USB BOT (Bulk-Only Transport)
//! commands and SCSI commands for USB mass storage devices.

/// SCSI command codes
#[derive(Debug, Clone, Copy)]
pub enum ScsiCommand {
    /// Test Unit Ready
    TestUnitReady = 0x00,
    /// Rezero Unit
    RezeroUnit = 0x01,
    /// Request Sense
    RequestSense = 0x03,
    /// Format Unit
    FormatUnit = 0x04,
    /// Read Block Limits
    ReadBlockLimits = 0x05,
    /// Read (6)
    Read6 = 0x08,
    /// Write (6)
    Write6 = 0x0A,
    /// Inquiry
    Inquiry = 0x12,
    /// Mode Select (6)
    ModeSelect6 = 0x15,
    /// Mode Sense (6)
    ModeSense6 = 0x1A,
    /// Start/Stop Unit
    StartStopUnit = 0x1B,
    /// Send Diagnostic
    SendDiagnostic = 0x1D,
    /// Prevent/Allow Medium Removal
    PreventMediumRemoval = 0x1E,
    /// Read Capacity (10)
    ReadCapacity10 = 0x25,
    /// Read (10)
    Read10 = 0x28,
    /// Write (10)
    Write10 = 0x2A,
    /// Read (12)
    Read12 = 0xA8,
    /// Write (12)
    Write12 = 0xAA,
    /// Synchronize Cache
    SyncCache = 0x35,
}

/// CBW (Command Block Wrapper) structure
#[repr(C)]
#[derive(Debug, Clone)]
pub struct BotCbw {
    /// Signature (must be 0x43425355 'USBC')
    pub signature: [u8; 4],
    /// Tag (must match CSW tag)
    pub tag: u32,
    /// Data transfer length
    pub data_len: u32,
    /// Flags (0x00 = host to device, 0x80 = device to host)
    pub flags: u8,
    /// LUN (bits 0-3)
    pub lun: u8,
    /// CBWCB length (bits 0-4)
    pub cbwcb_len: u8,
    /// Command block
    pub cbwcb: [u8; 16],
}

impl BotCbw {
    /// Create a new CBW
    pub fn new(tag: u32, data_len: u32, dir_in: bool, lun: u8) -> Self {
        Self {
            signature: [0x55, 0x53, 0x42, 0x43], // 'USBC'
            tag,
            data_len,
            flags: if dir_in { 0x80 } else { 0x00 },
            lun,
            cbwcb_len: 0,
            cbwcb: [0; 16],
        }
    }
    
    /// Build TEST UNIT READY command
    pub fn test_unit_ready(&mut self) {
        self.cbwcb[0] = ScsiCommand::TestUnitReady as u8;
        self.cbwcb_len = 6;
    }
    
    /// Build INQUIRY command
    pub fn inquiry(&mut self, evpd: bool, page_code: u8, alloc_len: u8) {
        self.cbwcb[0] = ScsiCommand::Inquiry as u8;
        self.cbwcb[1] = if evpd { 0x01 } else { 0x00 };
        self.cbwcb[2] = page_code;
        self.cbwcb[3] = 0;
        self.cbwcb[4] = alloc_len;
        self.cbwcb[5] = 0;
        self.cbwcb_len = 6;
    }
    
    /// Build READ CAPACITY (10) command
    pub fn read_capacity(&mut self) {
        self.cbwcb[0] = ScsiCommand::ReadCapacity10 as u8;
        self.cbwcb[1] = 0;
        self.cbwcb[2..10].fill(0);
        self.cbwcb_len = 10;
    }
    
    /// Build READ (10) command
    pub fn read10(&mut self, lba: u32, len: u16) {
        self.cbwcb[0] = ScsiCommand::Read10 as u8;
        self.cbwcb[1] = 0;
        self.cbwcb[2] = ((lba >> 24) & 0xFF) as u8;
        self.cbwcb[3] = ((lba >> 16) & 0xFF) as u8;
        self.cbwcb[4] = ((lba >> 8) & 0xFF) as u8;
        self.cbwcb[5] = (lba & 0xFF) as u8;
        self.cbwcb[6] = 0;
        self.cbwcb[7] = ((len >> 8) & 0xFF) as u8;
        self.cbwcb[8] = (len & 0xFF) as u8;
        self.cbwcb[9] = 0;
        self.cbwcb_len = 10;
    }
    
    /// Build WRITE (10) command
    pub fn write10(&mut self, lba: u32, len: u16) {
        self.cbwcb[0] = ScsiCommand::Write10 as u8;
        self.cbwcb[1] = 0;
        self.cbwcb[2] = ((lba >> 24) & 0xFF) as u8;
        self.cbwcb[3] = ((lba >> 16) & 0xFF) as u8;
        self.cbwcb[4] = ((lba >> 8) & 0xFF) as u8;
        self.cbwcb[5] = (lba & 0xFF) as u8;
        self.cbwcb[6] = 0;
        self.cbwcb[7] = ((len >> 8) & 0xFF) as u8;
        self.cbwcb[8] = (len & 0xFF) as u8;
        self.cbwcb[9] = 0;
        self.cbwcb_len = 10;
    }
    
    /// Build SYNCHRONIZE CACHE command
    pub fn sync_cache(&mut self, lba: u32, len: u16) {
        self.cbwcb[0] = ScsiCommand::SyncCache as u8;
        self.cbwcb[1] = 0;
        self.cbwcb[2] = ((lba >> 24) & 0xFF) as u8;
        self.cbwcb[3] = ((lba >> 16) & 0xFF) as u8;
        self.cbwcb[4] = ((lba >> 8) & 0xFF) as u8;
        self.cbwcb[5] = (lba & 0xFF) as u8;
        self.cbwcb[6] = 0;
        self.cbwcb[7] = ((len >> 8) & 0xFF) as u8;
        self.cbwcb[8] = (len & 0xFF) as u8;
        self.cbwcb[9] = 0;
        self.cbwcb_len = 10;
    }
    
    /// Build START/STOP UNIT command
    pub fn start_stop_unit(&mut self, start: bool, load_eject: bool) {
        self.cbwcb[0] = ScsiCommand::StartStopUnit as u8;
        self.cbwcb[1] = 0;
        self.cbwcb[2] = 0;
        self.cbwcb[3] = 0;
        self.cbwcb[4] = ((load_eject as u8) << 1) | (start as u8);
        self.cbwcb[5] = 0;
        self.cbwcb_len = 6;
    }
    
    /// Build REQUEST SENSE command
    pub fn request_sense(&mut self, desc: bool, alloc_len: u8) {
        self.cbwcb[0] = ScsiCommand::RequestSense as u8;
        self.cbwcb[1] = if desc { 0x01 } else { 0x00 };
        self.cbwcb[2] = 0;
        self.cbwcb[3] = 0;
        self.cbwcb[4] = alloc_len;
        self.cbwcb[5] = 0;
        self.cbwcb_len = 6;
    }
    
    /// Check signature
    pub fn check_signature(&self) -> bool {
        self.signature == [0x55, 0x53, 0x42, 0x43]
    }
}

/// CSW (Command Status Wrapper) structure
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct BotCsw {
    /// Signature (must be 0x53425355 'USBS')
    pub signature: [u8; 4],
    /// Tag (must match CBW tag)
    pub tag: u32,
    /// Data residue
    pub data_residue: u32,
    /// Status (0=Good, 1=Fail, 2=Phase Error)
    pub status: u8,
}

impl BotCsw {
    pub fn new() -> Self {
        Self {
            signature: [0x55, 0x53, 0x42, 0x53],
            tag: 0,
            data_residue: 0,
            status: 0,
        }
    }
    
    /// Check signature
    pub fn check_signature(&self) -> bool {
        self.signature == [0x55, 0x53, 0x42, 0x53]
    }
    
    /// Get status
    pub fn get_status(&self) -> BotCswStatus {
        match self.status {
            0 => BotCswStatus::Good,
            1 => BotCswStatus::Fail,
            2 => BotCswStatus::PhaseError,
            _ => BotCswStatus::Reserved,
        }
    }
}

impl Default for BotCsw {
    fn default() -> Self {
        Self::new()
    }
}

/// BOT CSW status
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BotCswStatus {
    /// Command passed
    Good = 0,
    /// Command failed
    Fail = 1,
    /// Phase error
    PhaseError = 2,
    /// Reserved
    Reserved = 3,
}
