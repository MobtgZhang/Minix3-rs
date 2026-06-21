//! Shared Folder Implementation
//!
//! This module implements the VirtualBox Shared Folders functionality.
//! Shared folders allow files to be shared between the host and guest systems.

use common::error::Error;

/// Maximum path length
const MAX_PATH: usize = 260;
/// Maximum file size (16MB limit for VBFS)
const MAX_FILE_SIZE: usize = 16 * 1024 * 1024;

/// File mode flags
#[derive(Debug, Clone, Copy)]
pub struct FileMode {
    /// Read permission
    pub readable: bool,
    /// Write permission
    pub writable: bool,
    /// Execute permission
    pub executable: bool,
    /// Is directory
    pub is_dir: bool,
    /// Is regular file
    pub is_file: bool,
}

impl FileMode {
    pub fn new(readable: bool, writable: bool, executable: bool, is_dir: bool) -> Self {
        Self {
            readable,
            writable,
            executable,
            is_dir,
            is_file: !is_dir,
        }
    }
    
    pub fn from_mode(mode: u32) -> Self {
        Self {
            readable: (mode & 0o400) != 0,
            writable: (mode & 0o200) != 0,
            executable: (mode & 0o100) != 0,
            is_dir: (mode & 0o40000) != 0,
            is_file: (mode & 0o100000) != 0,
        }
    }
}

/// File attributes
#[derive(Debug, Clone, Copy)]
pub struct FileAttr {
    /// Size in bytes
    pub size: u64,
    /// Creation time (in seconds since epoch)
    pub ctime: u32,
    /// Modification time
    pub mtime: u32,
    /// Access time
    pub atime: u32,
    /// File mode
    pub mode: u32,
    /// Number of hard links
    pub nlink: u32,
}

impl FileAttr {
    pub fn zeroed() -> Self {
        Self {
            size: 0,
            ctime: 0,
            mtime: 0,
            atime: 0,
            mode: 0o644,
            nlink: 1,
        }
    }
}

/// Directory entry
#[repr(C)]
#[derive(Debug, Clone)]
pub struct DirEntry {
    /// Entry name
    pub name: [u8; 256],
    /// Entry type (0=unknown, 1=file, 2=directory)
    pub entry_type: u8,
    /// File attributes
    pub attr: FileAttr,
}

impl DirEntry {
    pub fn new() -> Self {
        Self {
            name: [0; 256],
            entry_type: 0,
            attr: FileAttr::zeroed(),
        }
    }
}

/// Shared Folder
#[derive(Debug)]
pub struct SharedFolder {
    /// Folder name
    name: [u8; 256],
    /// Mount point path
    mount_point: [u8; 256],
    /// Is writable
    writable: bool,
    /// Is auto-mounted
    auto_mount: bool,
    /// Last error
    last_error: Error,
}

impl SharedFolder {
    /// Create a new shared folder entry
    pub fn new(name: &[u8], mount_point: &[u8], writable: bool) -> Self {
        let mut folder = Self {
            name: [0; 256],
            mount_point: [0; 256],
            writable,
            auto_mount: false,
            last_error: Error::Ok,
        };
        
        // Copy name
        let name_len = name.len().min(255);
        folder.name[..name_len].copy_from_slice(&name[..name_len]);
        
        // Copy mount point
        let mount_len = mount_point.len().min(255);
        folder.mount_point[..mount_len].copy_from_slice(&mount_point[..mount_len]);
        
        folder
    }
    
    /// Check if folder name matches
    pub fn name_matches(&self, name: &[u8]) -> bool {
        let name_str = unsafe { core::str::from_utf8_unchecked(name) };
        let folder_name = unsafe { core::str::from_utf8_unchecked(&self.name) };
        folder_name.trim_end_matches('\0') == name_str.trim_end_matches('\0')
    }
    
    /// Get the mount point
    pub fn get_mount_point(&self) -> &[u8] {
        &self.mount_point
    }
    
    /// Check if writable
    pub fn is_writable(&self) -> bool {
        self.writable
    }
    
    /// Check if auto-mounted
    pub fn is_auto_mount(&self) -> bool {
        self.auto_mount
    }
    
    /// Set auto-mount flag
    pub fn set_auto_mount(&mut self, auto: bool) {
        self.auto_mount = auto;
    }
    
    /// Read from the shared folder
    pub fn read(&mut self, _offset: u64, _buf: &mut [u8]) -> Result<usize, Error> {
        // In a real implementation, this would:
        // 1. Send HGFS request to VirtualBox guest additions
        // 2. Wait for response
        // 3. Copy data to buffer
        
        // For now, return not supported as we need actual VirtualBox integration
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Write to the shared folder
    pub fn write(&mut self, _offset: u64, _buf: &[u8]) -> Result<usize, Error> {
        if !self.writable {
            self.last_error = Error::Perm;
            return Err(Error::Perm);
        }
        
        // In a real implementation, this would:
        // 1. Check write permissions
        // 2. Send HGFS write request
        // 3. Wait for response
        
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Read directory entries
    pub fn readdir(&mut self, _buf: &mut [u8]) -> Result<usize, Error> {
        // In a real implementation, this would query VirtualBox
        // for directory listing
        
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Get file attributes
    pub fn getattr(&mut self, _buf: &mut [u8]) -> Result<usize, Error> {
        // In a real implementation, this would get file metadata
        // from VirtualBox guest additions
        
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Get last error
    pub fn get_error(&self) -> Error {
        self.last_error
    }
}

impl Default for SharedFolder {
    fn default() -> Self {
        Self::new(b"", b"", false)
    }
}
