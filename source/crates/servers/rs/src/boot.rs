//! RS Boot Image handling.
//!
//! This module handles the boot image table that defines which services
//! are started at boot time, matching the C implementation in table.c.

use crate::slot::{ServiceSlot, RS_MAX_SLOTS};
use common::Endpoint;

/// Boot image entry
#[derive(Debug, Clone, Copy)]
pub struct BootEntry {
    /// Service label
    pub label: &'static str,
    /// Endpoint number
    pub endpoint: u32,
    /// Major device number (0 for non-device services)
    pub major: u32,
    /// Minor device number
    pub minor: u32,
    /// System or user service
    pub is_system: bool,
    /// Initial priority
    pub priority: i32,
    /// Initial quantum
    pub quantum: u32,
    /// Scheduler endpoint
    pub scheduler: Endpoint,
    /// Command path
    pub cmd_path: &'static str,
    /// Script path (optional)
    pub script_path: &'static str,
}

/// Maximum boot image entries
const MAX_BOOT_ENTRIES: usize = 32;

/// System service boot image table
pub const BOOT_IMAGE: &[BootEntry] = &[
    BootEntry {
        label: "ds",
        endpoint: 0x16,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/ds",
        script_path: "",
    },
    BootEntry {
        label: "pm",
        endpoint: 0x12,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/pm",
        script_path: "",
    },
    BootEntry {
        label: "vfs",
        endpoint: 0x14,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/vfs",
        script_path: "",
    },
    BootEntry {
        label: "sched",
        endpoint: 0x15,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/sched",
        script_path: "",
    },
    BootEntry {
        label: "vm",
        endpoint: 0x13,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/vm",
        script_path: "",
    },
    BootEntry {
        label: "mib",
        endpoint: 0x17,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/mib",
        script_path: "",
    },
    BootEntry {
        label: "tty",
        endpoint: 0x32,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/tty",
        script_path: "",
    },
    BootEntry {
        label: "log",
        endpoint: 0x30,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/log",
        script_path: "",
    },
    BootEntry {
        label: "input",
        endpoint: 0x33,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/input",
        script_path: "",
    },
    BootEntry {
        label: "video",
        endpoint: 0x38,
        major: 0,
        minor: 0,
        is_system: true,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/video",
        script_path: "",
    },
    BootEntry {
        label: "init",
        endpoint: 0x22,
        major: 0,
        minor: 0,
        is_system: false,
        priority: 0,
        quantum: 0,
        scheduler: Endpoint::new(0),
        cmd_path: "/sbin/init",
        script_path: "",
    },
];

/// File system services
pub const FS_SERVICES: &[&str] = &[
    "mfs",
    "pfs",
    "vmfs",
];

/// Device services
pub const DEVICES: &[(&str, u32, u32)] = &[
    // (label, major, minor)
    ("mem", 1, 1),
    ("null", 1, 3),
    ("zero", 1, 5),
    ("random", 1, 8),
    ("urandom", 1, 9),
];

/// Look up a boot image entry by label.
pub fn boot_image_lookup(label: &str) -> Option<&'static BootEntry> {
    for entry in BOOT_IMAGE.iter() {
        if entry.label == label {
            return Some(entry);
        }
    }
    None
}

/// Look up a boot image entry by endpoint.
pub fn boot_image_lookup_endpoint(ep: u32) -> Option<&'static BootEntry> {
    for entry in BOOT_IMAGE.iter() {
        if entry.endpoint == ep {
            return Some(entry);
        }
    }
    None
}

/// Look up a boot image entry by device.
pub fn boot_image_lookup_device(major: u32, minor: u32) -> Option<&'static BootEntry> {
    for entry in BOOT_IMAGE.iter() {
        if entry.major == major && entry.minor == minor {
            return Some(entry);
        }
    }
    None
}

/// Get all system services from boot image.
pub fn get_system_services() -> [&'static BootEntry; 16] {
    let mut result = [core::ptr::null(); 16];
    let mut count = 0;
    for entry in BOOT_IMAGE.iter() {
        if entry.is_system && count < 16 {
            result[count] = entry;
            count += 1;
        }
    }
    unsafe { core::mem::transmute(result) }
}

/// Get all user services from boot image.
pub fn get_user_services() -> [&'static BootEntry; 16] {
    let mut result = [core::ptr::null(); 16];
    let mut count = 0;
    for entry in BOOT_IMAGE.iter() {
        if !entry.is_system && count < 16 {
            result[count] = entry;
            count += 1;
        }
    }
    unsafe { core::mem::transmute(result) }
}

/// Initialize service slots from boot image.
pub fn init_from_boot_image() {
    use crate::slot::{alloc_slot, NO_SLOT};

    for entry in BOOT_IMAGE.iter() {
        if let Some(slot) = alloc_slot() {
            let label_bytes = entry.label.as_bytes();
            slot.set_label(label_bytes);
            slot.endpoint = Endpoint::new(entry.endpoint);
            slot.major = entry.major;
            slot.minor = entry.minor;
            slot.is_system = entry.is_system;
            slot.priority = entry.priority;
            slot.quantum = entry.quantum;
            slot.scheduler = entry.scheduler;

            // Copy command path
            let cmd_bytes = entry.cmd_path.as_bytes();
            let len = cmd_bytes.len().min(63);
            slot.cmd_path[..len].copy_from_slice(&cmd_bytes[..len]);

            // Copy script path if present
            if !entry.script_path.is_empty() {
                let script_bytes = entry.script_path.as_bytes();
                let len = script_bytes.len().min(63);
                slot.script_path[..len].copy_from_slice(&script_bytes[..len]);
            }

            common::info!(
                "rs: registered service {} at endpoint {:x}",
                entry.label, entry.endpoint
            );
        }
    }
}
