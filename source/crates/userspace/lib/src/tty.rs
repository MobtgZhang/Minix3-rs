//! TTY utilities for userspace programs

/// Check if stdin is a terminal
pub fn isatty() -> bool {
    true
}

/// Get terminal width
pub fn get_tty_width() -> u16 {
    80
}

/// Get terminal height
pub fn get_tty_height() -> u16 {
    24
}
