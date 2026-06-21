//! FIS (Frame Information Structure) Structures
//!
//! FIS structures are used for communication between the host and SATA devices.
//! There are several types of FIS, but we primarily use the Register FIS
//! for command communication.

/// FIS types
#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum FisType {
    RegH2D = 0x27,   // Register FIS - Host to Device
    RegD2H = 0x34,   // Register FIS - Device to Host
    DmaActivate = 0x39, // DMA Activate FIS - Device to Host
    DmaSetup = 0x41,  // DMA Setup FIS
    Data = 0x46,     // Data FIS
    Bist = 0x58,     // BIST Activate FIS
    PioSetup = 0x5F,  // PIO Setup FIS - Device to Host
    SetDevBits = 0xA1, // Set Device Bits FIS - Device to Host
}

/// Register FIS - Host to Device
#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FisRegH2D {
    /// FIS type (0x27 for RegH2D)
    fis_type: u8,
    /// Port multiplier and command/control
    pmport_c: u8,
    /// Command register
    command: u8,
    /// Feature (7:0)
    featurel: u8,
    /// LBA (7:0)
    lba0: u8,
    /// LBA (15:8)
    lba1: u8,
    /// LBA (23:16)
    lba2: u8,
    /// Device register
    device: u8,
    /// LBA (31:24)
    lba3: u8,
    /// LBA (39:32)
    lba4: u8,
    /// LBA (47:40)
    lba5: u8,
    /// Feature (15:8)
    featureh: u8,
    /// Count (7:0)
    countl: u8,
    /// Count (15:8)
    counth: u8,
    /// ICC (Interface Command Control)
    icc: u8,
    /// Control
    control: u8,
    /// Reserved
    reserved: [u8; 4],
}

impl FisRegH2D {
    /// Create a new Register FIS
    pub fn new() -> Self {
        Self {
            fis_type: FisType::RegH2D as u8,
            pmport_c: 0,
            command: 0,
            featurel: 0,
            lba0: 0,
            lba1: 0,
            lba2: 0,
            device: 0,
            lba3: 0,
            lba4: 0,
            lba5: 0,
            featureh: 0,
            countl: 0,
            counth: 0,
            icc: 0,
            control: 0,
            reserved: [0; 4],
        }
    }
    
    /// Set the C (Command) bit
    pub fn set_c(&mut self, value: bool) {
        if value {
            self.pmport_c |= 0x80;
        } else {
            self.pmport_c &= !0x80;
        }
    }
    
    /// Set command register
    pub fn set_command(&mut self, cmd: u8) {
        self.command = cmd;
    }
    
    /// Set LBA (48-bit)
    pub fn set_lba(&mut self, lba: u64) {
        self.lba0 = (lba & 0xFF) as u8;
        self.lba1 = ((lba >> 8) & 0xFF) as u8;
        self.lba2 = ((lba >> 16) & 0xFF) as u8;
        self.lba3 = ((lba >> 24) & 0xFF) as u8;
        self.lba4 = ((lba >> 32) & 0xFF) as u8;
        self.lba5 = ((lba >> 40) & 0xFF) as u8;
    }
    
    /// Set sector count
    pub fn set_count(&mut self, count: u16) {
        self.countl = (count & 0xFF) as u8;
        self.counth = ((count >> 8) & 0xFF) as u8;
    }
    
    /// Set device register
    pub fn set_device(&mut self, dev: u8) {
        self.device = dev;
    }
    
    /// Set device/head register (for compatibility)
    pub fn set_device_head(&mut self, dh: u8) {
        self.device = dh;
    }
    
    /// Set feature register (28-bit)
    pub fn set_feature(&mut self, feature: u16) {
        self.featurel = (feature & 0xFF) as u8;
        self.featureh = ((feature >> 8) & 0xFF) as u8;
    }
    
    /// Set control register
    pub fn set_control(&mut self, ctrl: u8) {
        self.control = ctrl;
    }
    
    /// Set ICC (Interface Command Control)
    pub fn set_icc(&mut self, icc: u8) {
        self.icc = icc;
    }
    
    /// Get the size of the FIS
    pub fn size(&self) -> usize {
        core::mem::size_of::<Self>()
    }
}

/// Register FIS - Device to Host
#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FisRegD2H {
    /// FIS type (0x34 for RegD2H)
    fis_type: u8,
    /// Port multiplier and interrupt bit
    pmport_i: u8,
    /// Status register
    status: u8,
    /// Error register
    error: u8,
    /// LBA (7:0)
    lba0: u8,
    /// LBA (15:8)
    lba1: u8,
    /// Lba (23:16)
    lba2: u8,
    /// Device register
    device: u8,
    /// LBA (31:24)
    lba3: u8,
    /// LBA (39:32)
    lba4: u8,
    /// LBA (47:40)
    lba5: u8,
    /// Reserved
    reserved0: u8,
    /// Count (7:0)
    countl: u8,
    /// Count (15:8)
    counth: u8,
    /// Reserved
    reserved1: [u8; 2],
}

impl FisRegD2H {
    /// Create a new Register FIS (Device to Host)
    pub fn new() -> Self {
        Self {
            fis_type: FisType::RegD2H as u8,
            pmport_i: 0,
            status: 0,
            error: 0,
            lba0: 0,
            lba1: 0,
            lba2: 0,
            device: 0,
            lba3: 0,
            lba4: 0,
            lba5: 0,
            reserved0: 0,
            countl: 0,
            counth: 0,
            reserved1: [0; 2],
        }
    }
    
