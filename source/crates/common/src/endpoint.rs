//! Endpoint identifiers (process slots).

use core::fmt;

/// An endpoint uniquely identifies a process or system task.
///
/// Endpoints in Minix3 are integer IDs assigned to processes. They are used
/// as the destination / source of IPC messages.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Default)]
#[repr(transparent)]
pub struct Endpoint(pub u32);

impl Endpoint {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn is_kernel(self) -> bool {
        // Kernel tasks live in the high bits; user processes have small ids.
        self.0 >= 0xFFFF_FF00
    }

    pub const fn is_valid(self) -> bool {
        // Not NONE and not beyond the valid range
        self.0 < 0xFFFF_FF00 || (self.0 >= 0xFFFF_FF00 && self.0 <= 0xFFFF_FFFE)
    }
}

impl From<u32> for Endpoint {
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<Endpoint> for u32 {
    fn from(e: Endpoint) -> u32 {
        e.0
    }
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 < 0xFFFF_FF00 {
            write!(f, "ep#{}", self.0)
        } else {
            let name = match self.0 {
                0xFFFF_FFFE => "SYSTEM",
                0xFFFF_FFFD => "CLOCK",
                0xFFFF_FFFC => "ANY",
                0xFFFF_FFFB => "NONE",
                0xFFFF_FF00..=0xFFFF_FFEF => "NOTIFY",
                _ => "INVALID",
            };
            f.write_str(name)
        }
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}
