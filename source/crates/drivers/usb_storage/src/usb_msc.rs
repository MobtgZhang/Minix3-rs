//! USB Mass Storage Class Implementation
//!
//! This module implements the USB Mass Storage device abstraction.

use common::error::Error;

/// USB device state
#[derive(Debug)]
pub struct UsbMscDevice {
    /// Device address
    address: u8,
    /// Interface number
    interface: u8,
    /// Endpoints
    bulk_in: u8,
    bulk_out: u8,
    /// Maximum LUN
    max_lun: u8,
    /// Block size
    block_size: u32,
    /// Block count
    block_count: u64,
    /// Is removable
    removable: bool,
    /// Is write protected
    write_protected: bool,
    /// Is ready
    ready: bool,
}

impl UsbMscDevice {
    /// Create a new USB MSC device
    pub fn new(address: u8, interface: u8) -> Self {
        Self {
            address,
            interface,
            bulk_in: 0x81,  // Default endpoint 1 IN
            bulk_out: 0x02, // Default endpoint 2 OUT
            max_lun: 0,
            block_size: 512,
            block_count: 0,
            removable: true,
            write_protected: false,
            ready: false,
        }
    }
    
    /// Initialize the device
    pub fn init(&mut self) -> Result<(), Error> {
        // In real implementation:
        // 1. Set address
        // 2. Configure interface
        // 3. Get max LUN
        // 4. Send BOT Reset
        // 5. Get inquiry data
        // 6. Read capacity
        
        self.ready = true;
        Ok(())
    }
    
    /// Set bulk endpoints
    pub fn set_endpoints(&mut self, bulk_in: u8, bulk_out: u8) {
        self.bulk_in = bulk_in;
        self.bulk_out = bulk_out;
    }
    
    /// Set max LUN
    pub fn set_max_lun(&mut self, lun: u8) {
        self.max_lun = lun;
    }
    
    /// Set block size
    pub fn set_block_size(&mut self, size: u32) {
        self.block_size = size;
    }
    
    /// Set block count
    pub fn set_block_count(&mut self, count: u64) {
        self.block_count = count;
    }
    
    /// Set removable flag
    pub fn set_removable(&mut self, removable: bool) {
        self.removable = removable;
    }
    
    /// Set write protected flag
    pub fn set_write_protected(&mut self, protected: bool) {
        self.write_protected = protected;
    }
    
    /// Get block size
    pub fn block_size(&self) -> u32 {
        self.block_size
    }
    
    /// Get block count
    pub fn block_count(&self) -> u64 {
        self.block_count
    }
    
    /// Get capacity
    pub fn capacity(&self) -> u64 {
        self.block_count * (self.block_size as u64)
    }
    
    /// Check if removable
    pub fn removable(&self) -> bool {
        self.removable
    }
    
    /// Check if ready
    pub fn is_ready(&self) -> bool {
        self.ready
    }
    
    /// Read blocks
    pub fn read(&mut self, _lba: u64, buf: &mut [u8]) -> Result<usize, Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        // In real implementation:
        // 1. Build CBW (Command Block Wrapper)
        // 2. Send CBW via bulk OUT
        // 3. Receive data via bulk IN
        // 4. Receive CSW (Command Status Wrapper)
        // 5. Return data length
        
        let bytes = buf.len().min(self.block_size as usize);
        Ok(bytes)
    }
    
    /// Write blocks
    pub fn write(&mut self, _lba: u64, buf: &[u8]) -> Result<usize, Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        if self.write_protected {
            return Err(Error::Perm);
        }
        
        // In real implementation:
        // 1. Build CBW
        // 2. Send CBW via bulk OUT
        // 3. Send data via bulk OUT
        // 4. Receive CSW
        
        let bytes = buf.len().min(self.block_size as usize);
        Ok(bytes)
    }
    
    /// Synchronize cache (flush)
    pub fn sync(&mut self) -> Result<(), Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        // Send SYNCHRONIZE CACHE SCSI command via BOT
        Ok(())
    }
    
    /// Eject the device
    pub fn eject(&mut self) -> Result<(), Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        // Send START/STOP UNIT command with LoEj=1, Start=0
        self.ready = false;
        Ok(())
    }
}

impl Default for UsbMscDevice {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

/// USB MSC subclass codes
#[derive(Debug, Clone, Copy)]
pub enum UsbMscSubclass {
    /// RBC (Reduced Block Commands)
    Rbc = 0x01,
    /// SFF-8020i (MMC-2)
    Sff8020i = 0x02,
    /// QIC-157
    Qic157 = 0x03,
    /// UFI (USB Floppy Interface)
    Ufi = 0x04,
    /// SFF-8070i
    Sff8070i = 0x05,
    /// SCSI Transparent Command Set
    Scsi = 0x06,
}

impl UsbMscSubclass {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0x01 => Some(UsbMscSubclass::Rbc),
            0x02 => Some(UsbMscSubclass::Sff8020i),
            0x03 => Some(UsbMscSubclass::Qic157),
            0x04 => Some(UsbMscSubclass::Ufi),
            0x05 => Some(UsbMscSubclass::Sff8070i),
            0x06 => Some(UsbMscSubclass::Scsi),
            _ => None,
        }
    }
}

/// USB MSC protocol codes
#[derive(Debug, Clone, Copy)]
pub enum UsbMscProtocol {
    /// CBI (Command/Bulk/Interrupt) with command completion interrupt
    CbiComplt = 0x00,
    /// CBI (Command/Bulk/Interrupt) without command completion
    CbiNoComplt = 0x01,
    /// Bulk-only Transport
    BulkOnly = 0x50,
}

impl UsbMscProtocol {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0x00 => Some(UsbMscProtocol::CbiComplt),
            0x01 => Some(UsbMscProtocol::CbiNoComplt),
            0x50 => Some(UsbMscProtocol::BulkOnly),
            _ => None,
        }
    }
}

/// USB Request Class codes
pub const USB_CLASS_MASS_STORAGE: u8 = 0x08;

/// BOT (Bulk-Only Transport) status codes
#[derive(Debug, Clone, Copy)]
pub enum BotStatus {
    /// Command passed
    Good = 0x00,
    /// Command failed
    Fail = 0x01,
    /// Phase error
    PhaseError = 0x02,
    /// Reserved
    Reserved = 0x03,
}
