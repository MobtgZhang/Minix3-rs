//! PTY (Pseudo-terminal) Core Implementation
//!
//! This module implements the core PTY functionality including:
//! - Circular buffers for master-to-slave and slave-to-master communication
//! - PTY state management
//! - Window size tracking
//! - Signal generation for special characters

/// Maximum number of PTYs
pub const MAX_PTYS: usize = 16;

/// Default PTY buffer size
const PTY_BUFFER_SIZE: usize = 4096;

/// PTY buffer for one direction of communication
#[derive(Debug)]
struct PtyBuffer {
    /// Circular buffer
    data: [u8; PTY_BUFFER_SIZE],
    /// Head index (write position)
    head: usize,
    /// Tail index (read position)
    tail: usize,
    /// Number of bytes in buffer
    count: usize,
    /// Buffer overflow flag
    overflow: bool,
}

impl PtyBuffer {
    /// Create a new empty buffer
    pub const fn new() -> Self {
        Self {
            data: [0u8; PTY_BUFFER_SIZE],
            head: 0,
            tail: 0,
            count: 0,
            overflow: false,
        }
    }

    /// Check if buffer is empty
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Check if buffer is full
    pub fn is_full(&self) -> bool {
        self.count >= PTY_BUFFER_SIZE
    }

    /// Get number of bytes available
    pub fn len(&self) -> usize {
        self.count
    }

    /// Write data to buffer
    pub fn write(&mut self, data: &[u8]) -> usize {
        let mut written = 0;
        for &byte in data {
            if self.count < PTY_BUFFER_SIZE {
                self.data[self.head] = byte;
                self.head = (self.head + 1) % PTY_BUFFER_SIZE;
                self.count += 1;
                written += 1;
            } else {
                self.overflow = true;
                break;
            }
        }
        written
    }

    /// Read data from buffer
    pub fn read(&mut self, buf: &mut [u8]) -> usize {
        let mut read = 0;
        let to_read = self.count.min(buf.len());
        
        for i in 0..to_read {
            buf[i] = self.data[self.tail];
            self.tail = (self.tail + 1) % PTY_BUFFER_SIZE;
            self.count -= 1;
            read += 1;
        }
        
        read
    }

    /// Clear the buffer
    pub fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.count = 0;
        self.overflow = false;
    }

    /// Check if there was overflow
    pub fn had_overflow(&self) -> bool {
        self.overflow
    }

    /// Reset overflow flag
    pub fn clear_overflow(&mut self) {
        self.overflow = false;
    }
}

/// PTY state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PtyType {
    /// PTY not allocated
    None,
    /// PTY allocated but not in use
    Allocated,
    /// PTY in use
    InUse,
}

/// Pseudo-terminal structure
#[derive(Debug)]
pub struct Pty {
    /// PTY index
    index: usize,
    /// PTY type
    pty_type: PtyType,
    /// Master-to-slave buffer (data from master process to slave)
    master_to_slave: PtyBuffer,
    /// Slave-to-master buffer (data from slave process to master)
    slave_to_master: PtyBuffer,
    /// Window rows
    rows: u16,
    /// Window columns
    cols: u16,
    /// PTY flags
    flags: PtyFlags,
}

/// PTY flags
#[derive(Debug, Clone, Copy)]
pub struct PtyFlags {
    /// Echo enabled
    pub echo: bool,
    /// Canonical mode (line editing)
    pub canonical: bool,
    /// Signal generation enabled
    pub signals: bool,
    /// Flow control enabled
    pub flow_control: bool,
    /// Raw mode
    pub raw: bool,
    /// Carriage return mapping
    pub crlf: bool,
}

impl PtyFlags {
    pub const fn default() -> Self {
        Self {
            echo: true,
            canonical: true,
            signals: true,
            flow_control: true,
            raw: false,
            crlf: false,
        }
    }
}

impl Pty {
    /// Create a new PTY
    pub fn new(index: usize) -> Self {
        Self {
            index,
            pty_type: PtyType::None,
            master_to_slave: PtyBuffer::new(),
            slave_to_master: PtyBuffer::new(),
            rows: 24,
            cols: 80,
            flags: PtyFlags::default(),
        }
    }

    /// Check if PTY is allocated
    pub fn is_allocated(&self) -> bool {
        self.pty_type != PtyType::None
    }

