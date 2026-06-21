//! PTY Slave Device Implementation
//!
//! The slave side of a pseudo-terminal appears as a terminal device
//! to the application. It provides the line discipline and terminal
//! control interface that applications expect from a real terminal.

use super::pty::{Pty, PtyType, PtyLineDiscipline, PtyFlags};

/// PTY slave state
#[derive(Debug)]
pub struct PtySlave {
    /// Associated PTY index
    pty_index: usize,
    /// Line discipline for slave side
    line_discipline: PtyLineDiscipline,
    /// Slave open flag
    is_open: bool,
    /// Controlling terminal flag
    is_controlling: bool,
    /// Session ID
    session_id: u32,
    /// Process group ID
    process_group: u32,
}

impl PtySlave {
    /// Create a new PTY slave
    pub fn new(pty_index: usize) -> Self {
        Self {
            pty_index,
            line_discipline: PtyLineDiscipline::new(),
            is_open: false,
            is_controlling: false,
            session_id: 0,
            process_group: 0,
        }
    }

    /// Open the slave side
    pub fn open(&mut self) -> bool {
        if self.is_open {
            return false;
        }
        self.is_open = true;
        true
    }

    /// Close the slave side
    pub fn close(&mut self) {
        self.is_open = false;
        self.is_controlling = false;
        self.line_discipline.flush();
    }

    /// Check if slave is open
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Get associated PTY index
    pub fn pty_index(&self) -> usize {
        self.pty_index
    }

    /// Check if this is the controlling terminal
    pub fn is_controlling(&self) -> bool {
        self.is_controlling
    }

    /// Set controlling terminal status
    pub fn set_controlling(&mut self, is_ctrl: bool) {
        self.is_controlling = is_ctrl;
    }

    /// Get session ID
    pub fn session_id(&self) -> u32 {
        self.session_id
    }

    /// Set session ID
    pub fn set_session_id(&mut self, sid: u32) {
        self.session_id = sid;
    }

    /// Get process group ID
    pub fn process_group(&self) -> u32 {
        self.process_group
    }

    /// Set process group ID
    pub fn set_process_group(&mut self, pgrp: u32) {
        self.process_group = pgrp;
    }

    /// Write to slave (data goes to master)
    /// Returns the number of bytes written, or 0 on error
    pub fn write(&mut self, data: &[u8], pty: &mut Pty) -> usize {
        if !self.is_open || pty.pty_type() == PtyType::None {
            return 0;
        }

        // Process input through line discipline
        let mut signal = None;
        for &byte in data {
            if let Some(s) = self.line_discipline.process_input(byte, &pty.flags()) {
                signal = Some(s);
            }
        }

        // Write to master buffer
        let written = pty.write_to_master(data);

        // Handle echo
        if pty.flags().echo {
            let mut echo_buf = [0u8; 256];
            let _echo_len = self.line_discipline.get_echo(&mut echo_buf);
        }

        written
    }

    /// Read from slave (data from master)
    /// Returns the number of bytes read, or 0 if no data
    pub fn read(&mut self, buf: &mut [u8], pty: &mut Pty) -> usize {
        if !self.is_open || pty.pty_type() == PtyType::None {
            return 0;
        }

        // Check if we have complete line (canonical mode)
        if pty.flags().canonical && self.line_discipline.is_line_complete() {
            return self.line_discipline.read_line(buf);
        }

        // Read raw data from master-to-slave buffer
        let count = pty.read_from_slave(buf);

        // Handle echo
        if pty.flags().echo && count > 0 {
            let mut echo_buf = [0u8; 256];
            let _echo_len = self.line_discipline.get_echo(&mut echo_buf);
        }

        count
    }

    /// Check if data is available to read
    pub fn has_data(&self, pty: &Pty) -> bool {
        if !self.is_open || pty.pty_type() == PtyType::None {
            return false;
        }

        // Check for complete line in canonical mode
        if pty.flags().canonical && self.line_discipline.is_line_complete() {
            return true;
        }

        // Check master-to-slave buffer
        pty.slave_available() > 0
    }

    /// Set raw mode
    pub fn set_raw_mode(&mut self, pty: &mut Pty) {
        pty.set_raw_mode();
        self.line_discipline.flush();
    }

    /// Set cooked mode
    pub fn set_cooked_mode(&mut self, pty: &mut Pty) {
        pty.set_cooked_mode();
        self.line_discipline.flush();
    }

    /// Get window size
    pub fn get_window_size(&self, pty: &Pty) -> (u16, u16) {
        pty.window_size()
    }

