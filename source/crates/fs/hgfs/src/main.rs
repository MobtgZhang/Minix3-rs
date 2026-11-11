//! VMware Host-Guest File System (HGFS)
//!
//! HGFS provides access to VMware shared folders from within a guest OS.
//! It communicates with VMware Tools via the HGFS protocol.
//!
//! # Features
//!
//! - Mount VMware shared folders
//! - Read/write files in shared folders
//! - Directory listing
//! - File metadata support

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

mod sharedfolder;
mod hgfs_proto;
mod transport;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use sharedfolder::HgfsSharedFolder;
use hgfs_proto::{HgfsVersion, HgfsPacketType};

/// HGFS endpoint
pub const HGFS_ENDPOINT: Endpoint = Endpoint::new(0x52);

/// HGFS operations
const HGFS_OP_OPEN: u32 = 0x0001;
const HGFS_OP_CLOSE: u32 = 0x0002;
const HGFS_OP_READ: u32 = 0x0003;
const HGFS_OP_WRITE: u32 = 0x0004;
const HGFS_OP_READDIR: u32 = 0x0005;
const HGFS_OP_GETATTR: u32 = 0x0006;
const HGFS_OP_SETATTR: u32 = 0x0007;
const HGFS_OP_MKDIR: u32 = 0x0008;
const HGFS_OP_CREATE: u32 = 0x0009;
const HGFS_OP_REMOVE: u32 = 0x000A;
const HGFS_OP_RENAME: u32 = 0x000B;
const HGFS_OP_INIT: u32 = 0x000C;
const HGFS_OP_GET_FOLDERS: u32 = 0x000D;

/// Maximum number of open files
const MAX_OPEN_FILES: usize = 64;
/// Maximum number of shared folders
const MAX_SHARED_FOLDERS: usize = 16;

/// Open file entry
#[derive(Debug)]
struct OpenFile {
    /// Is valid
    valid: bool,
    /// Handle
    handle: u64,
    /// Folder index
    folder_idx: usize,
    /// Offset
    offset: u64,
    /// Flags
    flags: u32,
}

impl OpenFile {
    pub fn new() -> Self {
        Self {
            valid: false,
            handle: 0,
            folder_idx: 0,
            offset: 0,
            flags: 0,
        }
    }
}

/// Shared folder entry
#[derive(Debug)]
struct FolderEntry {
    /// Folder name
    name: [u8; 256],
    /// Mount point
    mount_point: [u8; 256],
    /// Is writable
    writable: bool,
}

impl FolderEntry {
    pub fn new() -> Self {
        Self {
            name: [0; 256],
            mount_point: [0; 256],
            writable: false,
        }
    }
}

/// HGFS state
struct HgfsState {
    /// Shared folders
    folders: [Option<HgfsSharedFolder>; MAX_SHARED_FOLDERS],
    /// Number of folders
    folder_count: usize,
    /// Open files
    open_files: [OpenFile; MAX_OPEN_FILES],
    /// Protocol version
    version: HgfsVersion,
    /// Is initialized
    initialized: bool,
}

impl HgfsState {
    pub fn new() -> Self {
        Self {
            folders: [None; MAX_SHARED_FOLDERS],
            folder_count: 0,
            open_files: [OpenFile::new(); MAX_OPEN_FILES],
            version: HgfsVersion::current(),
            initialized: false,
        }
    }
    
    /// Allocate a new file handle
    fn alloc_handle(&mut self) -> Option<usize> {
        for i in 0..MAX_OPEN_FILES {
            if !self.open_files[i].valid {
                self.open_files[i].valid = true;
                return Some(i);
            }
        }
        None
    }
    
    /// Free a file handle
    fn free_handle(&mut self, idx: usize) -> bool {
        if idx >= MAX_OPEN_FILES {
            return false;
        }
        self.open_files[idx].valid = false;
        true
    }
    
    /// Get open file
    fn get_file(&self, idx: usize) -> Option<&OpenFile> {
        if idx >= MAX_OPEN_FILES {
            return None;
        }
        if self.open_files[idx].valid {
            Some(&self.open_files[idx])
        } else {
            None
        }
    }
    
    /// Get mutable open file
    fn get_file_mut(&mut self, idx: usize) -> Option<&mut OpenFile> {
        if idx >= MAX_OPEN_FILES {
            return None;
        }
        if self.open_files[idx].valid {
            Some(&mut self.open_files[idx])
        } else {
            None
        }
    }
}

static mut HGFS_STATE: HgfsState = HgfsState::new();

