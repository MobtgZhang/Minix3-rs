//! SCSI Command Definitions
//!
//! This module defines common SCSI command structures and constants.

/// SCSI command operation codes
#[derive(Debug, Clone, Copy)]
pub enum ScsiOpCode {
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
    /// Reassign Blocks
    ReassignBlocks = 0x07,
    /// Read (6)
    Read6 = 0x08,
    /// Write (6)
    Write6 = 0x0A,
    /// Seek (6)
    Seek6 = 0x0B,
    /// Inquiry
    Inquiry = 0x12,
    /// Mode Select (6)
    ModeSelect6 = 0x15,
    /// Reserve (6)
    Reserve6 = 0x16,
    /// Release (6)
    Release6 = 0x17,
    /// Copy
    Copy = 0x18,
    /// Erase (6)
    Erase6 = 0x19,
    /// Mode Sense (6)
    ModeSense6 = 0x1A,
    /// Start/Stop Unit
    StartStopUnit = 0x1B,
    /// Receive Diagnostic Results
    RecvDiagResults = 0x1C,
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
    /// Seek (10)
    Seek10 = 0x2B,
    /// Write Verify (10)
    WriteVerify10 = 0x2E,
    /// Verify (10)
    Verify10 = 0x2F,
    /// Search Data High (10)
    SearchDataHigh10 = 0x30,
    /// Search Data Equal (10)
    SearchDataEqual10 = 0x31,
    /// Search Data Low (10)
    SearchDataLow10 = 0x32,
    /// Set Limits (10)
    SetLimits10 = 0x33,
    /// Read Element Status
    ReadElementStatus = 0xB8,
    /// Read (12)
    Read12 = 0xA8,
    /// Write (12)
    Write12 = 0xAA,
    /// Verify (12)
    Verify12 = 0xAF,
    /// Service Action In (16) — READ CAPACITY(16) is service action 0x10
    /// issued through this opcode (SCSI SBC-3).
    ServiceActionIn16 = 0x9E,
}

/// SCSI device types
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScsiDeviceType {
    /// Direct access block device (disk)
    DirectAccess = 0x00,
    /// Sequential access device (tape)
    SequentialAccess = 0x01,
    /// Printer device
    Printer = 0x02,
    /// Processor device
    Processor = 0x03,
    /// Write once device
    WriteOnce = 0x04,
    /// CD/DVD device
    Cdrom = 0x05,
    /// Scanner device
    Scanner = 0x06,
    /// Optical memory device
    Optical = 0x07,
    /// Medium changer
    MediumChanger = 0x08,
    /// Communications device
    Communications = 0x09,
    /// Storage array controller
    StorageController = 0x0C,
    /// Enclosure services
    EnclosureServices = 0x0D,
    /// Reduced block commands device
    Rbc = 0x0E,
    /// Optical card reader
    OpticalCard = 0x0F,
    /// Unknown or no device
    Unknown = 0x1F,
}

impl ScsiDeviceType {
    pub fn from_u8(val: u8) -> Self {
        match val & 0x1F {
            0x00 => ScsiDeviceType::DirectAccess,
            0x01 => ScsiDeviceType::SequentialAccess,
            0x02 => ScsiDeviceType::Printer,
            0x03 => ScsiDeviceType::Processor,
            0x04 => ScsiDeviceType::WriteOnce,
            0x05 => ScsiDeviceType::Cdrom,
            0x06 => ScsiDeviceType::Scanner,
            0x07 => ScsiDeviceType::Optical,
            0x08 => ScsiDeviceType::MediumChanger,
            0x09 => ScsiDeviceType::Communications,
            0x0C => ScsiDeviceType::StorageController,
            0x0D => ScsiDeviceType::EnclosureServices,
            0x0E => ScsiDeviceType::Rbc,
            0x0F => ScsiDeviceType::OpticalCard,
            _ => ScsiDeviceType::Unknown,
        }
    }
    
    pub fn to_str(&self) -> &'static str {
        match self {
            ScsiDeviceType::DirectAccess => "disk",
            ScsiDeviceType::SequentialAccess => "tape",
            ScsiDeviceType::Printer => "printer",
            ScsiDeviceType::Processor => "processor",
            ScsiDeviceType::WriteOnce => "worm",
            ScsiDeviceType::Cdrom => "cdrom",
            ScsiDeviceType::Scanner => "scanner",
            ScsiDeviceType::Optical => "optical",
            ScsiDeviceType::MediumChanger => "changer",
            ScsiDeviceType::Communications => "comm",
            ScsiDeviceType::StorageController => "controller",
            ScsiDeviceType::EnclosureServices => "enclosure",
            ScsiDeviceType::Rbc => "rbc",
            ScsiDeviceType::OpticalCard => "optical-card",
            ScsiDeviceType::Unknown => "unknown",
        }
    }
}