    /// Check if interrupt bit is set
    pub fn has_interrupt(&self) -> bool {
        (self.pmport_i & 0x80) != 0
    }
    
    /// Get status
    pub fn status(&self) -> u8 {
        self.status
    }
    
    /// Get error
    pub fn error(&self) -> u8 {
        self.error
    }
    
    /// Check if busy
    pub fn is_busy(&self) -> bool {
        (self.status & 0x80) != 0
    }
    
    /// Check if data request
    pub fn has_drq(&self) -> bool {
        (self.status & 0x08) != 0
    }
    
    /// Check if error
    pub fn has_error(&self) -> bool {
        (self.status & 0x01) != 0
    }
    
    /// Get sector count
    pub fn count(&self) -> u16 {
        (self.countl as u16) | ((self.counth as u16) << 8)
    }
    
    /// Get LBA
    pub fn lba(&self) -> u64 {
        (self.lba0 as u64) |
        ((self.lba1 as u64) << 8) |
        ((self.lba2 as u64) << 16) |
        ((self.lba3 as u64) << 24) |
        ((self.lba4 as u64) << 32) |
        ((self.lba5 as u64) << 40)
    }
}

/// PIO Setup FIS - Device to Host
#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FisPioSetup {
    /// FIS type (0x5F for PIO Setup)
    fis_type: u8,
    /// Port multiplier, direction, and interrupt
    pmport_d_i: u8,
    /// Status register
    status: u8,
    /// Error register
    error: u8,
    /// LBA (7:0)
    lba0: u8,
    /// LBA (15:8)
    lba1: u8,
    /// LBA (23:16)
    lba2: u8,
    /// Device register
    device: u8,
    /// LBA (31:24)
    lba3: u8,
    /// LBA (39:32)
    lba4: u8,
    /// LBA (47:40)
    lba5: u8,
    /// Reserved
    reserved0: u8,
    /// Count (7:0)
    countl: u8,
    /// Count (15:8)
    counth: u8,
    /// E_Status (new value of status register)
    e_status: u8,
    /// Reserved
    reserved1: u8,
    /// Transfer count
    trans_count: u16,
}

impl FisPioSetup {
    /// Create a new PIO Setup FIS
    pub fn new() -> Self {
        Self {
            fis_type: FisType::PioSetup as u8,
            pmport_d_i: 0,
            status: 0,
            error: 0,
            lba0: 0,
            lba1: 0,
            lba2: 0,
            device: 0,
            lba3: 0,
            lba4: 0,
            lba5: 0,
            reserved0: 0,
            countl: 0,
            counth: 0,
            e_status: 0,
            reserved1: 0,
            trans_count: 0,
        }
    }
    
    /// Get transfer count
    pub fn transfer_count(&self) -> u16 {
        self.trans_count
    }
}

/// DMA Setup FIS
#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FisDmaSetup {
    /// FIS type (0x41 for DMA Setup)
    fis_type: u8,
    /// Port multiplier and direction
    pmport_d: u8,
    /// Reserved
    reserved0: [u8; 2],
    /// DMA Buffer Identifier Low
    dmail: u32,
    /// DMA Buffer Identifier High
    dmaih: u32,
    /// Reserved
    reserved1: [u8; 4],
    /// DMA Offset
    offset: u32,
    /// Reserved
    reserved2: [u8; 4],
    /// Transfer Count
    count: u32,
    /// Reserved
    reserved3: [u8; 4],
}

impl FisDmaSetup {
    /// Create a new DMA Setup FIS
    pub fn new() -> Self {
        Self {
            fis_type: FisType::DmaSetup as u8,
            pmport_d: 0,
            reserved0: [0; 2],
            dmail: 0,
            dmaih: 0,
            reserved1: [0; 4],
            offset: 0,
            reserved2: [0; 4],
            count: 0,
            reserved3: [0; 4],
        }
    }
    
    /// Set auto-activate bit
    pub fn set_auto_activate(&mut self, value: bool) {
        if value {
            self.pmport_d |= 0x80;
        } else {
            self.pmport_d &= !0x80;
        }
    }
    
    /// Set DMA buffer identifier
    pub fn set_buffer_id(&mut self, low: u32, high: u32) {
        self.dmail = low;
        self.dmaih = high;
    }
    
    /// Set transfer count
    pub fn set_count(&mut self, count: u32) {
        self.count = count;
    }
}

/// Data FIS
#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct FisData {
    /// FIS type (0x46 for Data)
    fis_type: u8,
    /// Port multiplier
    pmport: u8,
    /// Reserved
    reserved: [u8; 2],
    /// Data payload
    data: [u32; 1], // Variable size, at least 1 dword
}

impl FisData {
    /// Create a new Data FIS
    pub fn new() -> Self {
        Self {
            fis_type: FisType::Data as u8,
            pmport: 0,
            reserved: [0; 2],
            data: [0; 1],
        }
    }
    
    /// Get data at offset
    pub fn get_data(&self, offset: usize) -> u32 {
        self.data[offset]
    }
    
    /// Set data at offset
    pub fn set_data(&mut self, offset: usize, value: u32) {
        self.data[offset] = value;
    }
}
