//! Device mapping (dmap) implementation for VFS.
//!
//! This module implements the device mapping layer used by VFS to route
//! block and character device operations to the appropriate device drivers.
//! It mirrors the dmap functionality in Minix3's VFS server.

use spin::{Lazy, Mutex};
use common::error::Error;

/// Maximum number of devices
pub const NR_DEVICES: usize = 128;

/// Major device number types
pub const DEV_TYPE_BLOCK: u8 = 0;
pub const DEV_TYPE_CHAR: u8 = 1;

/// Device mode flags
pub const DMAP_MODE_RW: u16 = 0x0000;
pub const DMAP_MODE_RO: u16 = 0x0001;

/// Device flags
pub const DMAP_FLAG_INUSE: u32 = 0x01;
pub const DMAP_FLAG_SERVICING: u32 = 0x02;
pub const DMAP_FLAG_ERROR: u32 = 0x04;
pub const DMAP_FLAG_NOOPEN: u32 = 0x08;

/// Device mapping entry
#[derive(Debug, Clone, Copy)]
pub struct DmapEntry {
    /// Driver endpoint
    pub dmap_driver: u32,
    /// Device flags
    pub dmap_flags: u32,
    /// Device mode (R/W)
    pub dmap_mode: u16,
    /// Major device number
    pub dmap_major: u8,
    /// Minor device number
    pub dmap_minor: u8,
    /// Device type (block/char)
    pub dmap_type: u8,
    /// Reference count (kept under the table lock)
    pub dmap_refs: u16,
}

impl DmapEntry {
    /// Create a new dmap entry
    pub fn new() -> Self {
        Self {
            dmap_driver: 0,
            dmap_flags: 0,
            dmap_mode: DMAP_MODE_RW,
            dmap_major: 0,
            dmap_minor: 0,
            dmap_type: DEV_TYPE_BLOCK,
            dmap_refs: 0,
        }
    }

    /// Initialize for a device
    pub fn init(&mut self, major: u8, minor: u8, driver_ep: u32, dev_type: u8, mode: u16) {
        self.dmap_major = major;
        self.dmap_minor = minor;
        self.dmap_driver = driver_ep;
        self.dmap_type = dev_type;
        self.dmap_mode = mode;
        self.dmap_flags = DMAP_FLAG_INUSE;
    }

    /// Increment reference count
    pub fn hold(&mut self) {
        self.dmap_refs += 1;
    }

    /// Decrement reference count
    pub fn release(&mut self) {
        if self.dmap_refs > 0 {
            self.dmap_refs -= 1;
        }
    }

    /// Get reference count
    pub fn ref_count(&self) -> u16 {
        self.dmap_refs
    }

    /// Check if device is in use
    pub fn is_inuse(&self) -> bool {
        (self.dmap_flags & DMAP_FLAG_INUSE) != 0
    }

    /// Check if device is read-only
    pub fn is_readonly(&self) -> bool {
        self.dmap_mode == DMAP_MODE_RO
    }

    /// Check if this is a block device
    pub fn is_block(&self) -> bool {
        self.dmap_type == DEV_TYPE_BLOCK
    }

    /// Check if this is a character device
    pub fn is_char(&self) -> bool {
        self.dmap_type == DEV_TYPE_CHAR
    }

    /// Mark as error
    pub fn mark_error(&mut self) {
        self.dmap_flags |= DMAP_FLAG_ERROR;
    }

    /// Clear error
    pub fn clear_error(&mut self) {
        self.dmap_flags &= !DMAP_FLAG_ERROR;
    }
}

impl Default for DmapEntry {
    fn default() -> Self {
        Self::new()
    }
}

/// Device table
pub struct DmapTable {
    /// Array of device entries
    entries: Mutex<[Option<DmapEntry>; NR_DEVICES]>,
}

impl DmapTable {
    /// Create a new device table
    pub fn new() -> Self {
        let mut entries = [const { None }; NR_DEVICES];
        for entry in entries.iter_mut() {
            *entry = Some(DmapEntry::new());
        }
        Self {
            entries: Mutex::new(entries),
        }
    }

    /// Initialize the device table
    pub fn init(&self) {
        common::info!("vfs: device mapping table initialized (max_devices={})", NR_DEVICES);
    }

    /// Calculate the device index from major:minor
    fn device_index(major: u8, minor: u8) -> usize {
        ((major as usize) * 256) + (minor as usize)
    }

    /// Add a device mapping
    pub fn add(&self, major: u8, minor: u8, driver_ep: u32, dev_type: u8, mode: u16) -> Result<(), Error> {
        let idx = Self::device_index(major, minor);
        if idx >= NR_DEVICES {
            return Err(Error::Inval);
        }

        let mut entries = self.entries.lock();
        if let Some(ref mut entry) = entries[idx] {
            if entry.is_inuse() {
                return Err(Error::Busy);
            }
            entry.init(major, minor, driver_ep, dev_type, mode);
        }

        common::info!("vfs: dmap added device {:x}:{:x} -> driver {}",
                     major, minor, driver_ep);
        Ok(())
    }

    /// Remove a device mapping
    pub fn remove(&self, major: u8, minor: u8) -> Result<(), Error> {
        let idx = Self::device_index(major, minor);
        if idx >= NR_DEVICES {
            return Err(Error::Inval);
        }

        let mut entries = self.entries.lock();
        if let Some(ref mut entry) = entries[idx] {
            if !entry.is_inuse() {
                return Err(Error::NoEnt);
            }
            if entry.ref_count() > 0 {
                return Err(Error::Busy);
            }
            entry.dmap_flags &= !DMAP_FLAG_INUSE;
            entry.dmap_driver = 0;
        }

        common::info!("vfs: dmap removed device {:x}:{:x}", major, minor);
        Ok(())
    }