/// SCSI status codes
#[derive(Debug, Clone, Copy)]
pub enum ScsiStatus {
    /// Good
    Good = 0x00,
    /// Check Condition
    CheckCondition = 0x02,
    /// Condition Met
    ConditionMet = 0x04,
    /// Busy
    Busy = 0x08,
    /// Intermediate
    Intermediate = 0x10,
    /// Reservation Conflict
    ReservationConflict = 0x18,
    /// Command Terminated
    CommandTerminated = 0x22,
    /// Queue Full
    QueueFull = 0x28,
}

/// SCSI sense keys
#[derive(Debug, Clone, Copy)]
pub enum ScsiSenseKey {
    /// No Sense
    NoSense = 0x00,
    /// Recovered Error
    RecoveredError = 0x01,
    /// Not Ready
    NotReady = 0x02,
    /// Medium Error
    MediumError = 0x03,
    /// Hardware Error
    HardwareError = 0x04,
    /// Illegal Request
    IllegalRequest = 0x05,
    /// Unit Attention
    UnitAttention = 0x06,
    /// Data Protect
    DataProtect = 0x07,
    /// Blank Check
    BlankCheck = 0x08,
    /// Vendor Specific
    VendorSpecific = 0x09,
    /// Copy Aborted
    CopyAborted = 0x0A,
    /// Aborted Command
    AbortedCommand = 0x0B,
    /// Equal
    Equal = 0x0C,
    /// Volume Overflow
    VolumeOverflow = 0x0D,
    /// Miscompare
    Miscompare = 0x0E,
    /// Reserved
    Reserved = 0x0F,
}

/// SCSI INQUIRY command (0x12)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiInquiryCmd {
    /// Operation code (0x12)
    pub opcode: u8,
    /// LUN and EVPD
    pub lun_evpd: u8,
    /// Page code
    pub page_code: u8,
    /// Allocation length
    pub alloc_length: u8,
    /// Control
    pub control: u8,
}

impl ScsiInquiryCmd {
    pub fn new(lun: u8, evpd: bool, page_code: u8, alloc_length: u8) -> Self {
        Self {
            opcode: 0x12,
            lun_evpd: (lun & 0x1F) | ((evpd as u8) << 1),
            page_code,
            alloc_length,
            control: 0,
        }
    }
}

/// SCSI INQUIRY response
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ScsiInquiryData {
    /// Peripheral device type
    pub peripheral: u8,
    /// Peripheral qualifier
    pub qualifier: u8,
    /// Device type modifier
    pub device_type: u8,
    /// RMB (removable medium)
    pub removable: u8,
    /// Version
    pub version: u8,
    /// Response data format
    pub data_format: u8,
    /// Additional length
    pub additional_length: u8,
    /// Reserved
    pub reserved1: u8,
    /// Reserved
    pub reserved2: u8,
    /// Flags
    pub flags: u8,
    /// Vendor identification
    pub vendor: [u8; 8],
    /// Product identification
    pub product: [u8; 16],
    /// Product revision
    pub revision: [u8; 4],
}

impl ScsiInquiryData {
    pub fn device_type(&self) -> ScsiDeviceType {
        ScsiDeviceType::from_u8(self.peripheral)
    }
    
    pub fn is_removable(&self) -> bool {
        (self.removable & 0x80) != 0
    }
}

/// SCSI REQUEST SENSE command (0x03)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiRequestSenseCmd {
    /// Operation code (0x03)
    pub opcode: u8,
    /// Desc and LUN
    pub desc_lun: u8,
    /// Reserved
    pub reserved: u8,
    /// Reserved
    pub reserved2: u8,
    /// Allocation length
    pub alloc_length: u8,
    /// Control
    pub control: u8,
}

/// SCSI sense data
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ScsiSenseData {
    /// Error code
    pub error_code: u8,
    /// Segment number
    pub segment: u8,
    /// Sense key and info
    pub sense_key: u8,
    /// Information
    pub information: [u8; 4],
    /// Additional sense length
    pub additional_length: u8,
    /// Command specific information
    pub command_info: [u8; 4],
    /// Additional sense code
    pub asc: u8,
    /// Additional sense code qualifier
    pub ascq: u8,
    /// Field replaceable unit code
    pub fru: u8,
    /// Sense key specific
    pub sense_key_specific: [u8; 3],
}

impl ScsiSenseData {
    pub fn sense_key(&self) -> ScsiSenseKey {
        ScsiSenseKey::from_u8(self.sense_key & 0x0F)
    }
    
    pub fn valid(&self) -> bool {
        (self.error_code & 0x80) != 0
    }
}

