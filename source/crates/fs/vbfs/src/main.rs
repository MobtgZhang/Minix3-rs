//! Virtual Box Guest Additions File System (VBFS)
//!
//! VBFS provides access to VirtualBox shared folders from within a guest OS.
//! It communicates with the VirtualBox guest additions via the VirtualBox
//! Shared Folders protocol over the VirtualBox Guest Additions IPC.
//!
//! # Features
//!
//! - Mount VirtualBox shared folders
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

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use sharedfolder::SharedFolder;

/// VBFS endpoint
pub const VBFS_ENDPOINT: Endpoint = Endpoint::new(0x51);

/// VBFS operations
const VBFS_LOOKUP: u32 = 0x0001;
const VBFS_READ: u32 = 0x0002;
const VBFS_WRITE: u32 = 0x0003;
const VBFS_READDIR: u32 = 0x0004;
const VBFS_GETATTR: u32 = 0x0005;
const VBFS_SETATTR: u32 = 0x0006;
const VBFS_MKDIR: u32 = 0x0007;
const VBFS_CREATE: u32 = 0x0008;
const VBFS_REMOVE: u32 = 0x0009;
const VBFS_RMDIR: u32 = 0x000A;
const VBFS_RENAME: u32 = 0x000B;
const VBFS_INIT: u32 = 0x000C;

/// Maximum number of shared folders
const MAX_SHARED_FOLDERS: usize = 16;

/// Shared folder entry
#[derive(Debug)]
struct FolderEntry {
    /// Folder name
    name: [u8; 256],
    /// Mount point
    mount_point: [u8; 256],
    /// Is writable
    writable: bool,
    /// Is auto-mount
    auto_mount: bool,
    /// Is transient
    transient: bool,
}

impl FolderEntry {
    pub fn new() -> Self {
        Self {
            name: [0; 256],
            mount_point: [0; 256],
            writable: false,
            auto_mount: false,
            transient: false,
        }
    }
}

/// VBFS state
struct VbfsState {
    /// Shared folders
    folders: [Option<SharedFolder>; MAX_SHARED_FOLDERS],
    /// Number of folders
    folder_count: usize,
    /// Is initialized
    initialized: bool,
}

impl VbfsState {
    pub fn new() -> Self {
        Self {
            folders: [None; MAX_SHARED_FOLDERS];
            folder_count: 0,
            initialized: false,
        }
    }
}

static mut VBFS_STATE: VbfsState = VbfsState::new();

/// Initialize VBFS
fn vbfs_init() {
    info!("vbfs: VirtualBox Guest Additions file system initializing");
    
    unsafe {
        VBFS_STATE = VbfsState::new();
        
        // Try to connect to VirtualBox guest additions
        if connect_to_vbox() {
            VBFS_STATE.initialized = true;
            info!("vbfs: connected to VirtualBox guest additions");
            
            // Query available shared folders
            let count = query_shared_folders();
            VBFS_STATE.folder_count = count;
            info!("vbfs: found {} shared folders", count);
        } else {
            info!("vbfs: VirtualBox guest additions not detected");
        }
    }
}

/// Connect to VirtualBox guest additions
fn connect_to_vbox() -> bool {
    // In a real implementation, this would:
    // 1. Check if running in VirtualBox
    // 2. Initialize HGFS protocol connection
    // 3. Set up IPC channel
    
    // For now, return false as VBFS requires VirtualBox guest additions
    // to be installed and running
    false
}

/// Query available shared folders from VirtualBox
fn query_shared_folders() -> usize {
    // In a real implementation, this would query VirtualBox
    // for the list of configured shared folders
    0
}

/// Add a shared folder
fn add_shared_folder(name: &[u8], mount_point: &[u8], writable: bool) -> Option<usize> {
    unsafe {
        for i in 0..MAX_SHARED_FOLDERS {
            if VBFS_STATE.folders[i].is_none() {
                VBFS_STATE.folders[i] = Some(SharedFolder::new(
                    name, mount_point, writable
                ));
                return Some(i);
            }
        }
    }
    None
}

/// Remove a shared folder
fn remove_shared_folder(index: usize) -> bool {
    if index >= MAX_SHARED_FOLDERS {
        return false;
    }
    unsafe {
        if VBFS_STATE.folders[index].is_some() {
            VBFS_STATE.folders[index] = None;
            return true;
        }
    }
    false
}

