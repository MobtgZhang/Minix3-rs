//! HGFS Protocol Implementation
//!
//! This module implements the Host-Guest File System (HGFS) protocol
//! used by VirtualBox Shared Folders.
//!
//! The HGFS protocol is a simple file transfer protocol that allows
//! the guest OS to access files on the host system.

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
    pub fn new(packet_type: HgfsPacketType, request_id: u32, payload_size: u32) -> Self {
        Self {
            packet_type: packet_type as u32,
            request_id,
            payload_size,
            flags: 0,
        }
    }
    
    pub fn get_type(&self) -> HgfsPacketType {
        HgfsPacketType::from_u32(self.packet_type)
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

/// HGFS open flags
#[derive(Debug, Clone, Copy)]
pub struct HgfsOpenFlags {
    /// Read access
    pub read: bool,
    /// Write access
    pub write: bool,
    /// Create file
    pub create: bool,
    /// Create directory
    pub create_dir: bool,
    /// Truncate
    pub truncate: bool,
    /// Append
    pub append: bool,
    /// Synchronous I/O
    pub sync: bool,
    /// Non-blocking
    pub nonblock: bool,
}

impl HgfsOpenFlags {
    pub fn new(read: bool, write: bool, create: bool) -> Self {
        Self {
            read,
            write,
            create,
            create_dir: false,
            truncate: false,
            append: false,
            sync: false,
            nonblock: false,
        }
    }
    
    pub fn from_u32(flags: u32) -> Self {
        Self {
            read: (flags & 0x0001) != 0,
            write: (flags & 0x0002) != 0,
            create: (flags & 0x0004) != 0,
            create_dir: (flags & 0x0008) != 0,
            truncate: (flags & 0x0010) != 0,
            append: (flags & 0x0020) != 0,
            sync: (flags & 0x0040) != 0,
            nonblock: (flags & 0x0080) != 0,
        }
    }
    
    pub fn to_u32(&self) -> u32 {
        let mut flags = 0u32;
        if self.read { flags |= 0x0001; }
        if self.write { flags |= 0x0002; }
        if self.create { flags |= 0x0004; }
        if self.create_dir { flags |= 0x0008; }
        if self.truncate { flags |= 0x0010; }
        if self.append { flags |= 0x0020; }
        if self.sync { flags |= 0x0040; }
        if self.nonblock { flags |= 0x0080; }
        flags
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
    /// Hidden flag
    pub hidden: bool,
    /// System flag
    pub system: bool,
    /// Directory flag
    pub directory: bool,
    /// Archive flag
    pub archive: bool,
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
            hidden: false,
            system: false,
            directory: false,
            archive: false,
        }
    }
    
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    
    pub fn is_file(&self) -> bool {
        !self.directory
    }
}

/// HGFS request for open
#[repr(C)]
#[derive(Debug, Clone)]
pub struct HgfsRequestOpen {
    /// Path name
    pub path: [u8; 260],
    /// Open flags
    pub flags: u32,
    /// Mode for new file
    pub mode: u32,
}

impl HgfsRequestOpen {
    pub fn new(path: &[u8], flags: HgfsOpenFlags, mode: u32) -> Self {
        let mut req = Self {
            path: [0; 260],
            flags: flags.to_u32(),
            mode,
        };
        
        let path_len = path.len().min(259);
        req.path[..path_len].copy_from_slice(&path[..path_len]);
        req
    }
}

/// HGFS reply for open
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsReplyOpen {
    /// File handle
    pub handle: u64,
    /// File attributes
    pub attr: HgfsAttr,
    /// Result code
    pub result: i32,
}

impl HgfsReplyOpen {
    pub fn success(handle: u64, attr: HgfsAttr) -> Self {
        Self {
            handle,
            attr,
            result: 0,
        }
    }
    
    pub fn error(err: i32) -> Self {
        Self {
            handle: 0,
            attr: HgfsAttr::new(),
            result: err,
        }
    }
}

/// HGFS request for read
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsRequestRead {
    /// File handle
    pub handle: u64,
    /// Offset
    pub offset: u64,
    /// Bytes to read
    pub size: u32,
}

impl HgfsRequestRead {
    pub fn new(handle: u64, offset: u64, size: u32) -> Self {
        Self {
            handle,
            offset,
            size,
        }
    }
}

/// HGFS reply for read
#[repr(C)]
#[derive(Debug, Clone)]
pub struct HgfsReplyRead {
    /// Number of bytes read
    pub size: u32,
    /// Data (variable length)
    pub data: [u8; 1],
}

impl HgfsReplyRead {
    pub fn new(size: u32) -> Self {
        Self {
            size,
            data: [0; 1],
        }
    }
}

/// HGFS request for write
#[repr(C)]
#[derive(Debug, Clone)]
pub struct HgfsRequestWrite {
    /// File handle
    pub handle: u64,
    /// Offset
    pub offset: u64,
    /// Bytes to write
    pub size: u32,
    /// Data (variable length)
    pub data: [u8; 1],
}

impl HgfsRequestWrite {
    pub fn new(handle: u64, offset: u64, size: u32) -> Self {
        Self {
            handle,
            offset,
            size,
            data: [0; 1],
        }
    }
}

/// HGFS reply for write
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsReplyWrite {
    /// Number of bytes written
    pub size: u32,
    /// Result code
    pub result: i32,
}

impl HgfsReplyWrite {
    pub fn success(size: u32) -> Self {
        Self {
            size,
            result: 0,
        }
    }
    
    pub fn error(err: i32) -> Self {
        Self {
            size: 0,
            result: err,
        }
    }
}

/// HGFS request for getattr
#[repr(C)]
#[derive(Debug, Clone)]
pub struct HgfsRequestGetattr {
    /// Path name
    pub path: [u8; 260],
}

impl HgfsRequestGetattr {
    pub fn new(path: &[u8]) -> Self {
        let mut req = Self {
            path: [0; 260],
        };
        
        let path_len = path.len().min(259);
        req.path[..path_len].copy_from_slice(&path[..path_len]);
        req
    }
}

/// HGFS reply for getattr
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsReplyGetattr {
    /// File attributes
    pub attr: HgfsAttr,
    /// Result code
    pub result: i32,
}

impl HgfsReplyGetattr {
    pub fn success(attr: HgfsAttr) -> Self {
        Self {
            attr,
            result: 0,
        }
    }
    
    pub fn error(err: i32) -> Self {
        Self {
            attr: HgfsAttr::new(),
            result: err,
        }
    }
}

/// HGFS request for readdir
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HgfsRequestReaddir {
    /// Directory handle
    pub handle: u64,
    /// Starting index
    pub index: u32,
    /// Buffer size
    pub size: u32,
}

impl HgfsRequestReaddir {
    pub fn new(handle: u64, index: u32, size: u32) -> Self {
        Self {
            handle,
            index,
            size,
        }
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
        // HGFS version 3.0
        Self::new(3, 0)
    }
    
    pub fn to_u32(&self) -> u32 {
        ((self.major as u32) << 16) | (self.minor as u32)
    }
}