impl ScsiSenseKey {
    pub fn from_u8(val: u8) -> Self {
        match val & 0x0F {
            0x00 => ScsiSenseKey::NoSense,
            0x01 => ScsiSenseKey::RecoveredError,
            0x02 => ScsiSenseKey::NotReady,
            0x03 => ScsiSenseKey::MediumError,
            0x04 => ScsiSenseKey::HardwareError,
            0x05 => ScsiSenseKey::IllegalRequest,
            0x06 => ScsiSenseKey::UnitAttention,
            0x07 => ScsiSenseKey::DataProtect,
            0x08 => ScsiSenseKey::BlankCheck,
            0x09 => ScsiSenseKey::VendorSpecific,
            0x0A => ScsiSenseKey::CopyAborted,
            0x0B => ScsiSenseKey::AbortedCommand,
            0x0C => ScsiSenseKey::Equal,
            0x0D => ScsiSenseKey::VolumeOverflow,
            0x0E => ScsiSenseKey::Miscompare,
            _ => ScsiSenseKey::Reserved,
        }
    }
}

/// SCSI READ (10) command (0x28)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiRead10Cmd {
    /// Operation code (0x28)
    pub opcode: u8,
    /// LUN and RDPROTECT
    pub lun_protect: u8,
    /// Logical block address
    pub lba: [u8; 4],
    /// Group number
    pub group: u8,
    /// Transfer length
    pub transfer_length: [u8; 2],
    /// Control
    pub control: u8,
}

impl ScsiRead10Cmd {
    pub fn new(lba: u32, length: u16) -> Self {
        let lba_bytes = lba.to_be_bytes();
        let len_bytes = length.to_be_bytes();
        Self {
            opcode: 0x28,
            lun_protect: 0,
            lba: lba_bytes,
            group: 0,
            transfer_length: len_bytes,
            control: 0,
        }
    }
    
    pub fn lba(&self) -> u32 {
        u32::from_be_bytes(self.lba)
    }
    
    pub fn length(&self) -> u16 {
        u16::from_be_bytes(self.transfer_length)
    }
}

/// SCSI WRITE (10) command (0x2A)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiWrite10Cmd {
    /// Operation code (0x2A)
    pub opcode: u8,
    /// LUN and WRPROTECT
    pub lun_protect: u8,
    /// Logical block address
    pub lba: [u8; 4],
    /// Group number
    pub group: u8,
    /// Transfer length
    pub transfer_length: [u8; 2],
    /// Control
    pub control: u8,
}

impl ScsiWrite10Cmd {
    pub fn new(lba: u32, length: u16) -> Self {
        let lba_bytes = lba.to_be_bytes();
        let len_bytes = length.to_be_bytes();
        Self {
            opcode: 0x2A,
            lun_protect: 0,
            lba: lba_bytes,
            group: 0,
            transfer_length: len_bytes,
            control: 0,
        }
    }
    
    pub fn lba(&self) -> u32 {
        u32::from_be_bytes(self.lba)
    }
    
    pub fn length(&self) -> u16 {
        u16::from_be_bytes(self.transfer_length)
    }
}

/// SCSI READ CAPACITY (10) command response
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ScsiReadCapacity10 {
    /// Returned logical block address
    pub returned_lba: u32,
    /// Block length in bytes
    pub block_length: u32,
}

impl ScsiReadCapacity10 {
    pub fn total_blocks(&self) -> u64 {
        (self.returned_lba as u64) + 1
    }
    
    pub fn block_size(&self) -> u32 {
        self.block_length
    }
    
    pub fn total_size(&self) -> u64 {
        self.total_blocks() * (self.block_length as u64)
    }
}

/// SCSI START STOP UNIT command (0x1B)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiStartStopCmd {
    /// Operation code (0x1B)
    pub opcode: u8,
    /// Immed and LUN
    pub immed_lun: u8,
    /// Reserved
    pub reserved1: u8,
    /// Start and LoEj
    pub start_eject: u8,
    /// Control
    pub control: u8,
}

impl ScsiStartStopCmd {
    pub fn new(start: bool, load_eject: bool, immediate: bool, lun: u8) -> Self {
        Self {
            opcode: 0x1B,
            immed_lun: (lun & 0x1F) | ((immediate as u8) << 0),
            reserved1: 0,
            start_eject: ((start as u8) << 0) | ((load_eject as u8) << 1),
            control: 0,
        }
    }
}

/// SCSI TEST UNIT READY command (0x00)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiTestUnitReadyCmd {
    /// Operation code (0x00)
    pub opcode: u8,
    /// Reserved
    pub reserved1: u8,
    /// Reserved
    pub reserved2: u8,
    /// Reserved
    pub reserved3: u8,
    /// Reserved
    pub reserved4: u8,
    /// Control
    pub control: u8,
}

impl ScsiTestUnitReadyCmd {
    pub fn new() -> Self {
        Self {
            opcode: 0x00,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            reserved4: 0,
            control: 0,
        }
    }
}
