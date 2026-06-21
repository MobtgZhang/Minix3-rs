//! KDB Console Interface

use spin::RwLock;

/// Maximum console width
const CONSOLE_WIDTH: usize = 80;

/// KDB console interface
pub struct KdbConsole {
    // In actual implementation, would use VGA or serial port
}

impl KdbConsole {
    /// Create a new KDB console
    pub fn new() -> Self {
        Self {}
    }

    /// Write a single character
    pub fn write_char(&mut self, c: u8) -> core::fmt::Result {
        self.write_str(core::str::from_utf8(&[c]).unwrap_or("?"))
    }

    /// Write a string
    pub fn write_str(&mut self, s: &str) -> core::fmt::Result {
        // In actual implementation, would output to VGA or serial
        // For now, use the kernel's debug output
        #[cfg(feature = "log")]
        {
            print!("{}", s);
        }
        Ok(())
    }

    /// Read a character (non-blocking)
    pub fn read_char(&mut self) -> Option<u8> {
        // In actual implementation, would read from keyboard buffer
        // For now, return None (no input)
        None
    }

    /// Clear the screen
    pub fn clear(&mut self) {
        // In actual implementation, would clear VGA or send ANSI clear
        let _ = self.write_str("\x1b[2J\x1b[H");
    }

    /// Move cursor
    pub fn move_cursor(&mut self, _x: usize, _y: usize) {
        // In actual implementation
    }
}

impl Default for KdbConsole {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Write for KdbConsole {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.write_str(s)
    }
}

/// Global console lock
static CONSOLE_LOCK: RwLock<()> = RwLock::new(());

/// Print to KDB console
#[macro_export]
macro_rules! kdb_print {
    ($($arg:tt)*) => {
        let _guard = $crate::kdb::console::CONSOLE_LOCK.write();
        let mut console = $crate::kdb::console::KdbConsole::new();
        let _ = core::fmt::write(&mut console, core::format_args!($($arg)*));
    };
}

/// Print line to KDB console
#[macro_export]
macro_rules! kdb_println {
    () => ($crate::kdb_print!("\n"));
    ($($arg:tt)*) => ($crate::kdb_print!("{}\n", core::format_args!($($arg)*)));
}
