//! SCSI Device Implementation
//!
//! This module implements the SCSI device abstraction.

use crate::scsi_cmd::{ScsiDeviceType, ScsiOpCode, ScsiReadCapacity10};
use crate::ScsiTargetId;
use common::error::Error;

/// SCSI device state
#[derive(Debug)]
pub struct ScsiDevice {
    /// Target ID
    target: ScsiTargetId,
    /// Device type
    device_type: ScsiDeviceType,
    /// Vendor string
    vendor: [u8; 8],
    /// Product string
    product: [u8; 16],
    /// Revision string
    revision: [u8; 4],
    /// Block size
    block_size: u32,
    /// Total blocks
    total_blocks: u64,
    /// Is removable
    removable: bool,
    /// Is write protected
    write_protected: bool,
    /// Is ready
    ready: bool,
}

impl ScsiDevice {
    /// Create a new SCSI device
    pub fn new(target: ScsiTargetId, device_type: ScsiDeviceType, 
               vendor: &[u8], product: &[u8]) -> Self {
        let mut v = [0u8; 8];
        let mut p = [0u8; 16];
        
        v.copy_from_slice(&vendor[..vendor.len().min(8)]);
        p.copy_from_slice(&product[..product.len().min(16)]);
        
        Self {
            target,
            device_type,
            vendor: v,
            product: p,
            revision: [0; 4],
            block_size: 512,
            total_blocks: 0,
            removable: false,
            write_protected: false,
            ready: false,
        }
    }
    
    /// Get target ID
    pub fn target(&self) -> ScsiTargetId {
        self.target
    }
    
    /// Get device type
    pub fn device_type(&self) -> ScsiDeviceType {
        self.device_type
    }
    
    /// Get vendor string
    pub fn vendor(&self) -> &[u8] {
        &self.vendor
    }
    
    /// Get product string
    pub fn product(&self) -> &[u8] {
        &self.product
    }
    
    /// Get block size
    pub fn block_size(&self) -> u32 {
        self.block_size
    }
    
    /// Get total blocks
    pub fn total_blocks(&self) -> u64 {
        self.total_blocks
    }
    
    /// Get total capacity in bytes
    pub fn total_capacity(&self) -> u64 {
        self.total_blocks * (self.block_size as u64)
    }
    
    /// Check if removable
    pub fn is_removable(&self) -> bool {
        self.removable
    }
    
    /// Check if write protected
    pub fn is_write_protected(&self) -> bool {
        self.write_protected
    }
    
    /// Check if ready
    pub fn is_ready(&self) -> bool {
        self.ready
    }
    
    /// Set block size
    pub fn set_block_size(&mut self, size: u32) {
        self.block_size = size;
    }
    
    /// Set total blocks
    pub fn set_total_blocks(&mut self, blocks: u64) {
        self.total_blocks = blocks;
    }
    
    /// Set removable flag
    pub fn set_removable(&mut self, removable: bool) {
        self.removable = removable;
    }
    
    /// Set write protected flag
    pub fn set_write_protected(&mut self, protected: bool) {
        self.write_protected = protected;
    }
    
    /// Set ready flag
    pub fn set_ready(&mut self, ready: bool) {
        self.ready = ready;
    }
    
    /// Perform INQUIRY command
    pub fn inquiry(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        // Build INQUIRY command
        let mut cmd = [0u8; 16];
        cmd[0] = ScsiOpCode::Inquiry as u8;
        cmd[1] = (self.target.lun & 0x1F) << 5;
        cmd[3] = 0; // EVPD = 0
        cmd[4] = buf.len() as u8;
        
        // No allocator in drivers: copy vendor/product fields directly.
        let mut len = 0usize;
        for chunk in [&self.vendor, &[b' '][..], &self.product] {
            let n = chunk.iter().position(|&b| b == 0).unwrap_or(chunk.len());
            let n = n.min(buf.len().saturating_sub(len));
            buf[len..len + n].copy_from_slice(&chunk[..n]);
            len += n;
            if len >= buf.len() {
                break;
            }
        }
        
        Ok(len)
    }
    
    /// Test if unit is ready
    pub fn test_ready(&mut self) -> Result<(), Error> {
        // Build TEST UNIT READY command
        let mut cmd = [0u8; 16];
        cmd[0] = ScsiOpCode::TestUnitReady as u8;
        
        // In real implementation, would send command and check status
        if self.ready {
            Ok(())
        } else {
            Err(Error::NoDev)
        }
    }
    
