//! Serial communication helpers for VM testing
//!
//! Provides serial port communication utilities for interacting
//! with the kernel during VM-based testing.

use crate::{VmError, VmResult};

/// Serial port configuration
#[derive(Debug, Clone, Copy)]
pub struct SerialConfig {
    /// Base I/O port address
    pub port: u16,
    /// Baud rate
    pub baud_rate: u32,
    /// Data bits (5, 6, 7, or 8)
    pub data_bits: u8,
    /// Stop bits (1 or 2)
    pub stop_bits: u8,
    /// Parity (0: none, 1: odd, 2: even)
    pub parity: u8,
}

impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            port: 0x3F8, // COM1
            baud_rate: 115200,
            data_bits: 8,
            stop_bits: 1,
            parity: 0,
        }
    }
}

/// Serial port register offsets (I/O ports)
mod regs {
    /// Data register (read/write)
    pub const DATA: u16 = 0;
    /// Interrupt enable register
    pub const INT_EN: u16 = 1;
    /// FIFO control register
    pub const FIFO_CTRL: u16 = 2;
    /// Line control register
    pub const LINE_CTRL: u16 = 3;
    /// Modem control register
    pub const MODEM_CTRL: u16 = 4;
    /// Line status register
    pub const LINE_STATUS: u16 = 5;
    /// Modem status register
    pub const MODEM_STATUS: u16 = 6;
}

/// Line status register bits
mod lsr {
    /// Data ready
    pub const DR: u8 = 1 << 0;
    /// Overrun error
    pub const OE: u8 = 1 << 1;
    /// Parity error
    pub const PE: u8 = 1 << 2;
    /// Framing error
    pub const FE: u8 = 1 << 3;
    /// Break interrupt
    pub const BI: u8 = 1 << 4;
    /// Transmitter holding register empty
    pub const THRE: u8 = 1 << 5;
    /// Transmitter empty
    pub const TEMT: u8 = 1 << 6;
}

/// Line control register bits
mod lcr {
    /// Word length select bits
    pub const WORD_LEN: u8 = 0b11;
    /// Stop bit select (0: 1 stop bit, 1: 2 stop bits)
    pub const STOP: u8 = 1 << 2;
    /// Parity select bits
    pub const PARITY: u8 = 0b111 << 3;
    /// Break control
    pub const BREAK: u8 = 1 << 6;
    /// Divisor latch access bit
    pub const DLAB: u8 = 1 << 7;
}

/// Serial port writer for kernel output
pub struct SerialWriter {
    port: u16,
}

impl SerialWriter {
    /// Create a new serial writer
    pub fn new(port: u16) -> Self {
        Self { port }
    }

    /// Initialize the serial port
    pub fn init(&mut self, config: SerialConfig) {
        // Disable interrupts
        self.outb(regs::INT_EN, 0x00);

        // Set DLAB to access divisor latch
        self.outb(regs::LINE_CTRL, lcr::DLAB);

        // Set baud rate divisor
        let divisor = 115200 / config.baud_rate;
        self.outb(regs::DATA, (divisor & 0xFF) as u8);
        self.outb(regs::INT_EN, ((divisor >> 8) & 0xFF) as u8);

        // Set line control: 8N1
        let word_len = match config.data_bits {
            5 => 0,
            6 => 1,
            7 => 2,
            _ => 3, // 8 bits
        };
        let stop = if config.stop_bits == 2 { lcr::STOP } else { 0 };
        let parity_val = match config.parity {
            1 => 0b001,  // Odd
            2 => 0b011,  // Even
            _ => 0,      // None
        };
        self.outb(
            regs::LINE_CTRL,
            word_len | stop | parity_val,
        );

        // Enable FIFO, clear receive and transmit FIFOs
        self.outb(regs::FIFO_CTRL, 0xC7);

        // Set modem control: loopback mode, OUT1, OUT2, RTS, DTR
        self.outb(regs::MODEM_CTRL, 0x0B);

        // Enable interrupts
        self.outb(regs::INT_EN, 0x01);
    }

    /// Write a byte to the serial port
    pub fn write_byte(&mut self, byte: u8) {
        // Wait for transmit holding register to be empty
        while (self.inb(regs::LINE_STATUS) & lsr::THRE) == 0 {}
        self.outb(regs::DATA, byte);
    }

    /// Write a string to the serial port
    pub fn write_str(&mut self, s: &str) {
        for byte in s.bytes() {
            self.write_byte(byte);
        }
    }

    /// Read a byte from the serial port (if available)
    pub fn read_byte(&mut self) -> Option<u8> {
        if (self.inb(regs::LINE_STATUS) & lsr::DR) != 0 {
            Some(self.inb(regs::DATA))
        } else {
            None
        }
    }

    /// Read all available bytes from the serial port
    pub fn read_all(&mut self) -> Vec<u8> {
        let mut buf = Vec::new();
        while let Some(byte) = self.read_byte() {
            buf.push(byte);
        }
        buf
    }

    /// Read until a terminator is found or timeout
    pub fn read_until(&mut self, terminator: u8, max_len: usize) -> Vec<u8> {
        let mut buf = Vec::with_capacity(max_len);
        for _ in 0..max_len {
            if let Some(byte) = self.read_byte() {
                buf.push(byte);
                if byte == terminator {
                    break;
                }
            }
        }
        buf
    }

    /// Output a byte to an I/O port (x86 specific)
    #[inline]
    fn outb(&mut self, port: u16, value: u8) {
        unsafe {
            core::arch::asm!("outb %al, %dx", in("al") value, in("dx") port);
        }
    }

    /// Input a byte from an I/O port (x86 specific)
    #[inline]
    fn inb(&mut self, port: u16) -> u8 {
        let value: u8;
        unsafe {
            core::arch::asm!("inb %dx, %al", in("dx") port, out("al") value);
        }
        value
    }
}

impl core::fmt::Write for SerialWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.write_str(s);
        Ok(())
    }
}

/// Serial port reader helper
pub struct SerialReader {
    port: u16,
}

impl SerialReader {
    /// Create a new serial reader
    pub fn new(port: u16) -> Self {
        Self { port }
    }

    /// Check if data is available
    pub fn data_ready(&mut self) -> bool {
        (self.inb(regs::LINE_STATUS) & lsr::DR) != 0
    }

    /// Read a byte (blocking)
    pub fn read(&mut self) -> u8 {
        while !self.data_ready() {}
        self.inb(regs::DATA)
    }

    /// Read a byte with timeout (in iterations)
    pub fn read_with_timeout(&mut self, max_iterations: usize) -> VmResult<u8> {
        for _ in 0..max_iterations {
            if let Some(byte) = self.try_read() {
                return Ok(byte);
            }
        }
        Err(VmError::Timeout)
    }

    /// Try to read a byte without blocking
    pub fn try_read(&mut self) -> Option<u8> {
        if self.data_ready() {
            Some(self.inb(regs::DATA))
        } else {
            None
        }
    }

    #[inline]
    fn inb(&mut self, port: u16) -> u8 {
        let value: u8;
        unsafe {
            core::arch::asm!("inb %dx, %al", in("dx") port, out("al") value);
        }
        value
    }
}