    /// Set window size
    pub fn set_window_size(&mut self, pty: &mut Pty, rows: u16, cols: u16) {
        pty.set_window_size(rows, cols);
    }

    /// Send signal to process group
    pub fn send_signal_to_pgrp(&self, _signal: u32) {
        // In a full implementation, this would send a signal
        // to the process group associated with this terminal
    }

    /// Drain output (flush any pending data)
    pub fn drain(&mut self, _pty: &mut Pty) {
        self.line_discipline.flush();
    }

    /// Check if hangup condition (master closed)
    pub fn is_hungup(&self, pty: &Pty) -> bool {
        // If master closed and no data left, we're hung up
        pty.pty_type() != PtyType::None && pty.slave_available() == 0
    }
}

/// PTY slave manager - manages all slave devices
pub struct PtySlaveManager {
    /// Array of PTY slaves
    slaves: [Option<PtySlave>; MAX_PTYS],
}

impl PtySlaveManager {
    /// Create a new manager
    pub fn new() -> Self {
        Self {
            slaves: [None; MAX_PTYS],
        }
    }

    /// Allocate a new slave for a PTY
    pub fn alloc(&mut self, pty_index: usize) -> Option<&mut PtySlave> {
        use super::MAX_PTYS as PTY_MAX;
        if pty_index >= PTY_MAX {
            return None;
        }

        if self.slaves[pty_index].is_some() {
            return None;
        }

        self.slaves[pty_index] = Some(PtySlave::new(pty_index));
        if let Some(ref mut slave) = self.slaves[pty_index] {
            slave.open();
        }
        self.slaves[pty_index].as_mut()
    }

    /// Get a slave by PTY index
    pub fn get(&self, pty_index: usize) -> Option<&PtySlave> {
        use super::MAX_PTYS as PTY_MAX;
        if pty_index >= PTY_MAX {
            return None;
        }
        self.slaves[pty_index].as_ref()
    }

    /// Get a mutable slave by PTY index
    pub fn get_mut(&mut self, pty_index: usize) -> Option<&mut PtySlave> {
        use super::MAX_PTYS as PTY_MAX;
        if pty_index >= PTY_MAX {
            return None;
        }
        self.slaves[pty_index].as_mut()
    }

    /// Release a slave
    pub fn release(&mut self, pty_index: usize) {
        use super::MAX_PTYS as PTY_MAX;
        if pty_index >= PTY_MAX {
            return;
        }
        if let Some(ref mut slave) = self.slaves[pty_index] {
            slave.close();
        }
        self.slaves[pty_index] = None;
    }

    /// Check if any slave has data available
    pub fn has_data(&self, pty: &Pty) -> bool {
        if let Some(ref slave) = self.slaves[pty.index()] {
            slave.has_data(pty)
        } else {
            false
        }
    }

    /// Check if any slave is hung up
    pub fn is_any_hungup(&self, pty: &Pty) -> bool {
        if let Some(ref slave) = self.slaves[pty.index()] {
            slave.is_hungup(pty)
        } else {
            false
        }
    }
}

/// Terminal control operations
#[derive(Debug, Clone, Copy)]
pub enum TermOp {
    /// Get terminal attributes
    GetAttr,
    /// Set terminal attributes
    SetAttr,
    /// Get window size
    GetWinSize,
    /// Set window size
    SetWinSize,
    /// Send break
    SendBreak,
    /// Drain output
    Drain,
    /// Flush buffers
    Flush,
    /// Get pty name
    GetPtyName,
    /// Set controlling terminal
    SetControlling,
}

/// Terminal attributes
#[derive(Debug, Clone, Copy)]
pub struct TermAttr {
    /// Input flags
    pub iflag: u32,
    /// Output flags
    pub oflag: u32,
    /// Control flags
    pub cflag: u32,
    /// Local flags
    pub lflag: u32,
    /// Control characters
    pub c_cc: [u8; 20],
}

impl Default for TermAttr {
    fn default() -> Self {
        Self {
            iflag: 0,
            oflag: 0,
            cflag: 0,
            lflag: 0,
            c_cc: [0; 20],
        }
    }
}

impl TermAttr {
    /// Set raw mode attributes
    pub fn set_raw(&mut self) {
        // Disable canonical mode, echo, signals
        self.lflag = 0;
        // 8-bit characters
        self.cflag = 0x4B2; // CS8 | CREAD | HUPCL
        // Disable special characters
        self.c_cc = [0; 20];
    }
}
