//! Bulk-Only Transport (BOT) Protocol Implementation
//!
//! This module implements the USB Mass Storage Class Bulk-Only Transport
//! protocol, which is the most common protocol for USB flash drives.

use crate::scsi_translator::{BotCbw, BotCsw};
use common::error::Error;

pub trait BulkIo {
    fn bulk_out(&mut self, endpoint: u8, bytes: &[u8]) -> Result<usize, Error>;
    fn bulk_in(&mut self, endpoint: u8, bytes: &mut [u8]) -> Result<usize, Error>;
}

#[derive(Debug)]
pub struct BulkOnlyTransport {
    bulk_in: u8,
    bulk_out: u8,
    tag: u32,
}

impl BulkOnlyTransport {
    pub fn new(bulk_in: u8, bulk_out: u8) -> Self {
        Self {
            bulk_in,
            bulk_out,
            tag: 0,
        }
    }

    pub fn command(
        &mut self,
        io: &mut impl BulkIo,
        cbw: &mut BotCbw,
        data: &mut [u8],
    ) -> Result<BotCsw, Error> {
        if !cbw.check_signature()
            || cbw.lun > 15
            || !(1..=16).contains(&cbw.cbwcb_len)
            || !matches!(cbw.flags, 0 | 0x80)
            || data.len() != cbw.data_len as usize
        {
            return Err(Error::Inval);
        }
        self.tag = self.tag.wrapping_add(1);
        cbw.tag = self.tag;
        let mut packet = [0u8; 31];
        packet[..4].copy_from_slice(&cbw.signature);
        packet[4..8].copy_from_slice(&cbw.tag.to_le_bytes());
        packet[8..12].copy_from_slice(&cbw.data_len.to_le_bytes());
        packet[12] = cbw.flags;
        packet[13] = cbw.lun;
        packet[14] = cbw.cbwcb_len;
        let command_end = 15 + usize::from(cbw.cbwcb_len);
        packet[15..command_end].copy_from_slice(&cbw.cbwcb[..usize::from(cbw.cbwcb_len)]);
        if io.bulk_out(self.bulk_out, &packet)? != packet.len() {
            return Err(Error::Io);
        }

        let transferred = if data.is_empty() {
            0
        } else if cbw.flags == 0x80 {
            io.bulk_in(self.bulk_in, data)?
        } else {
            io.bulk_out(self.bulk_out, data)?
        };
        let mut status = [0u8; 13];
        if io.bulk_in(self.bulk_in, &mut status)? != status.len() {
            return Err(Error::Io);
        }
        let csw = BotCsw {
            signature: [status[0], status[1], status[2], status[3]],
            tag: u32::from_le_bytes([status[4], status[5], status[6], status[7]]),
            data_residue: u32::from_le_bytes([status[8], status[9], status[10], status[11]]),
            status: status[12],
        };
        if !csw.check_signature()
            || csw.tag != cbw.tag
            || csw.data_residue > cbw.data_len
            || csw.status > 2
            || transferred > data.len()
            || (cbw.flags == 0x80 && transferred < (cbw.data_len - csw.data_residue) as usize)
        {
            return Err(Error::Io);
        }
        Ok(csw)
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
