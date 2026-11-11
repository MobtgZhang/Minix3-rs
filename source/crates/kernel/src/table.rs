//! Boot Image Table
//!
//! This module defines the boot image table that lists all processes
//! that are started by the system at boot time. The table is used by
//! the RS (Restart Server) and other components to manage the initial
//! set of system services.
//!
//! Reference: C Minix/kernel/table.c

use common::Endpoint;

/// Maximum number of boot image entries
pub const NR_BOOT_PROCS: usize = 32;

/// Process name length
pub const PROC_NAME_LEN: usize = 32;

/// Boot image entry
#[derive(Debug, Clone, Copy)]
pub struct BootImage {
    /// Process name (null-terminated)
    pub proc_name: [u8; PROC_NAME_LEN],
    /// Endpoint number
    pub endpoint: Endpoint,
    /// Process priority (0=highest, 255=lowest)
    pub priority: u8,
    /// Scheduler quantum
    pub quantum: u8,
    /// Scheduler flags
    pub sched_flags: u32,
}

impl BootImage {
    /// Create a new boot image entry
    pub const fn new(name: &[u8], endpoint: Endpoint, priority: u8, quantum: u8) -> Self {
        let mut proc_name = [0u8; PROC_NAME_LEN];
        let len = if name.len() < PROC_NAME_LEN - 1 {
            name.len()
        } else {
            PROC_NAME_LEN - 1
        };
        let mut i = 0;
        while i < len {
            proc_name[i] = name[i];
            i += 1;
        }

        Self {
            proc_name,
            endpoint,
            priority,
            quantum,
            sched_flags: 0,
        }
    }
}

/// An unused (terminator) boot image entry.
///
/// Entries whose endpoint is zero mark the end of the populated part of
/// [`BOOT_IMAGE`]; see [`get_image_count`].
pub const EMPTY_BOOT_IMAGE: BootImage = BootImage::new(b"", Endpoint::new(0), 0, 0);

/// Kernel boot image table
/// 
/// This table defines all processes that are started at system boot.
/// The order in this table determines the startup order.
pub static BOOT_IMAGE: [BootImage; NR_BOOT_PROCS] = {
    let mut table = [EMPTY_BOOT_IMAGE; NR_BOOT_PROCS];
    table[0] = BootImage::new(b"init", Endpoint::new(0x0001), 10, 10);
    table[1] = BootImage::new(b"vfs", Endpoint::new(0x0002), 10, 10);
    table[2] = BootImage::new(b"pm", Endpoint::new(0x0003), 10, 10);
    table[3] = BootImage::new(b"vm", Endpoint::new(0x0004), 10, 10);
    table[4] = BootImage::new(b"rs", Endpoint::new(0x0005), 10, 10);
    table[5] = BootImage::new(b"ds", Endpoint::new(0x0006), 10, 10);
    table[6] = BootImage::new(b"sched", Endpoint::new(0x0007), 10, 10);
    table[7] = BootImage::new(b"mfs", Endpoint::new(0x0008), 10, 10);
    table[8] = BootImage::new(b"pfs", Endpoint::new(0x0009), 10, 10);
    table[9] = BootImage::new(b"ext2", Endpoint::new(0x000A), 10, 10);
    table[10] = BootImage::new(b"inet", Endpoint::new(0x000B), 10, 10);
    table[11] = BootImage::new(b"log", Endpoint::new(0x000C), 10, 10);
    table[12] = BootImage::new(b"tty", Endpoint::new(0x000D), 10, 10);
    table[13] = BootImage::new(b"pseudo", Endpoint::new(0x000E), 10, 10);
    // The remaining slots stay zeroed out: `table[14]` onwards act as the
    // terminator entries recognised by `get_image_count`.
    table
};

/// Get the boot image entry count
pub fn get_image_count() -> usize {
    for i in 0..NR_BOOT_PROCS {
        if BOOT_IMAGE[i].endpoint == Endpoint::new(0) {
            return i;
        }
    }
    NR_BOOT_PROCS
}

/// Look up a boot image entry by endpoint
pub fn lookup_by_endpoint(ep: Endpoint) -> Option<BootImage> {
    for entry in BOOT_IMAGE.iter() {
        if entry.endpoint == ep {
            return Some(*entry);
        }
        if entry.endpoint == Endpoint::new(0) {
            break;
        }
    }
    None
}

/// Look up a boot image entry by name
pub fn lookup_by_name(name: &[u8]) -> Option<BootImage> {
    for entry in BOOT_IMAGE.iter() {
        if entry.proc_name[0] == 0 {
            break;
        }
        if &entry.proc_name[..name.len()] == name {
            return Some(*entry);
        }
    }
    None
}