/// Initialize HGFS
fn hgfs_init() {
    info!("hgfs: VMware Host-Guest File System initializing");
    
    unsafe {
        HGFS_STATE = HgfsState::new();
        
        // Try to connect to VMware Tools
        if connect_to_vmware() {
            HGFS_STATE.initialized = true;
            info!("hgfs: connected to VMware Tools");
            
            // Query available shared folders
            let count = query_shared_folders();
            HGFS_STATE.folder_count = count;
            info!("hgfs: found {} shared folders", count);
        } else {
            info!("hgfs: VMware Tools not detected");
        }
    }
}

/// Connect to VMware Tools
fn connect_to_vmware() -> bool {
    // In a real implementation, this would:
    // 1. Check if running in VMware
    // 2. Initialize HGFS transport channel
    // 3. Negotiate protocol version
    
    // For now, return false as HGFS requires VMware Tools
    false
}

/// Query available shared folders from VMware
fn query_shared_folders() -> usize {
    // In a real implementation, this would query VMware
    // for the list of configured shared folders
    0
}

/// Add a shared folder
fn add_shared_folder(name: &[u8], mount_point: &[u8], writable: bool) -> Option<usize> {
    unsafe {
        for i in 0..MAX_SHARED_FOLDERS {
            if HGFS_STATE.folders[i].is_none() {
                HGFS_STATE.folders[i] = Some(HgfsSharedFolder::new(
                    name, mount_point, writable
                ));
                return Some(i);
            }
        }
    }
    None
}

