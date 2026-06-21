//! GDB Stub Implementation
//!
//! Low-level serial communication for KGDB.

use super::protocol::{GdbPacket, encode_hex, decode_hex};

/// GDB stub errors
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GdbStubError {
    /// No data available
    NoData,
    /// Invalid packet
    InvalidPacket,
    /// Checksum mismatch
    ChecksumMismatch,
    /// Communication timeout
    Timeout,
    /// Buffer overflow
    BufferOverflow,
}

/// Maximum packet size
const MAX_PACKET_SIZE: usize = 4096;

/// GDB stub state
pub struct GdbStub {
    /// Receive buffer
    rx_buffer: [u8; MAX_PACKET_SIZE],
    /// Receive buffer length
    rx_len: usize,
    /// Transmit buffer
    tx_buffer: [u8; MAX_PACKET_SIZE],
    /// Transmit buffer length
    tx_len: usize,
}

impl GdbStub {
    /// Create a new GDB stub
    pub fn new() -> Self {
        Self {
            rx_buffer: [0; MAX_PACKET_SIZE],
            rx_len: 0,
            tx_buffer: [0; MAX_PACKET_SIZE],
            tx_len: 0,
        }
    }

    /// Receive a character from serial
    fn recv_char(&mut self) -> Result<u8, GdbStubError> {
        // In actual implementation, this would read from serial port
        // For now, return NoData to indicate polling mode
        Err(GdbStubError::NoData)
    }

    /// Send a character to serial
    fn send_char(&mut self, byte: u8) -> Result<(), GdbStubError> {
        // In actual implementation, this would write to serial port
        // For now, just track the byte
        if self.tx_len < MAX_PACKET_SIZE {
            self.tx_buffer[self.tx_len] = byte;
            self.tx_len += 1;
            Ok(())
        } else {
            Err(GdbStubError::BufferOverflow)
        }
    }

    /// Calculate checksum of data
    fn calc_checksum(data: &[u8]) -> u8 {
        data.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
    }

    /// Receive a packet from the debugger
    pub fn recv_packet(&mut self) -> Result<GdbPacket, GdbStubError> {
        loop {
            // Wait for start character
            loop {
                match self.recv_char() {
                    Ok(b'$') => break,
                    Ok(_) => continue, // Skip until we find $
                    Err(GdbStubError::NoData) => return Err(GdbStubError::NoData),
                    Err(e) => return Err(e),
                }
            }

            // Receive data until #
            self.rx_len = 0;
            loop {
                match self.recv_char() {
                    Ok(b'#') => break,
                    Ok(b'$') => {
                        // New packet started, reset
                        self.rx_len = 0;
                        continue;
                    }
                    Ok(b'}') => {
                        // Escape sequence
                        match self.recv_char() {
                            Ok(c) => {
                                if self.rx_len < MAX_PACKET_SIZE - 1 {
                                    self.rx_buffer[self.rx_len] = c ^ 0x20;
                                    self.rx_len += 1;
                                }
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    Ok(byte) => {
                        if self.rx_len < MAX_PACKET_SIZE {
                            self.rx_buffer[self.rx_len] = byte;
                            self.rx_len += 1;
                        }
                    }
                    Err(e) => return Err(e),
                }
            }

            // Receive checksum
            let mut checksum_buf = [0u8; 2];
            match self.recv_char() {
                Ok(c) => checksum_buf[0] = c,
                Err(e) => return Err(e),
            }
            match self.recv_char() {
                Ok(c) => checksum_buf[1] = c,
                Err(e) => return Err(e),
            }

            // Parse checksum
            let received_checksum = match decode_hex(&checksum_buf) {
                Some(v) => v[0],
                None => return Err(GdbStubError::InvalidPacket),
            };

            // Verify checksum
            let calculated_checksum = Self::calc_checksum(&self.rx_buffer[..self.rx_len]);
            if received_checksum != calculated_checksum {
                // Send NAK
                self.send_char(b'-')?;
                continue; // Wait for retransmit
            }

            // Send ACK
            self.send_char(b'+')?;

            // Parse the packet
            let data = &self.rx_buffer[..self.rx_len];

            if data.is_empty() {
                return Ok(GdbPacket::Empty);
            }

            // Extract command byte and data
            let command = data[0];
            let packet_data = if data.len() > 1 { &data[1..] } else { &[] };

            return Ok(GdbPacket::Command {
                command,
                data: packet_data.to_vec(),
            });
        }
    }

    /// Send a packet to the debugger
    pub fn send_packet(&mut self, packet: &GdbPacket) -> Result<(), GdbStubError> {
        self.tx_len = 0;

        // Build the packet
        self.send_char(b'$')?;

        match packet {
            GdbPacket::Empty => {
                // Nothing to send
            }
            GdbPacket::Ok => {
                self.send_char(b'O')?;
                self.send_char(b'K')?;
            }
            GdbPacket::Error(e) => {
                self.send_char(b'E')?;
                self.send_char(*e)?;
            }
            GdbPacket::Response(data) => {
                // Encode as hex
                let encoded = encode_hex(data);
                for &byte in &encoded {
                    self.send_char(byte)?;
                }
            }
            GdbPacket::Command { .. } => {
                // Shouldn't send command packets
                return Err(GdbStubError::InvalidPacket);
            }
        }

        // Calculate and send checksum
        let checksum = Self::calc_checksum(&self.tx_buffer[1..self.tx_len]);
        self.send_char(b'#')?;
        self.send_char(encode_hex(&[checksum])[0])?;
        self.send_char(encode_hex(&[checksum])[1])?;

        // Wait for ACK
        loop {
            match self.recv_char() {
                Ok(b'+') => return Ok(()), // ACK received
                Ok(b'-') => return Err(GdbStubError::ChecksumMismatch), // NAK, need to resend
                Ok(_) => continue, // Skip unexpected characters
                Err(GdbStubError::NoData) => return Ok(()), // Timeout, assume ACK
                Err(e) => return Err(e),
            }
        }
    }
}

impl Default for GdbStub {
    fn default() -> Self {
        Self::new()
    }
}

/// Global GDB stub instance
static mut GDB_STUB: GdbStub = GdbStub::new();

/// Receive a packet (global wrapper)
pub fn recv_packet() -> Result<GdbPacket, GdbStubError> {
    unsafe { GDB_STUB.recv_packet() }
}

/// Send a packet (global wrapper)
pub fn send_packet(packet: &GdbPacket) -> Result<(), GdbStubError> {
    unsafe { GDB_STUB.send_packet(packet) }
}

/// Notify exception to debugger
pub fn notify_exception(regs: &super::arch::Registers) {
    use super::protocol::GdbPacket;

    // Send the exception signal
    let response = GdbPacket::Response(b"S05".to_vec()); // SIGTRAP
    let _ = send_packet(&response);
}
