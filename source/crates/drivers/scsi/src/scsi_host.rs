//! SCSI Host Adapter Implementation
//!
//! This module implements the SCSI host adapter abstraction.

use crate::ScsiTargetId;
use common::error::Error;
use common::info;

/// SCSI host adapter
#[derive(Debug)]
pub struct ScsiHost {
    /// Host number
    host_num: u32,
    /// Maximum targets
    max_targets: u8,
    /// Maximum LUNs per target
    max_luns: u8,
    /// DMA alignment requirement
    dma_alignment: u32,
    /// Supports tagged queuing
    tagged_queuing: bool,
    /// Supports synchronous transfer
    sync_transfer: bool,
    /// Maximum transfer size
    max_transfer_size: usize,
}

impl ScsiHost {
    /// Create a new host adapter
    pub fn new() -> Self {
        Self {
            host_num: 0,
            max_targets: 7,
            max_luns: 8,
            dma_alignment: 4,
            tagged_queuing: true,
            sync_transfer: true,
            max_transfer_size: 128 * 1024,
        }
    }
    
    /// Probe for host adapter
    pub fn probe(&mut self) -> Result<(), Error> {
        // In real implementation:
        // 1. Scan PCI bus for SCSI controllers
        // 2. Allocate I/O region
        // 3. Initialize hardware
        // 4. Reset bus
        
        // For now, return error as we don't have actual hardware
        Err(Error::NoDev)
    }
    
    /// Initialize host adapter
    pub fn init(&mut self) -> Result<(), Error> {
        // Reset the SCSI bus
        self.reset_bus()?;
        
        // Enable interrupts
        self.enable_interrupts(true)?;
        
        Ok(())
    }
    
    /// Reset the SCSI bus
    pub fn reset_bus(&mut self) -> Result<(), Error> {
        // In real implementation, would:
        // 1. Send bus reset signal
        // 2. Wait for reset to complete
        // 3. Re-enumerate devices
        
        Ok(())
    }
    
    /// Enable or disable interrupts
    pub fn enable_interrupts(&mut self, _enable: bool) -> Result<(), Error> {
        // In real implementation, would configure interrupt enable bits
        Ok(())
    }
    
    /// Execute a SCSI command
    pub fn execute(&mut self, _target: ScsiTargetId, _cmd: &[u8],
                   _data_ptr: usize, _data_len: usize, 
                   _direction: u8) -> Result<usize, Error> {
        // In real implementation:
        // 1. Build DMA descriptors
        // 2. Set up command structure
        // 3. Start command
        // 4. Wait for completion
        // 5. Return status and data
        
        Err(Error::NoDev)
    }
    
    /// Abort current command
    pub fn abort(&mut self) -> Result<(), Error> {
        // In real implementation, would send abort message to target
        Ok(())
    }
    
    /// Reset target
    pub fn reset_target(&mut self, target: u8) -> Result<(), Error> {
        // In real implementation, would:
        // 1. Send bus reset or target reset message
        // 2. Wait for completion
        
        info!("scsi: resetting target {}", target);
        Ok(())
    }
    
    /// Get host number
    pub fn host_num(&self) -> u32 {
        self.host_num
    }
    
    /// Set host number
    pub fn set_host_num(&mut self, num: u32) {
        self.host_num = num;
    }
    
    /// Get maximum targets
    pub fn max_targets(&self) -> u8 {
        self.max_targets
    }
    
    /// Get maximum LUNs
    pub fn max_luns(&self) -> u8 {
        self.max_luns
    }
    
    /// Check if tagged queuing is supported
    pub fn has_tagged_queuing(&self) -> bool {
        self.tagged_queuing
    }
    
    /// Check if synchronous transfer is supported
    pub fn has_sync_transfer(&self) -> bool {
        self.sync_transfer
    }
    
    /// Get maximum transfer size
    pub fn max_transfer_size(&self) -> usize {
        self.max_transfer_size
    }
    
    /// Get DMA alignment requirement
    pub fn dma_alignment(&self) -> u32 {
        self.dma_alignment
    }
}

impl Default for ScsiHost {
    fn default() -> Self {
        Self::new()
    }
}

/// DMA descriptor for SCSI
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ScsiDmaDesc {
    /// Physical address
    pub addr: u64,
    /// Transfer length
    pub len: u32,
    /// Flags
    pub flags: u32,
}

impl ScsiDmaDesc {
    /// Create a new DMA descriptor
    pub fn new(addr: u64, len: u32) -> Self {
        Self {
            addr,
            len,
            flags: 0,
        }
    }
    
    /// Check if this is the last descriptor
    pub fn is_last(&self) -> bool {
        (self.flags & 0x01) != 0
    }
    
    /// Set last flag
    pub fn set_last(&mut self) {
        self.flags |= 0x01;
    }
}

/// Command information block
#[repr(C)]
#[derive(Debug, Clone)]
pub struct ScsiCdb {
    /// Command data
    pub data: [u8; 16],
}

impl ScsiCdb {
    /// Create a new CDB
    pub fn new() -> Self {
        Self { data: [0; 16] }
    }
    
    /// Set command bytes
    pub fn set(&mut self, cmd: &[u8]) {
        let len = cmd.len().min(16);
        self.data[..len].copy_from_slice(&cmd[..len]);
    }
    
    /// Get command length
    pub fn len(&self) -> usize {
        // SCSI CDB length based on operation code
        match self.data[0] {
            0x00..=0x1F => 6,   // 6-byte commands
            0x20..=0x5F => 10,  // 10-byte commands
            0x80..=0x9F => 16,  // 16-byte commands
            0xA0..=0xBF => 12,  // 12-byte commands
            _ => 6,
        }
    }
}
