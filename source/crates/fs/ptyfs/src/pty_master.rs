//! PTY Master Device Implementation
//!
//! The master side of a pseudo-terminal is the controlling process's
//! interface to the PTY. Data written to the master appears as input
//! on the slave, and data written by the slave can be read from the master.

use super::pty::{Pty, PtyType, MAX_PTYS, PtyLineDiscipline};

/// PTY master state
#[derive(Debug)]
pub struct PtyMaster {
    /// Associated PTY index
    pty_index: usize,
    /// Line discipline for master side
    line_discipline: PtyLineDiscipline,
    /// Master open flag
    is_open: bool,
}

impl PtyMaster {
    /// Create a new PTY master
    pub fn new(pty_index: usize) -> Self {
        Self {
            pty_index,
            line_discipline: PtyLineDiscipline::new(),
            is_open: false,
        }
    }

    /// Open the master side
    pub fn open(&mut self) -> bool {
        if self.is_open {
            return false;
        }
        self.is_open = true;
        true
    }

    /// Close the master side
    pub fn close(&mut self) {
        self.is_open = false;
        self.line_discipline.flush();
    }

    /// Check if master is open
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Get associated PTY index
    pub fn pty_index(&self) -> usize {
        self.pty_index
    }

    /// Write to master (goes to slave)
    /// Returns the number of bytes written, or error
    pub fn write(&mut self, data: &[u8], pty: &mut Pty) -> usize {
        if !self.is_open || pty.pty_type() == PtyType::None {
            return 0;
        }

        // Apply line discipline processing
        let mut signal = None;
        for &byte in data {
            if let Some(s) = self.line_discipline.process_input(byte, &pty.flags()) {
                signal = Some(s);
            }
        }

        // Get any echoed data
        let mut echo_buf = [0u8; 256];
        let echo_len = self.line_discipline.get_echo(&mut echo_buf);

        // Write to slave buffer
        let written = pty.write_to_slave(data);

        // Return echo data first (if any)
        if echo_len > 0 {
            // Echo would be available via a subsequent read
            let _ = echo_buf[..echo_len].to_vec();
        }

        // Return written count
        written
    }

    /// Read from master (data from slave)
    /// Returns the number of bytes read, or 0 if no data
    pub fn read(&mut self, buf: &mut [u8], pty: &mut Pty) -> usize {
        if !self.is_open || pty.pty_type() == PtyType::None {
            return 0;
        }

        // Check if we have complete line (canonical mode)
        if pty.flags().canonical && self.line_discipline.is_line_complete() {
            return self.line_discipline.read_line(buf);
        }

        // Read raw data from slave-to-master buffer
        let count = pty.read_from_master(buf);

        // Handle echo
        if pty.flags().echo && count > 0 {
            let mut echo_buf = [0u8; 256];
            let echo_len = self.line_discipline.get_echo(&mut echo_buf);
            if echo_len > 0 {
                // Echo would be available via a subsequent read
            }
        }

        count
    }

    /// Check if data is available to read
    pub fn has_data(&self, pty: &Pty) -> bool {
        if !self.is_open || pty.pty_type() == PtyType::None {
            return false;
        }

        // Check master-side buffers first
        if self.line_discipline.is_line_complete() {
            return true;
        }

        // Check slave-to-master buffer
        pty.master_available() > 0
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

    /// Send signal to slave process group
    pub fn send_signal(&self, _signal: u32) {
        // In a full implementation, this would send a signal
        // to the process group associated with the slave
    }

    /// Drain output (flush any pending data)
    pub fn drain(&mut self, _pty: &mut Pty) {
        self.line_discipline.flush();
    }
}

/// PTY master manager - manages all master devices
pub struct PtyMasterManager {
    /// Array of PTY masters
    masters: [Option<PtyMaster>; MAX_PTYS],
}

impl PtyMasterManager {
    /// Create a new manager
    pub fn new() -> Self {
        Self {
            masters: [None; MAX_PTYS],
        }
    }

    /// Allocate a new master for a PTY
    pub fn alloc(&mut self, pty_index: usize) -> Option<&mut PtyMaster> {
        if pty_index >= MAX_PTYS {
            return None;
        }

        if self.masters[pty_index].is_some() {
            return None;
        }

        self.masters[pty_index] = Some(PtyMaster::new(pty_index));
        if let Some(ref mut master) = self.masters[pty_index] {
            master.open();
        }
        self.masters[pty_index].as_mut()
    }

    /// Get a master by PTY index
    pub fn get(&self, pty_index: usize) -> Option<&PtyMaster> {
        if pty_index >= MAX_PTYS {
            return None;
        }
        self.masters[pty_index].as_ref()
    }

    /// Get a mutable master by PTY index
    pub fn get_mut(&mut self, pty_index: usize) -> Option<&mut PtyMaster> {
        if pty_index >= MAX_PTYS {
            return None;
        }
        self.masters[pty_index].as_mut()
    }

    /// Release a master
    pub fn release(&mut self, pty_index: usize) {
        if pty_index >= MAX_PTYS {
            return;
        }
        if let Some(ref mut master) = self.masters[pty_index] {
            master.close();
        }
        self.masters[pty_index] = None;
    }

    /// Check if any master has data available
    pub fn has_data(&self, pty: &Pty) -> bool {
        if let Some(ref master) = self.masters[pty.index()] {
            master.has_data(pty)
        } else {
            false
        }
    }
}
