//! VirtIO Block Request Structures
//!
//! This module defines the request structures used for communication
//! with the VirtIO block device.

/// VirtIO Block request header
/// Size: 16 bytes
#[repr(C)]
#[derive(Debug)]
pub struct VirtBlkRequest {
    /// Request type (read, write, flush, etc.)
    request_type: u32,
    /// Reserved
    reserved: [u8; 4],
    /// Starting sector (512-byte sectors)
    sector: u64,
    /// Data follows here
    /// Status follows after data
}

impl VirtBlkRequest {
    /// Create a new request
    pub fn new() -> Self {
        Self {
            request_type: 0,
            reserved: [0; 4],
            sector: 0,
        }
    }
    
    /// Set request type
    pub fn set_type(&mut self, request_type: u32) {
        self.request_type = request_type;
    }
    
    /// Set sector
    pub fn set_sector(&mut self, sector: u64) {
        self.sector = sector;
    }
    
    /// Get request type
    pub fn request_type(&self) -> u32 {
        self.request_type
    }
    
    /// Get sector
    pub fn sector(&self) -> u64 {
        self.sector
    }
    
    /// Get header size
    pub fn header_size() -> usize {
        16
    }
}

/// VirtIO Block status
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct VirtBlkStatus {
    /// Status byte
    status: u8,
}

impl VirtBlkStatus {
    /// Create a new status
    pub fn new() -> Self {
        Self {
            status: 0,
        }
    }
    
    /// Check if OK
    pub fn is_ok(&self) -> bool {
        self.status == 0
    }
    
    /// Get status
    pub fn status(&self) -> u8 {
        self.status
    }
    
    /// Set status
    pub fn set_status(&mut self, status: u8) {
        self.status = status;
    }
    
    /// Get status size
    pub fn status_size() -> usize {
        1
    }
}

/// Request types
pub const VIRTIO_BLK_T_IN: u32 = 0;
pub const VIRTIO_BLK_T_OUT: u32 = 1;
pub const VIRTIO_BLK_T_FLUSH: u32 = 2;
pub const VIRTIO_BLK_T_FLUSH_OUT: u32 = 3;
pub const VIRTIO_BLK_T_GET_ID: u32 = 8;
pub const VIRTIO_BLK_T_DISCARD: u32 = 11;
pub const VIRTIO_BLK_T_WRITE_ZEROES: u32 = 13;

/// Status codes
pub const VIRTIO_BLK_S_OK: u8 = 0;
pub const VIRTIO_BLK_S_IOERR: u8 = 1;
pub const VIRTIO_BLK_S_UNSUPP: u8 = 2;

/// Barrier flags (legacy)
pub const VIRTIO_BLK_F_BARRIER: u32 = 0;
/// Maximum request size
pub const VIRTIO_BLK_F_SIZE_MAX: u32 = 1;
/// Maximum number of segments
pub const VIRTIO_BLK_F_SEG_MAX: u32 = 2;
/// Geometry
pub const VIRTIO_BLK_F_GEOMETRY: u32 = 4;
/// Read-only
pub const VIRTIO_BLK_F_RO: u32 = 5;
/// Block size
pub const VIRTIO_BLK_F_BLK_SIZE: u32 = 6;
/// Flush command
pub const VIRTIO_BLK_F_FLUSH: u32 = 9;
/// Topology
pub const VIRTIO_BLK_F_TOPOLOGY: u32 = 10;
/// Write cache configuration
pub const VIRTIO_BLK_F_CONFIG_WCE: u32 = 11;
/// Discard command
pub const VIRTIO_BLK_F_DISCARD: u32 = 13;
/// Write zeroes command
pub const VIRTIO_BLK_F_WRITE_ZEROES: u32 = 14;

/// Discard/Reset ranges
/// Size: 16 bytes
#[repr(C)]
#[derive(Debug)]
pub struct VirtBlkDiscard {
    /// Sector start (512-byte sectors)
    sector: u64,
    /// Number of sectors
    num_sectors: u32,
    /// Flags
    flags: u32,
}

impl VirtBlkDiscard {
    /// Create a new discard request
    pub fn new() -> Self {
        Self {
            sector: 0,
            num_sectors: 0,
            flags: 0,
        }
    }
    
    /// Set sector
    pub fn set_sector(&mut self, sector: u64) {
        self.sector = sector;
    }
    
    /// Set number of sectors
    pub fn set_num_sectors(&mut self, num: u32) {
        self.num_sectors = num;
    }
    
    /// Set flags
    pub fn set_flags(&mut self, flags: u32) {
        self.flags = flags;
    }
}

/// Discard flags
pub const VIRTIO_BLK_DISCARD_FLAG_UNMAP: u32 = 1;

/// Write zeroes request
/// Size: 16 bytes
#[repr(C)]
#[derive(Debug)]
pub struct VirtBlkWriteZeroes {
    /// Sector start (512-byte sectors)
    sector: u64,
    /// Number of sectors
    num_sectors: u32,
    /// Flags
    flags: u32,
}

impl VirtBlkWriteZeroes {
    /// Create a new write zeroes request
    pub fn new() -> Self {
        Self {
            sector: 0,
            num_sectors: 0,
            flags: 0,
        }
    }
    
    /// Set sector
    pub fn set_sector(&mut self, sector: u64) {
        self.sector = sector;
    }
    
    /// Set number of sectors
    pub fn set_num_sectors(&mut self, num: u32) {
        self.num_sectors = num;
    }
    
    /// Set flags
    pub fn set_flags(&mut self, flags: u32) {
        self.flags = flags;
    }
}

/// Write zeroes flags
pub const VIRTIO_BLK_WRITE_ZEROES_FLAG_UNMAP: u32 = 1;

/// Error codes for block operations
#[derive(Debug, Clone, Copy)]
pub enum BlkError {
    /// Operation succeeded
    Ok,
    /// I/O error
    IoError,
    /// Unsupported operation
    Unsupported,
    /// Not ready
    NotReady,
    /// Timeout
    Timeout,
}

impl BlkError {
    /// Convert error to status code
    pub fn to_status(&self) -> u8 {
        match self {
            BlkError::Ok => VIRTIO_BLK_S_OK,
            BlkError::IoError => VIRTIO_BLK_S_IOERR,
            BlkError::Unsupported => VIRTIO_BLK_S_UNSUPP,
            _ => VIRTIO_BLK_S_IOERR,
        }
    }
}