/// Find folder by name
fn find_folder(name: &[u8]) -> Option<usize> {
    unsafe {
        for i in 0..MAX_SHARED_FOLDERS {
            if let Some(ref folder) = HGFS_STATE.folders[i] {
                if folder.name_matches(name) {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    match call {
        HGFS_OP_INIT => {
            hgfs_init();
            reply.set_m_type(HGFS_OP_INIT);
            reply.set_u32(4, if unsafe { HGFS_STATE.initialized } { 1 } else { 0 });
        }
        
        HGFS_OP_GET_FOLDERS => {
            reply.set_m_type(HGFS_OP_GET_FOLDERS);
            reply.set_u32(4, unsafe { HGFS_STATE.folder_count as u32 });
        }
        
        HGFS_OP_OPEN => {
            let folder_idx = msg.get_u32(4) as usize;
            let path_ptr = msg.get_u32(8) as usize;
            let path_len = msg.get_u32(12) as usize;
            let flags = msg.get_u32(16);
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(HGFS_OP_OPEN);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            let path = unsafe {
                core::slice::from_raw_parts(path_ptr as *const u8, path_len)
            };
            
            if let Some(handle_idx) = unsafe { HGFS_STATE.alloc_handle() } {
                unsafe {
                    if let Some(ref mut folder) = HGFS_STATE.folders[folder_idx] {
                        match folder.open(path, flags) {
                            Ok(handle) => {
                                HGFS_STATE.open_files[handle_idx].handle = handle;
                                HGFS_STATE.open_files[handle_idx].folder_idx = folder_idx;
                                HGFS_STATE.open_files[handle_idx].flags = flags;
                                
                                reply.set_m_type(HGFS_OP_OPEN);
                                reply.set_u32(4, handle_idx as u32);
                                reply.set_u64(8, handle);
                            }
                            Err(e) => {
                                HGFS_STATE.free_handle(handle_idx);
                                reply.set_m_type(HGFS_OP_OPEN);
                                reply.set_u32(4, 0xFFFFFFFF);
                                reply.set_u32(12, e as u32);
                            }
                        }
                    } else {
                        HGFS_STATE.free_handle(handle_idx);
                        reply.set_m_type(HGFS_OP_OPEN);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(12, Error::NoEnt.errno());
                    }
                }
            } else {
                reply.set_m_type(HGFS_OP_OPEN);
                reply.set_u32(4, 0xFFFFFFFF);
                reply.set_u32(12, Error::Again.errno());
            }
        }
        
        HGFS_OP_CLOSE => {
            let file_idx = msg.get_u32(4) as usize;
            
            if let Some(mut file) = unsafe { HGFS_STATE.get_file_mut(file_idx) } {
                unsafe {
                    if let Some(ref mut folder) = HGFS_STATE.folders[file.folder_idx] {
                        match folder.close(file.handle) {
                            Ok(_) => {
                                HGFS_STATE.free_handle(file_idx);
                                reply.set_m_type(HGFS_OP_CLOSE);
                                reply.set_u32(4, 0);
                            }
                            Err(e) => {
                                reply.set_m_type(HGFS_OP_CLOSE);
                                reply.set_u32(4, e as u32);
                            }
                        }
                    } else {
                        HGFS_STATE.free_handle(file_idx);
                        reply.set_m_type(HGFS_OP_CLOSE);
                        reply.set_u32(4, Error::NoEnt.errno());
                    }
                }
            } else {
                reply.set_m_type(HGFS_OP_CLOSE);
                reply.set_u32(4, Error::Badf.errno());
            }
        }
        
        HGFS_OP_READ => {
            let file_idx = msg.get_u32(4) as usize;
            let offset = msg.get_u32(8) as u64;
            let count = msg.get_u32(12) as usize;
            let buf_ptr = msg.get_u32(16) as usize;
            
            if let Some(mut file) = unsafe { HGFS_STATE.get_file_mut(file_idx) } {
                file.offset = offset;
                
                unsafe {
                    if let Some(ref mut folder) = HGFS_STATE.folders[file.folder_idx] {
                        let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, count);
                        match folder.read(file.handle, offset, buf) {
                            Ok(n) => {
                                file.offset = offset + n as u64;
                                reply.set_m_type(HGFS_OP_READ);
                                reply.set_u32(4, n as u32);
                            }
                            Err(e) => {
                                reply.set_m_type(HGFS_OP_READ);
                                reply.set_u32(4, 0xFFFFFFFF);
                                reply.set_u32(8, e as u32);
                            }
                        }
                    } else {
                        reply.set_m_type(HGFS_OP_READ);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(8, Error::NoEnt.errno());
                    }
                }
            } else {
                reply.set_m_type(HGFS_OP_READ);
                reply.set_u32(4, 0xFFFFFFFF);
                reply.set_u32(8, Error::Badf.errno());
            }
        }
        
        HGFS_OP_WRITE => {
            let file_idx = msg.get_u32(4) as usize;
            let offset = msg.get_u32(8) as u64;
            let count = msg.get_u32(12) as usize;
            let buf_ptr = msg.get_u32(16) as usize;
            
            if let Some(mut file) = unsafe { HGFS_STATE.get_file_mut(file_idx) } {
                file.offset = offset;
                
                unsafe {
                    if let Some(ref mut folder) = HGFS_STATE.folders[file.folder_idx] {
                        let buf = core::slice::from_raw_parts(buf_ptr as *const u8, count);
                        match folder.write(file.handle, offset, buf) {
                            Ok(n) => {
                                file.offset = offset + n as u64;
                                reply.set_m_type(HGFS_OP_WRITE);
                                reply.set_u32(4, n as u32);
                            }
                            Err(e) => {
                                reply.set_m_type(HGFS_OP_WRITE);
                                reply.set_u32(4, 0xFFFFFFFF);
                                reply.set_u32(8, e as u32);
                            }
                        }
                    } else {
                        reply.set_m_type(HGFS_OP_WRITE);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(8, Error::NoEnt.errno());
                    }
                }
            } else {
                reply.set_m_type(HGFS_OP_WRITE);
                reply.set_u32(4, 0xFFFFFFFF);
                reply.set_u32(8, Error::Badf.errno());
            }
        }
        
        HGFS_OP_READDIR => {
            let folder_idx = msg.get_u32(4) as usize;
            let buf_ptr = msg.get_u32(8) as usize;
            let buf_len = msg.get_u32(12) as usize;
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(HGFS_OP_READDIR);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut folder) = HGFS_STATE.folders[folder_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, buf_len);
                    match folder.readdir(buf) {
                        Ok(n) => {
                            reply.set_m_type(HGFS_OP_READDIR);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(HGFS_OP_READDIR);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(HGFS_OP_READDIR);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno());
                }
            }
        }
        
        HGFS_OP_GETATTR => {
            let folder_idx = msg.get_u32(4) as usize;
            let buf_ptr = msg.get_u32(8) as usize;
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(HGFS_OP_GETATTR);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut folder) = HGFS_STATE.folders[folder_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, 128);
                    match folder.getattr(buf) {
                        Ok(n) => {
                            reply.set_m_type(HGFS_OP_GETATTR);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(HGFS_OP_GETATTR);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(HGFS_OP_GETATTR);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno());
                }
            }
        }
        
        HGFS_OP_MKDIR => {
            reply.set_m_type(HGFS_OP_MKDIR);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        HGFS_OP_CREATE => {
            reply.set_m_type(HGFS_OP_CREATE);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        HGFS_OP_REMOVE => {
            reply.set_m_type(HGFS_OP_REMOVE);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        HGFS_OP_RENAME => {
            reply.set_m_type(HGFS_OP_RENAME);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    
    Some(reply)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("hgfs: VMware Host-Guest File System starting (endpoint {:?})", HGFS_ENDPOINT);
    hgfs_init();
    run_server(handle)
}