/// Find folder by name
fn find_folder(name: &[u8]) -> Option<usize> {
    unsafe {
        for i in 0..MAX_SHARED_FOLDERS {
            if let Some(ref folder) = VBFS_STATE.folders[i] {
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
        VBFS_INIT => {
            vbfs_init();
            reply.set_m_type(VBFS_INIT);
            reply.set_u32(4, if unsafe { VBFS_STATE.initialized } { 1 } else { 0 });
        }
        
        VBFS_LOOKUP => {
            let path_ptr = msg.get_u32(4) as usize;
            let path_len = msg.get_u32(8) as usize;
            
            let path = unsafe {
                core::slice::from_raw_parts(path_ptr as *const u8, path_len)
            };
            
            if let Some(folder_idx) = find_folder(path) {
                reply.set_m_type(VBFS_LOOKUP);
                reply.set_u32(4, folder_idx as u32);
                reply.set_u32(8, 0);
            } else {
                reply.set_m_type(VBFS_LOOKUP);
                reply.set_u32(4, 0xFFFFFFFF);
                reply.set_u32(8, Error::NoEnt.errno());
            }
        }
        
        VBFS_READ => {
            let folder_idx = msg.get_u32(4) as usize;
            let offset = msg.get_u32(8) as u64;
            let count = msg.get_u32(12) as usize;
            let buf_ptr = msg.get_u32(16) as usize;
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(VBFS_READ);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut folder) = VBFS_STATE.folders[folder_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, count);
                    match folder.read(offset, buf) {
                        Ok(n) => {
                            reply.set_m_type(VBFS_READ);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(VBFS_READ);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(VBFS_READ);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno());
                }
            }
        }
        
        VBFS_WRITE => {
            let folder_idx = msg.get_u32(4) as usize;
            let offset = msg.get_u32(8) as u64;
            let count = msg.get_u32(12) as usize;
            let buf_ptr = msg.get_u32(16) as usize;
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(VBFS_WRITE);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut folder) = VBFS_STATE.folders[folder_idx] {
                    let buf = core::slice::from_raw_parts(buf_ptr as *const u8, count);
                    match folder.write(offset, buf) {
                        Ok(n) => {
                            reply.set_m_type(VBFS_WRITE);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(VBFS_WRITE);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(VBFS_WRITE);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno());
                }
            }
        }
        
        VBFS_READDIR => {
            let folder_idx = msg.get_u32(4) as usize;
            let buf_ptr = msg.get_u32(8) as usize;
            let buf_len = msg.get_u32(12) as usize;
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(VBFS_READDIR);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut folder) = VBFS_STATE.folders[folder_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, buf_len);
                    match folder.readdir(buf) {
                        Ok(n) => {
                            reply.set_m_type(VBFS_READDIR);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(VBFS_READDIR);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(VBFS_READDIR);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno());
                }
            }
        }
        
        VBFS_GETATTR => {
            let folder_idx = msg.get_u32(4) as usize;
            let buf_ptr = msg.get_u32(8) as usize;
            
            if folder_idx >= MAX_SHARED_FOLDERS {
                reply.set_m_type(VBFS_GETATTR);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut folder) = VBFS_STATE.folders[folder_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, 128);
                    match folder.getattr(buf) {
                        Ok(n) => {
                            reply.set_m_type(VBFS_GETATTR);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(VBFS_GETATTR);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(VBFS_GETATTR);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno());
                }
            }
        }
        
        VBFS_MKDIR => {
            let path_ptr = msg.get_u32(4) as usize;
            let path_len = msg.get_u32(8) as usize;
            
            let _path = unsafe {
                core::slice::from_raw_parts(path_ptr as *const u8, path_len)
            };
            
            // In VirtualBox shared folders, we can't create directories
            reply.set_m_type(VBFS_MKDIR);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        VBFS_CREATE => {
            let path_ptr = msg.get_u32(4) as usize;
            let path_len = msg.get_u32(8) as usize;
            
            let _path = unsafe {
                core::slice::from_raw_parts(path_ptr as *const u8, path_len)
            };
            
            // In VirtualBox shared folders, we can create files
            reply.set_m_type(VBFS_CREATE);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        VBFS_REMOVE => {
            let path_ptr = msg.get_u32(4) as usize;
            let path_len = msg.get_u32(8) as usize;
            
            let _path = unsafe {
                core::slice::from_raw_parts(path_ptr as *const u8, path_len)
            };
            
            // In VirtualBox shared folders, we can't delete files
            reply.set_m_type(VBFS_REMOVE);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        VBFS_RMDIR => {
            let path_ptr = msg.get_u32(4) as usize;
            let path_len = msg.get_u32(8) as usize;
            
            let _path = unsafe {
                core::slice::from_raw_parts(path_ptr as *const u8, path_len)
            };
            
            // In VirtualBox shared folders, we can't remove directories
            reply.set_m_type(VBFS_RMDIR);
            reply.set_u32(4, Error::Perm.errno());
        }
        
        VBFS_RENAME => {
            reply.set_m_type(VBFS_RENAME);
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
    info!("vbfs: VirtualBox Guest Additions file system starting (endpoint {:?})", VBFS_ENDPOINT);
    vbfs_init();
    run_server(handle)
}
