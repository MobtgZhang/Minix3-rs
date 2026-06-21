//! Bulk-Only Transport (BOT) Protocol Implementation
//!
//! This module implements the USB Mass Storage Class Bulk-Only Transport
//! protocol, which is the most common protocol for USB flash drives.

use crate::scsi_translator::{BotCbw, BotCsw, BotCswStatus};
use common::error::Error;

/// BOT state
#[derive(Debug)]
pub struct BulkOnlyTransport {
    /// Bulk IN endpoint address
    bulk_in: u8,
    /// Bulk OUT endpoint address
    bulk_out: u8,
    /// Current tag for CBW/CSW matching
    current_tag: u32,
    /// Maximum sector size
    max_sector_size: usize,
}

impl BulkOnlyTransport {
    /// Create a new BOT transport
    pub fn new(bulk_in: u8, bulk_out: u8) -> Self {
        Self {
            bulk_in,
            bulk_out,
            current_tag: 0,
            max_sector_size: 512,
        }
    }
    
    /// Set maximum sector size
    pub fn set_max_sector_size(&mut self, size: usize) {
        self.max_sector_size = size;
    }
    
    /// Get next tag
    fn next_tag(&mut self) -> u32 {
        self.current_tag += 1;
        self.current_tag
    }
    
    /// Reset recovery
    pub fn reset_recovery(&mut self) {
        // In real implementation:
        // 1. Send Bulk-Only Mass Storage Reset
        // 2. Clear HALT on bulk endpoints
        // 3. Reset tag counter
        self.current_tag = 0;
    }
    
    /// Clear stall (error recovery)
    pub fn clear_stall(&mut self, ep: u8) -> Result<(), Error> {
        // In real implementation:
        // 1. Send CLEAR_FEATURE (ENDPOINT_HALT) request
        // 2. Reset data toggle
        
        if ep == self.bulk_in || ep == self.bulk_out {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
    
    /// Send a BOT command and receive response
    pub fn command(&mut self, cbw: &mut BotCbw, 
                   data_buf: Option<&mut [u8]>) -> Result<BotCsw, Error> {
        // Send CBW
        self.send_cbw(cbw)?;
        
        // If there's data, send or receive it
        if let Some(buf) = data_buf {
            if cbw.flags & 0x80 != 0 {
                // Device to host - receive data
                self.recv_data(buf)?;
            } else {
                // Host to device - send data
                self.send_data(buf)?;
            }
        }
        
        // Receive CSW
        self.recv_csw()
    }
    
    /// Send CBW (Command Block Wrapper)
    fn send_cbw(&mut self, cbw: &BotCbw) -> Result<(), Error> {
        // In real implementation:
        // 1. Ensure bulk OUT endpoint is not stalled
        // 2. Send 31-byte CBW via bulk OUT transfer
        
        // For now, just return success
        Ok(())
    }
    
    /// Receive CSW (Command Status Wrapper)
    fn recv_csw(&mut self) -> Result<BotCsw, Error> {
        let mut csw = BotCsw::new();
        
        // In real implementation:
        // 1. Receive 13-byte CSW via bulk IN transfer
        // 2. Validate signature
        // 3. Validate tag matches CBW
        
        // For now, just return default CSW
        Ok(csw)
    }
    
    /// Send data to device
    fn send_data(&mut self, buf: &[u8]) -> Result<(), Error> {
        // In real implementation:
        // 1. Send data via bulk OUT transfer
        // 2. Handle short transfers
        
        let _ = buf;
        Ok(())
    }
    
    /// Receive data from device
    fn recv_data(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        // In real implementation:
        // 1. Receive data via bulk IN transfer
        // 2. Return bytes received
        
        Ok(0)
    }
    
    /// Get bulk IN endpoint
    pub fn bulk_in(&self) -> u8 {
        self.bulk_in
    }
    
    /// Get bulk OUT endpoint
    pub fn bulk_out(&self) -> u8 {
        self.bulk_out
    }
}

impl Default for BulkOnlyTransport {
    fn default() -> Self {
        Self::new(0x81, 0x02)
    }
}

/// BOT command timeout in milliseconds
pub const BOT_TIMEOUT_MS: u32 = 5000;

/// BOT maximum retries
pub const BOT_MAX_RETRIES: u32 = 3;

/// BOT max packet sizes (for different USB speeds)
pub const BOT_FULL_SPEED_MAX_PACKET: usize = 64;
pub const BOT_HIGH_SPEED_MAX_PACKET: usize = 512;
pub const BOT_SUPER_SPEED_MAX_PACKET: usize = 1024;

/// BOT signatures
pub const BOT_CBW_SIGNATURE: u32 = 0x43425355; // 'USBC'
pub const BOT_CSW_SIGNATURE: u32 = 0x53425355; // 'USBS'

/// BOT request codes
#[derive(Debug, Clone, Copy)]
pub enum BotRequest {
    /// Reset BOT
    Reset = 0xFF,
    /// Get max LUN
    GetMaxLun = 0xFE,
}

impl BotRequest {
    pub fn to_u8(&self) -> u8 {
        *self as u8
    }
}
