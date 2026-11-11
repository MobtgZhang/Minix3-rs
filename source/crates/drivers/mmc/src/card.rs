//! MMC/SD Card Implementation
//!
//! This module implements the MMC/SD card abstraction.

use crate::CardType;
use crate::host::MmcHost;
use crate::mmc_cmd::{Cid, Csd, Ocr, R1Status, SdCmd, MmcCmd};
use common::error::Error;

/// MMC card state
#[derive(Debug)]
pub struct MmcCard {
    /// Card type
    card_type: CardType,
    /// Relative card address
    rca: u16,
    /// Card identification
    cid: Cid,
    /// Card specific data
    csd: Csd,
    /// Operation conditions register
    ocr: Ocr,
    /// Block size
    block_size: u32,
    /// Block count
    block_count: u64,
    /// Is initialized
    initialized: bool,
    /// Is selected
    selected: bool,
}

impl MmcCard {
    /// Create a new card
    pub fn new() -> Self {
        Self {
            card_type: CardType::None,
            rca: 0,
            cid: Cid::new(),
            csd: Csd::new(),
            ocr: Ocr::new(0),
            block_size: 512,
            block_count: 0,
            initialized: false,
            selected: false,
        }
    }
    
    /// Initialize the card
    pub fn init(host: &mut MmcHost) -> Option<Self> {
        let mut card = Self::new();
        
        // Send GO_IDLE_STATE
        if host.send_command(MmcCmd::GoIdle as u32, 0, 0).is_err() {
            return None;
        }
        
        // Try SD initialization first
        if let Some(card_type) = card.init_sd(host) {
            card.card_type = card_type;
            card.initialized = true;
            return Some(card);
        }
        
        // Try MMC initialization
        if let Some(card_type) = card.init_mmc(host) {
            card.card_type = card_type;
            card.initialized = true;
            return Some(card);
        }
        
        None
    }
    
    /// Initialize SD card
    fn init_sd(&mut self, host: &mut MmcHost) -> Option<CardType> {
        // Send SEND_IF_COND (CMD8) to check SD version support
        let arg = 0x000001AA; // VHS=2.7-3.6V, check pattern=0xAA
        if host.send_command(SdCmd::SendIfCond as u32, arg, 0).is_ok() {
            // SD v2+
            let response = host.get_response();
            if response & 0xFF == 0xAA {
                // Try ACMD41 with HCS bit
                for _ in 0..100 {
                    host.send_command(MmcCmd::AppCmd as u32, 0, 0).ok()?;
                    let arg = 0x40FF8000; // HCS=1, S18R=0, voltage window
                    host.send_command(41, arg, 0).ok()?;
                    
                    let ocr = host.get_response();
                    if ocr & 0x80000000 != 0 {
                        // Card is ready
                        self.ocr = Ocr::new(ocr);
                        
                        // Check CCS bit
                        if ocr & 0x40000000 != 0 {
                            self.card_type = CardType::Sdhc;
                        } else {
                            self.card_type = CardType::Sd;
                        }
                        
                        // Get CID
                        host.send_command(SdCmd::SendCID as u32, 0, 0).ok()?;
                        host.get_cid(&mut self.cid);
                        
                        // Get RCA
                        host.send_command(MmcCmd::SetRelAddr as u32, 0, 0).ok()?;
                        self.rca = (host.get_response() >> 16) as u16;
                        
                        // Select card
                        host.send_command(MmcCmd::SelectCard as u32, (self.rca as u32) << 16, 0).ok()?;
                        
                        // Get CSD
                        host.send_command(SdCmd::SendCSD as u32, (self.rca as u32) << 16, 0).ok()?;
                        host.get_csd(&mut self.csd);
                        
                        // Update block info
                        self.block_size = self.csd.block_size() as u32;
                        self.block_count = self.csd.capacity() / self.block_size as u64;
                        
                        return Some(self.card_type);
                    }
                    
                    // Wait a bit
                    host.wait_ms(10);
                }
            }
        }
        
        None
    }
    
