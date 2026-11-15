//! VM Testing Helper Library
//!
//! This library provides testing utilities for bare-metal targets,
//! including QEMU interaction, serial communication, and memory testing.
//!
//! # Usage
//!
//! ```rust,ignore
//! use vm_testing::{Qemu, Serial};
//!
//! let mut qemu = Qemu::new();
//! qemu.load_kernel("build/kernel.bin");
//! qemu.run();
//!
//! let serial = Serial::new(0x3F8);
//! let output = serial.read_until_timeout(1000);
//! assert!(output.contains("OK"));
//! ```

// These helpers run on the host and manage emulator processes.

pub mod qemu;
pub mod serial;
pub mod memory;
pub mod test_harness;

/// Result type for VM testing operations
pub type VmResult<T> = Result<T, VmError>;

/// VM testing errors
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmError {
    /// Serial port not available
    SerialNotAvailable,
    /// Timeout waiting for response
    Timeout,
    /// Invalid response received
    InvalidResponse,
    /// QEMU process error
    QemuError,
    /// Memory access error
    MemoryError,
    /// Test assertion failed
    AssertionFailed,
}

impl core::fmt::Display for VmError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            VmError::SerialNotAvailable => write!(f, "Serial port not available"),
            VmError::Timeout => write!(f, "Timeout waiting for response"),
            VmError::InvalidResponse => write!(f, "Invalid response received"),
            VmError::QemuError => write!(f, "QEMU process error"),
            VmError::MemoryError => write!(f, "Memory access error"),
            VmError::AssertionFailed => write!(f, "Test assertion failed"),
        }
    }
}