    /// Allocate the PTY
    pub fn allocate(&mut self) {
        self.pty_type = PtyType::Allocated;
        self.master_to_slave.clear();
        self.slave_to_master.clear();
        self.flags = PtyFlags::default();
    }

    /// Mark PTY as in use
    pub fn mark_in_use(&mut self) {
        if self.pty_type == PtyType::Allocated {
            self.pty_type = PtyType::InUse;
        }
    }

    /// Release the PTY
    pub fn release(&mut self) {
        self.pty_type = PtyType::None;
        self.master_to_slave.clear();
        self.slave_to_master.clear();
    }

    /// Get PTY type
    pub fn pty_type(&self) -> PtyType {
        self.pty_type
    }

    /// Write data from master to slave buffer
    pub fn write_to_slave(&mut self, data: &[u8]) -> usize {
        if self.pty_type == PtyType::None {
            return 0;
        }
        self.master_to_slave.write(data)
    }

    /// Read data from master to slave buffer
    pub fn read_from_slave(&mut self, buf: &mut [u8]) -> usize {
        if self.pty_type == PtyType::None {
            return 0;
        }
        self.slave_to_master.read(buf)
    }

    /// Write data from slave to master buffer
    pub fn write_to_master(&mut self, data: &[u8]) -> usize {
        if self.pty_type == PtyType::None {
            return 0;
        }
        self.slave_to_master.write(data)
    }

    /// Read data from slave to master buffer
    pub fn read_from_master(&mut self, buf: &mut [u8]) -> usize {
        if self.pty_type == PtyType::None {
            return 0;
        }
        self.master_to_slave.read(buf)
    }

    /// Get bytes available from master (to be read by master)
    pub fn master_available(&self) -> usize {
        self.slave_to_master.len()
    }

    /// Get bytes available from slave (to be read by slave)
    pub fn slave_available(&self) -> usize {
        self.master_to_slave.len()
    }

    /// Set window size
    pub fn set_window_size(&mut self, rows: u16, cols: u16) {
        self.rows = rows;
        self.cols = cols;
    }

    /// Get window size
    pub fn window_size(&self) -> (u16, u16) {
        (self.rows, self.cols)
    }

    /// Set flags
    pub fn set_flags(&mut self, flags: PtyFlags) {
        self.flags = flags;
    }

    /// Get flags
    pub fn flags(&self) -> PtyFlags {
        self.flags
    }

    /// Enable raw mode
    pub fn set_raw_mode(&mut self) {
        self.flags.canonical = false;
        self.flags.echo = false;
        self.flags.signals = true;
        self.flags.raw = true;
    }

    /// Reset to cooked mode
    pub fn set_cooked_mode(&mut self) {
        self.flags.canonical = true;
        self.flags.echo = true;
        self.flags.signals = true;
        self.flags.raw = false;
    }

    /// Check for overflow condition
    pub fn has_overflow(&self) -> bool {
        self.master_to_slave.had_overflow() || self.slave_to_master.had_overflow()
    }

    /// Clear overflow flags
    pub fn clear_overflow(&mut self) {
        self.master_to_slave.clear_overflow();
        self.slave_to_master.clear_overflow();
    }
}

/// Special characters that generate signals
#[derive(Debug, Clone, Copy)]
pub enum SpecialChar {
    /// INTR (Interrupt) - typically Ctrl+C
    Intr = 0x03,
    /// QUIT - typically Ctrl+\
    Quit = 0x1C,
    /// ERASE (Backspace)
    Erase = 0x7F,
    /// KILL (Kill line) - typically Ctrl+U
    Kill = 0x15,
    /// EOF (End of file) - typically Ctrl+D
    Eof = 0x04,
    /// EOL (End of line)
    Eol = 0x00,
    /// SUSP (Suspend) - typically Ctrl+Z
    Susp = 0x1A,
    /// START - typically Ctrl+Q
    Start = 0x11,
    /// STOP - typically Ctrl+S
    Stop = 0x13,
    /// NL (Newline)
    Nl = 0x0A,
    /// CR (Carriage return)
    Cr = 0x0D,
}