    /// Read sectors
    pub fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<usize, Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        // Check if device type supports reading
        match self.device_type {
            ScsiDeviceType::DirectAccess |
            ScsiDeviceType::Cdrom |
            ScsiDeviceType::Optical => {
                // Build READ (10) command
                let mut scsi_cmd = [0u8; 16];
                scsi_cmd[0] = ScsiOpCode::Read10 as u8;
                scsi_cmd[1] = (self.target.lun & 0x1F) << 5;
                
                let lba_bytes = (lba as u32).to_be_bytes();
                scsi_cmd[2..6].copy_from_slice(&lba_bytes);
                
                let sectors = (buf.len() / self.block_size as usize).min(u16::MAX as usize) as u16;
                let len_bytes = sectors.to_be_bytes();
                scsi_cmd[7..9].copy_from_slice(&len_bytes);
                
                // In real implementation, would send command to host
                // and read data into buffer
                let bytes_read = sectors as usize * self.block_size as usize;
                Ok(bytes_read.min(buf.len()))
            }
            _ => Err(Error::NoSys),
        }
    }
    
    /// Write sectors
    pub fn write(&mut self, lba: u64, buf: &[u8]) -> Result<usize, Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        if self.write_protected {
            return Err(Error::Perm);
        }
        
        // Check if device type supports writing
        match self.device_type {
            ScsiDeviceType::DirectAccess |
            ScsiDeviceType::WriteOnce |
            ScsiDeviceType::Optical => {
                // Build WRITE (10) command
                let mut scsi_cmd = [0u8; 16];
                scsi_cmd[0] = ScsiOpCode::Write10 as u8;
                scsi_cmd[1] = (self.target.lun & 0x1F) << 5;
                
                let lba_bytes = (lba as u32).to_be_bytes();
                scsi_cmd[2..6].copy_from_slice(&lba_bytes);
                
                let sectors = (buf.len() / self.block_size as usize).min(u16::MAX as usize) as u16;
                let len_bytes = sectors.to_be_bytes();
                scsi_cmd[7..9].copy_from_slice(&len_bytes);
                
                // In real implementation, would send command to host
                let bytes_written = sectors as usize * self.block_size as usize;
                Ok(bytes_written.min(buf.len()))
            }
            _ => Err(Error::NoSys),
        }
    }
    
    /// Read capacity
    pub fn read_capacity(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        // Build READ CAPACITY (10) command
        let mut cmd = [0u8; 16];
        cmd[0] = ScsiOpCode::ReadCapacity10 as u8;
        
        // Response format:
        // Bytes 0-3: Returned logical block address
        // Bytes 4-7: Block length in bytes
        if buf.len() >= 8 {
            let last_lba = if self.total_blocks > 0 {
                (self.total_blocks - 1) as u32
            } else {
                0
            };
            
            let mut response = [0u8; 8];
            response[0..4].copy_from_slice(&last_lba.to_be_bytes());
            response[4..8].copy_from_slice(&self.block_size.to_be_bytes());
            
            buf[..8].copy_from_slice(&response);
            Ok(8)
        } else {
            Err(Error::Fault)
        }
    }
    
    /// Synchronize cache (flush)
    pub fn sync(&mut self) -> Result<(), Error> {
        if !self.ready {
            return Err(Error::NoDev);
        }
        
        // Build SYNCHRONIZE CACHE command
        let mut cmd = [0u8; 16];
        cmd[0] = ScsiOpCode::StartStopUnit as u8; // Use START STOP for sync
        cmd[1] = (self.target.lun & 0x1F) << 5;
        cmd[2] = 0;
        cmd[3] = 0;
        cmd[4] = 0x02; // Immed bit + flush
        
        Ok(())
    }
    
    /// Request sense data
    pub fn request_sense(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        // Build REQUEST SENSE command
        let mut cmd = [0u8; 16];
        cmd[0] = ScsiOpCode::RequestSense as u8;
        cmd[1] = (self.target.lun & 0x1F) << 5;
        cmd[4] = buf.len() as u8;
        
        // Fill with sense data
        if buf.len() >= 18 {
            buf[0] = 0x70; // Current error
            buf[2] = 0x00; // No sense
            buf[7] = 10;  // Additional length
        }
        
        Ok(buf.len().min(18))
    }
}
