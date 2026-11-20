//! SCSI Device Implementation
//!
//! This module implements the SCSI device abstraction.

use crate::scsi_cmd::ScsiDeviceType;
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
        
        let vendor_len = vendor.len().min(v.len());
        let product_len = product.len().min(p.len());
        v[..vendor_len].copy_from_slice(&vendor[..vendor_len]);
        p[..product_len].copy_from_slice(&product[..product_len]);
        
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

    pub fn revision(&self) -> &[u8] {
        &self.revision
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
        if self.ready {
            Ok(())
        } else {
            Err(Error::NoDev)
        }
    }
    
    /// Read sectors
    pub fn read(&mut self, _lba: u64, _buf: &mut [u8]) -> Result<usize, Error> {
        Err(Error::NoDev)
    }

    /// Write sectors
    pub fn write(&mut self, _lba: u64, _buf: &[u8]) -> Result<usize, Error> {
        Err(Error::NoDev)
    }

    /// Read capacity
    pub fn read_capacity(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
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
        
        Err(Error::NoDev)
    }

    /// Request sense data
    pub fn request_sense(&mut self, _buf: &mut [u8]) -> Result<usize, Error> {
        Err(Error::NoDev)
    }
}