impl SpecialChar {
    /// Check if a byte matches a special character
    pub fn from_byte(b: u8) -> Option<SpecialChar> {
        match b {
            0x03 => Some(SpecialChar::Intr),
            0x1C => Some(SpecialChar::Quit),
            0x7F => Some(SpecialChar::Erase),
            0x15 => Some(SpecialChar::Kill),
            0x04 => Some(SpecialChar::Eof),
            0x0A => Some(SpecialChar::Nl),
            0x0D => Some(SpecialChar::Cr),
            0x1A => Some(SpecialChar::Susp),
            0x11 => Some(SpecialChar::Start),
            0x13 => Some(SpecialChar::Stop),
            _ => None,
        }
    }
}

/// PTY line discipline for character processing
pub struct PtyLineDiscipline {
    /// Input buffer
    input: PtyBuffer,
    /// Output buffer
    output: PtyBuffer,
    /// Echo buffer
    echo: PtyBuffer,
    /// Current position in line
    line_pos: usize,
    /// Line buffer for canonical mode
    line_buffer: [u8; 256],
    /// Line length
    line_length: usize,
}

impl PtyLineDiscipline {
    /// Create a new line discipline
    pub fn new() -> Self {
        Self {
            input: PtyBuffer::new(),
            output: PtyBuffer::new(),
            echo: PtyBuffer::new(),
            line_pos: 0,
            line_buffer: [0u8; 256],
            line_length: 0,
        }
    }

    /// Process input character
    pub fn process_input(&mut self, byte: u8, flags: &PtyFlags) -> Option<SpecialChar> {
        // Check for special characters
        if flags.signals {
            if let Some(special) = SpecialChar::from_byte(byte) {
                match special {
                    SpecialChar::Intr => return Some(SpecialChar::Intr),
                    SpecialChar::Quit => return Some(SpecialChar::Quit),
                    SpecialChar::Eof => return Some(SpecialChar::Eof),
                    SpecialChar::Susp => return Some(SpecialChar::Susp),
                    SpecialChar::Start => return Some(SpecialChar::Start),
                    SpecialChar::Stop => return Some(SpecialChar::Stop),
                    _ => {}
                }
            }
        }

        // Handle canonical mode (line editing)
        if flags.canonical {
            match byte {
                0x7F | 0x08 => {
                    // Backspace/Delete - erase character
                    if self.line_length > 0 {
                        self.line_length -= 1;
                        if flags.echo {
                            self.echo.write(b"\x08 \x08");
                        }
                    }
                }
                0x15 => {
                    // Ctrl+U - kill entire line
                    if flags.echo {
                        // Echo ^U and newline
                        self.echo.write(b"^U\r\n");
                    }
                    self.line_length = 0;
                }
                0x0D | 0x0A => {
                    // CR/LF - end of line
                    self.line_buffer[self.line_length] = b'\n';
                    self.line_length += 1;
                    if flags.echo {
                        self.echo.write(b"\r\n");
                    }
                }
                _ => {
                    if byte >= 0x20 && byte < 0x7F {
                        if self.line_length < 255 {
                            self.line_buffer[self.line_length] = byte;
                            self.line_length += 1;
                            if flags.echo {
                                self.echo.write(&[byte]);
                            }
                        }
                    }
                }
            }
        } else {
            // Raw mode - pass through
            self.output.write(&[byte]);
            if flags.echo {
                self.echo.write(&[byte]);
            }
        }

        None
    }

    /// Check if line is complete (for canonical mode)
    pub fn is_line_complete(&self) -> bool {
        // Line is complete if it ends with newline
        self.line_length > 0 && self.line_buffer[self.line_length - 1] == b'\n'
    }

    /// Read completed line
    pub fn read_line(&mut self, buf: &mut [u8]) -> usize {
        let len = self.line_length.min(buf.len());
        buf[..len].copy_from_slice(&self.line_buffer[..len]);
        self.line_length = 0;
        len
    }

    /// Get echo buffer
    pub fn get_echo(&mut self, buf: &mut [u8]) -> usize {
        self.echo.read(buf)
    }

    /// Get processed output
    pub fn get_output(&mut self, buf: &mut [u8]) -> usize {
        self.output.read(buf)
    }

    /// Flush buffers
    pub fn flush(&mut self) {
        self.input.clear();
        self.output.clear();
        self.echo.clear();
        self.line_length = 0;
    }
}
