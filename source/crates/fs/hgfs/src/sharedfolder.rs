//! HGFS Shared Folder Implementation
//!
//! This module implements the VMware HGFS shared folder functionality.

use common::error::Error;

/// File attributes
#[derive(Debug, Clone, Copy)]
pub struct FileAttr {
    /// Size in bytes
    pub size: u64,
    /// Creation time
    pub ctime: u32,
    /// Modification time
    pub mtime: u32,
    /// Access time
    pub atime: u32,
    /// File mode
    pub mode: u32,
}

impl FileAttr {
    pub fn zeroed() -> Self {
        Self {
            size: 0,
            ctime: 0,
            mtime: 0,
            atime: 0,
            mode: 0o644,
        }
    }
}

/// HGFS Shared Folder
#[derive(Debug)]
pub struct HgfsSharedFolder {
    /// Folder name
    name: [u8; 256],
    /// Mount point
    mount_point: [u8; 256],
    /// Is writable
    writable: bool,
    /// Last error
    last_error: Error,
}

impl HgfsSharedFolder {
    /// Create a new shared folder entry
    pub fn new(name: &[u8], mount_point: &[u8], writable: bool) -> Self {
        let mut folder = Self {
            name: [0; 256],
            mount_point: [0; 256],
            writable,
            last_error: Error::Ok,
        };
        
        let name_len = name.len().min(255);
        folder.name[..name_len].copy_from_slice(&name[..name_len]);
        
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
    
    /// Get mount point
    pub fn get_mount_point(&self) -> &[u8] {
        &self.mount_point
    }
    
    /// Check if writable
    pub fn is_writable(&self) -> bool {
        self.writable
    }
    
    /// Open a file
    pub fn open(&mut self, _path: &[u8], _flags: u32) -> Result<u64, Error> {
        // In real implementation, would send HGFS open request to VMware Tools
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Close a file
    pub fn close(&mut self, _handle: u64) -> Result<(), Error> {
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Read from a file
    pub fn read(&mut self, _handle: u64, _offset: u64, _buf: &mut [u8]) -> Result<usize, Error> {
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Write to a file
    pub fn write(&mut self, _handle: u64, _offset: u64, _buf: &[u8]) -> Result<usize, Error> {
        if !self.writable {
            self.last_error = Error::Perm;
            return Err(Error::Perm);
        }
        
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Read directory
    pub fn readdir(&mut self, _buf: &mut [u8]) -> Result<usize, Error> {
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Get file attributes
    pub fn getattr(&mut self, _buf: &mut [u8]) -> Result<usize, Error> {
        self.last_error = Error::NoSys;
        Err(Error::NoSys)
    }
    
    /// Get last error
    pub fn get_error(&self) -> Error {
        self.last_error
    }
}

impl Default for HgfsSharedFolder {
    fn default() -> Self {
        Self::new(b"", b"", false)
    }
}