    /// Initialize MMC card
    fn init_mmc(&mut self, host: &mut MmcHost) -> Option<CardType> {
        // Send GO_IDLE_STATE
        host.send_command(MmcCmd::GoIdle as u32, 0, 0).ok()?;
        
        for _ in 0..100 {
            host.send_command(MmcCmd::SendOpCond as u32, 0x00FF8000, 0).ok()?;
            
            let ocr = host.get_response();
            if ocr & 0x80000000 != 0 {
                self.ocr = Ocr::new(ocr);
                self.card_type = CardType::Mmc;
                
                // Get CID
                host.send_command(MmcCmd::AllSendCid as u32, 0, 0).ok()?;
                host.get_cid(&mut self.cid);
                
                // Set RCA
                self.rca = 0x0001;
                host.send_command(MmcCmd::SetRelAddr as u32, (self.rca as u32) << 16, 0).ok()?;
                
                // Select card
                host.send_command(MmcCmd::SelectCard as u32, (self.rca as u32) << 16, 0).ok()?;
                
                // Get CSD
                host.send_command(MmcCmd::SendCsd as u32, (self.rca as u32) << 16, 0).ok()?;
                host.get_csd(&mut self.csd);
                
                // Set block length
                host.send_command(MmcCmd::SetBlockLen as u32, 512, 0).ok()?;
                
                self.block_size = 512;
                self.block_count = self.csd.capacity() / self.block_size as u64;
                
                return Some(self.card_type);
            }
            
            host.wait_ms(10);
        }
        
        None
    }
    
    /// Get card type
    pub fn card_type(&self) -> CardType {
        self.card_type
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
    
    /// Get status
    pub fn get_status(&self) -> u32 {
        if self.selected {
            0x00000100
        } else {
            0x00000000
        }
    }
    
    /// Read blocks
    pub fn read(&mut self, host: &mut MmcHost, lba: u64, buf: &mut [u8]) -> Result<usize, Error> {
        if !self.initialized {
            return Err(Error::NoDev);
        }
        
        let blocks = (buf.len() / self.block_size as usize) as u32;
        let cmd = if blocks > 1 {
            MmcCmd::ReadMultiple as u32
        } else {
            MmcCmd::ReadSingle as u32
        };
        
        let arg = if self.card_type == CardType::Sdhc || self.card_type == CardType::Sdxc {
            lba
        } else {
            lba * (self.block_size as u64)
        };
        
        host.send_command(cmd, arg as u32, 0)?;
        
        // In real implementation, would receive data via host
        let bytes_read = blocks as usize * self.block_size as usize;
        Ok(bytes_read.min(buf.len()))
    }
    
    /// Write blocks
    pub fn write(&mut self, host: &mut MmcHost, lba: u64, buf: &[u8]) -> Result<usize, Error> {
        if !self.initialized {
            return Err(Error::NoDev);
        }
        
        let blocks = (buf.len() / self.block_size as usize) as u32;
        let cmd = if blocks > 1 {
            MmcCmd::WriteMultiple as u32
        } else {
            MmcCmd::WriteSingle as u32
        };
        
        let arg = if self.card_type == CardType::Sdhc || self.card_type == CardType::Sdxc {
            lba
        } else {
            lba * (self.block_size as u64)
        };
        
        host.send_command(cmd, arg as u32, 0)?;
        
        let bytes_written = blocks as usize * self.block_size as usize;
        Ok(bytes_written.min(buf.len()))
    }
    
    /// Erase blocks
    pub fn erase(&mut self, host: &mut MmcHost, start: u64, end: u64) -> Result<(), Error> {
        if !self.initialized {
            return Err(Error::NoDev);
        }
        
        let arg = if self.card_type == CardType::Sdhc || self.card_type == CardType::Sdxc {
            start
        } else {
            start * (self.block_size as u64)
        };
        
        host.send_command(MmcCmd::EraseBlockStart as u32, arg as u32, 0)?;
        
        let arg = if self.card_type == CardType::Sdhc || self.card_type == CardType::Sdxc {
            end
        } else {
            end * (self.block_size as u64)
        };
        
        host.send_command(MmcCmd::EraseBlockEnd as u32, arg as u32, 0)?;
        
        host.send_command(MmcCmd::Erase as u32, 0, 0)?;
        
        Ok(())
    }
    
    /// Set bus width
    pub fn set_bus_width(&mut self, host: &mut MmcHost, width: u8) -> Result<(), Error> {
        if !self.initialized {
            return Err(Error::NoDev);
        }
        
        match self.card_type {
            CardType::Sd | CardType::Sdhc | CardType::Sdxc => {
                // ACMD6
                host.send_command(MmcCmd::AppCmd as u32, (self.rca as u32) << 16, 0)?;
                let arg = if width >= 4 { 2 } else { 0 };
                host.send_command(6, arg, 0)?;
            }
            CardType::Mmc => {
                let arg = (width & 0x3) << 1;
                host.send_command(6, 0x03B70100 | (arg as u32), 0)?;
            }
            _ => return Err(Error::NoSys),
        }
        
        Ok(())
    }
}

impl Default for MmcCard {
    fn default() -> Self {
        Self::new()
    }
}