    /// Get a device entry by major:minor
    pub fn get(&self, major: u8, minor: u8) -> Option<DmapEntry> {
        let idx = Self::device_index(major, minor);
        if idx >= NR_DEVICES {
            return None;
        }
        // Hand out a copy: the table lock is released when this returns.
        let entries = self.entries.lock();
        entries[idx].filter(|e| e.is_inuse())
    }

    /// Get the driver endpoint for a device
    pub fn driver(&self, major: u8, minor: u8) -> Option<u32> {
        self.get(major, minor).map(|e| e.dmap_driver)
    }

    /// Check if a device is mapped
    pub fn is_mapped(&self, major: u8, minor: u8) -> bool {
        self.get(major, minor).is_some()
    }

    /// Open a device
    pub fn open(&self, major: u8, minor: u8) -> Result<u32, Error> {
        let entry = self.get(major, minor).ok_or(Error::NoDev)?;
        
        if (entry.dmap_flags & DMAP_FLAG_ERROR) != 0 {
            return Err(Error::Io);
        }
        
        // Bump the reference count under the table lock (the copy above is
        // only a snapshot).
        let idx = Self::device_index(major, minor);
        let mut entries = self.entries.lock();
        if let Some(ref mut e) = entries[idx] {
            e.hold();
        }
        Ok(entry.dmap_driver)
    }

    /// Close a device
    pub fn close(&self, major: u8, minor: u8) {
        let idx = Self::device_index(major, minor);
        if idx >= NR_DEVICES {
            return;
        }
        let mut entries = self.entries.lock();
        if let Some(ref mut e) = entries[idx] {
            e.release();
        }
    }

    /// Get device major:minor from device number
    pub fn dev_to_major_minor(dev: u32) -> (u8, u8) {
        let major = ((dev >> 8) & 0xFF) as u8;
        let minor = (dev & 0xFF) as u8;
        (major, minor)
    }

    /// Get device number from major:minor
    pub fn major_minor_to_dev(major: u8, minor: u8) -> u32 {
        ((major as u32) << 8) | (minor as u32)
    }
}

impl Default for DmapTable {
    fn default() -> Self {
        Self::new()
    }
}

// Global device table
static DMAP_TABLE: Lazy<DmapTable> = Lazy::new(DmapTable::new);

/// Initialize the global device table
pub fn init() {
    DMAP_TABLE.init();
}

/// Get the global device table
pub fn table() -> &'static DmapTable {
    &DMAP_TABLE
}

/// Add a device mapping
pub fn add(major: u8, minor: u8, driver_ep: u32, dev_type: u8, mode: u16) -> Result<(), Error> {
    DMAP_TABLE.add(major, minor, driver_ep, dev_type, mode)
}

/// Remove a device mapping
pub fn remove(major: u8, minor: u8) -> Result<(), Error> {
    DMAP_TABLE.remove(major, minor)
}

/// Get a device entry
pub fn get(major: u8, minor: u8) -> Option<DmapEntry> {
    DMAP_TABLE.get(major, minor)
}

/// Get the driver for a device
pub fn driver(major: u8, minor: u8) -> Option<u32> {
    DMAP_TABLE.driver(major, minor)
}

/// Check if device is mapped
pub fn is_mapped(major: u8, minor: u8) -> bool {
    DMAP_TABLE.is_mapped(major, minor)
}

/// Open a device
pub fn open(major: u8, minor: u8) -> Result<u32, Error> {
    DMAP_TABLE.open(major, minor)
}

/// Close a device
pub fn close(major: u8, minor: u8) {
    DMAP_TABLE.close(major, minor)
}

/// Convert device to major:minor
pub fn dev_to_major_minor(dev: u32) -> (u8, u8) {
    DmapTable::dev_to_major_minor(dev)
}

/// Convert major:minor to device
pub fn major_minor_to_dev(major: u8, minor: u8) -> u32 {
    DmapTable::major_minor_to_dev(major, minor)
}

// ============================================================================
// Block and Character device operations
// ============================================================================

/// Block device operations
pub mod block {
    use super::*;

    /// Open a block device
    pub fn open(minor: u8) -> Result<u32, Error> {
        let major = 0; // Default major for now
        super::open(major, minor)
    }

    /// Close a block device
    pub fn close(minor: u8) {
        let major = 0;
        super::close(major, minor);
    }

    /// Check if block device is mapped
    pub fn is_mapped(minor: u8) -> bool {
        let major = 0;
        super::is_mapped(major, minor)
    }

    /// Get driver for block device
    pub fn driver(minor: u8) -> Option<u32> {
        let major = 0;
        super::driver(major, minor)
    }
}

/// Character device operations
pub mod char {
    use super::*;

    /// Open a character device
    pub fn open(minor: u8) -> Result<u32, Error> {
        let major = 0; // Default major for now
        super::open(major, minor)
    }

    /// Close a character device
    pub fn close(minor: u8) {
        let major = 0;
        super::close(major, minor);
    }

    /// Check if character device is mapped
    pub fn is_mapped(minor: u8) -> bool {
        let major = 0;
        super::is_mapped(major, minor)
    }

    /// Get driver for character device
    pub fn driver(minor: u8) -> Option<u32> {
        let major = 0;
        super::driver(major, minor)
    }
}
