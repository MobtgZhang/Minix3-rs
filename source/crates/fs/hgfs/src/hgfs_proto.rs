//! HGFS Protocol Structures
//!
//! This module defines the HGFS protocol structures used for communication
//! with VMware Tools.

/// HGFS packet header
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsPacketHeader {
    /// Packet type
    pub packet_type: u32,
    /// Request ID
    pub request_id: u32,
    /// Payload size
    pub payload_size: u32,
    /// Flags
    pub flags: u32,
}

impl HgfsPacketHeader {
    pub fn new(packet_type: u32, request_id: u32, payload_size: u32) -> Self {
        Self {
            packet_type,
            request_id,
            payload_size,
            flags: 0,
        }
    }
    
    pub fn total_size(&self) -> usize {
        core::mem::size_of::<HgfsPacketHeader>() + self.payload_size as usize
    }
}

/// HGFS packet types
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HgfsPacketType {
    /// Open file
    Open = 1,
    /// Close file
    Close = 2,
    /// Read from file
    Read = 3,
    /// Write to file
    Write = 4,
    /// Get file attributes
    Getattr = 5,
    /// Set file attributes
    Setattr = 6,
    /// Create directory
    Mkdir = 7,
    /// Remove file
    Unlink = 8,
    /// Remove directory
    Rmdir = 9,
    /// Rename
    Rename = 10,
    /// Read directory
    Readdir = 11,
    /// Open directory
    Opendir = 12,
    /// Close directory
    Closdir = 13,
    /// Query file information
    QueryFileInfo = 14,
    /// Set end of file
    SetEof = 15,
}

impl HgfsPacketType {
    pub fn from_u32(val: u32) -> Self {
        match val {
            1 => HgfsPacketType::Open,
            2 => HgfsPacketType::Close,
            3 => HgfsPacketType::Read,
            4 => HgfsPacketType::Write,
            5 => HgfsPacketType::Getattr,
            6 => HgfsPacketType::Setattr,
            7 => HgfsPacketType::Mkdir,
            8 => HgfsPacketType::Unlink,
            9 => HgfsPacketType::Rmdir,
            10 => HgfsPacketType::Rename,
            11 => HgfsPacketType::Readdir,
            12 => HgfsPacketType::Opendir,
            13 => HgfsPacketType::Closdir,
            14 => HgfsPacketType::QueryFileInfo,
            15 => HgfsPacketType::SetEof,
            _ => HgfsPacketType::Open,
        }
    }
}

/// HGFS protocol version
#[derive(Debug, Clone, Copy)]
pub struct HgfsVersion {
    /// Major version
    pub major: u16,
    /// Minor version
    pub minor: u16,
}

impl HgfsVersion {
    pub fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }
    
    pub fn current() -> Self {
        Self::new(4, 1)
    }
    
    pub fn to_u32(&self) -> u32 {
        ((self.major as u32) << 16) | (self.minor as u32)
    }
}

/// HGFS file attributes
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsAttr {
    /// Size in bytes
    pub size: u64,
    /// Allocation size
    pub allocation_size: u32,
    /// Creation time
    pub creation_time: u64,
    /// Last access time
    pub last_access_time: u64,
    /// Last modification time
    pub last_write_time: u64,
    /// File mode
    pub mode: u32,
    /// Special fields (hidden, system, directory, archive)
    pub special: u32,
}

impl HgfsAttr {
    pub fn new() -> Self {
        Self {
            size: 0,
            allocation_size: 0,
            creation_time: 0,
            last_access_time: 0,
            last_write_time: 0,
            mode: 0o644,
            special: 0,
        }
    }
    
    pub fn is_directory(&self) -> bool {
        (self.special & 0x01) != 0
    }
    
    pub fn is_hidden(&self) -> bool {
        (self.special & 0x02) != 0
    }
}

/// HGFS open flags
#[derive(Debug, Clone, Copy)]
pub struct HgfsOpenFlags {
    /// Read access
    pub read: bool,
    /// Write access
    pub write: bool,
    /// Create file
    pub create: bool,
    /// Truncate
    pub truncate: bool,
}

impl HgfsOpenFlags {
    pub fn from_u32(flags: u32) -> Self {
        Self {
            read: (flags & 0x0001) != 0,
            write: (flags & 0x0002) != 0,
            create: (flags & 0x0004) != 0,
            truncate: (flags & 0x0010) != 0,
        }
    }
    
    pub fn to_u32(&self) -> u32 {
        let mut flags = 0u32;
        if self.read { flags |= 0x0001; }
        if self.write { flags |= 0x0002; }
        if self.create { flags |= 0x0004; }
        if self.truncate { flags |= 0x0010; }
        flags
    }
}

/// HGFS directory entry
#[repr(C)]
#[derive(Debug, Clone)]
pub struct HgfsDirEntry {
    /// Entry name
    pub name: [u8; 256],
    /// Entry attributes
    pub attr: HgfsAttr,
    /// Next entry index
    pub next_index: u32,
}

impl HgfsDirEntry {
    pub fn new() -> Self {
        Self {
            name: [0; 256],
            attr: HgfsAttr::new(),
            next_index: 0,
        }
    }
}
