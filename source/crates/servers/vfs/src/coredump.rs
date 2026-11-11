//! Core dump implementation for VFS.
//!
//! This module implements core dump functionality for generating debugging
//! information when a process crashes. It mirrors the coredump functionality
//! in Minix3's VFS server.

use common::error::Error;
use spin::Mutex;
use alloc::vec::Vec;

/// Maximum size for core dump file
pub const MAX_CORE_SIZE: usize = 64 * 1024 * 1024; // 64MB

/// Core dump flags
pub const CORE_FLAG_NONE: u32 = 0x00;
pub const CORE_FLAG_TRUNCATE: u32 = 0x01;
pub const CORE_FLAG_SKIP_HEADER: u32 = 0x02;

/// Core dump format types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreFormat {
    /// ELF core dump
    Elf,
    /// Raw memory dump
    Raw,
}

/// Core dump state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreState {
    /// No core dump in progress
    Idle,
    /// Core dump in progress
    Dumping,
    /// Core dump complete
    Complete,
    /// Core dump failed
    Failed,
}

/// Core dump entry
#[derive(Debug, Clone)]
pub struct CoreEntry {
    /// Process ID
    pub pid: u32,
    /// Process endpoint
    pub endpoint: u32,
    /// Core dump state
    pub state: CoreState,
    /// Output path
    pub path: [u8; 256],
    /// Bytes written
    pub bytes_written: usize,
    /// Error code if failed
    pub error: i32,
    /// Timestamp
    pub timestamp: u64,
}

impl CoreEntry {
    /// Create a new core entry
    pub fn new(pid: u32, endpoint: u32) -> Self {
        Self {
            pid,
            endpoint,
            state: CoreState::Idle,
            path: [0; 256],
            bytes_written: 0,
            error: 0,
            timestamp: 0,
        }
    }

    /// Set the output path
    pub fn set_path(&mut self, path: &[u8]) {
        let len = path.len().min(255);
        self.path[..len].copy_from_slice(&path[..len]);
        self.path[len] = 0;
    }

    /// Get the path as a string
    pub fn path_str(&self) -> Option<&str> {
        let end = self.path.iter().position(|&b| b == 0).unwrap_or(256);
        core::str::from_utf8(&self.path[..end]).ok()
    }

    /// Mark as dumping
    pub fn start_dump(&mut self) {
        self.state = CoreState::Dumping;
        self.bytes_written = 0;
        self.error = 0;
    }

    /// Mark as complete
    pub fn complete(&mut self) {
        self.state = CoreState::Complete;
    }

    /// Mark as failed
    pub fn fail(&mut self, err: i32) {
        self.state = CoreState::Failed;
        self.error = err;
    }
}

/// Core dump manager
pub struct CoreManager {
    /// Current core dump entry
    current: Mutex<Option<CoreEntry>>,
    /// Maximum core size
    max_size: Mutex<usize>,
    /// Default output directory
    output_dir: Mutex<[u8; 256]>,
}

impl CoreManager {
    /// Create a new core manager
    pub const fn new() -> Self {
        // Default to "/core"; the remaining bytes stay NUL.
        let mut output_dir = [0u8; 256];
        output_dir[0] = b'/';
        output_dir[1] = b'c';
        output_dir[2] = b'o';
        output_dir[3] = b'r';
        output_dir[4] = b'e';

        Self {
            current: Mutex::new(None),
            max_size: Mutex::new(MAX_CORE_SIZE),
            output_dir: Mutex::new(output_dir),
        }
    }

    /// Initialize the core manager
    pub fn init(&self) {
        common::info!("vfs: core dump manager initialized (max_size={} bytes)", MAX_CORE_SIZE);
    }

    /// Get the default output directory
    ///
    /// Returns `None` if the directory is not valid UTF-8.
    pub fn output_dir(&self) -> Option<Vec<u8>> {
        let dir = *self.output_dir.lock();
        let end = dir.iter().position(|&b| b == 0).unwrap_or(dir.len());
        if core::str::from_utf8(&dir[..end]).is_err() {
            return None;
        }
        Some(Vec::from(&dir[..end]))
    }

    /// Set the default output directory
    pub fn set_output_dir(&self, dir: &[u8]) {
        let mut output = self.output_dir.lock();
        let len = dir.len().min(255);
        output[..len].copy_from_slice(&dir[..len]);
        output[len] = 0;
    }

    /// Get the maximum core size
    pub fn max_size(&self) -> usize {
        *self.max_size.lock()
    }

    /// Set the maximum core size
    pub fn set_max_size(&self, size: usize) {
        *self.max_size.lock() = size.min(MAX_CORE_SIZE);
    }

    /// Start a core dump
    pub fn start(&self, pid: u32, endpoint: u32) -> Result<(), Error> {
        let mut current = self.current.lock();
        
        if current.is_some() {
            return Err(Error::Busy);
        }

        let mut entry = CoreEntry::new(pid, endpoint);

        // Generate default path: <output_dir>/core.<pid>
        let mut path: Vec<u8> = Vec::new();
        if let Some(dir) = self.output_dir() {
            let _ = path.extend_from_slice(&dir);
            if !path.is_empty() && path.last() != Some(&b'/') {
                let _ = path.push(b'/');
            }
        }
        let _ = path.extend_from_slice(b"core.");
        push_decimal(&mut path, pid);

        entry.set_path(&path);
        entry.start_dump();
        
        *current = Some(entry);
        
        common::info!("vfs: starting core dump for pid={} path={:?}", 
                     pid, core::str::from_utf8(&path));
        
        Ok(())
    }

    /// Write data to the core dump
    pub fn write(&self, data: &[u8]) -> Result<usize, Error> {
        let mut current = self.current.lock();
        
        if let Some(ref mut entry) = *current {
            if entry.state != CoreState::Dumping {
                return Err(Error::Inval);
            }

            let write_size = data.len().min(self.max_size().saturating_sub(entry.bytes_written));
            entry.bytes_written += write_size;
            
            // In a full implementation, we would write to the core file here
            common::debug!("vfs: core dump wrote {} bytes (total {})", write_size, entry.bytes_written);
            
            Ok(write_size)
        } else {
            Err(Error::Inval)
        }
    }

    /// Complete the core dump
    pub fn complete(&self) -> Result<(), Error> {
        let mut current = self.current.lock();
        
        if let Some(ref mut entry) = *current {
            if entry.state != CoreState::Dumping {
                return Err(Error::Inval);
            }

            entry.complete();
            
            common::info!("vfs: core dump complete for pid={} ({} bytes)", 
                         entry.pid, entry.bytes_written);
            
            *current = None;
            Ok(())
        } else {
            Err(Error::Inval)
        }
    }

    /// Abort the core dump
    pub fn abort(&self, err: i32) -> Result<(), Error> {
        let mut current = self.current.lock();
        
        if let Some(ref mut entry) = *current {
            entry.fail(err);
            
            common::warn!("vfs: core dump aborted for pid={}: error {}", entry.pid, err);
            
            *current = None;
            Ok(())
        } else {
            Err(Error::Inval)
        }
    }

    /// Check if a core dump is in progress
    pub fn is_dumping(&self) -> bool {
        let current = self.current.lock();
        current.as_ref().map_or(false, |e| e.state == CoreState::Dumping)
    }

    /// Get current core dump info
    pub fn current_info(&self) -> Option<CoreEntry> {
        self.current.lock().as_ref().cloned()
    }
}

impl Default for CoreManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Append `value` to `buf` as a decimal number, without allocating.
fn push_decimal(buf: &mut Vec<u8>, value: u32) {
    let mut digits = [0u8; 10];
    let mut n = 0;
    let mut rest = value;

    loop {
        digits[n] = b'0' + (rest % 10) as u8;
        n += 1;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }

    while n > 0 {
        n -= 1;
        let _ = buf.push(digits[n]);
    }
}

// Global core dump manager
static CORE_MANAGER: CoreManager = CoreManager::new();

/// Initialize the global core manager
pub fn init() {
    CORE_MANAGER.init();
}

/// Start a core dump for a process
pub fn start_dump(pid: u32, endpoint: u32) -> Result<(), Error> {
    CORE_MANAGER.start(pid, endpoint)
}

/// Write data to the core dump
pub fn write_dump(data: &[u8]) -> Result<usize, Error> {
    CORE_MANAGER.write(data)
}

/// Complete the core dump
pub fn complete_dump() -> Result<(), Error> {
    CORE_MANAGER.complete()
}

/// Abort the core dump
pub fn abort_dump(err: i32) -> Result<(), Error> {
    CORE_MANAGER.abort(err)
}

/// Check if core dump is enabled for a process
pub fn is_enabled(_pid: u32) -> bool {
    // In a full implementation, check process flags
    true
}

/// Enable core dump for a process
pub fn enable(_pid: u32) {
    // In a full implementation, set process flag
    common::debug!("vfs: core dump enabled for pid={}", _pid);
}

/// Disable core dump for a process
pub fn disable(_pid: u32) {
    // In a full implementation, clear process flag
    common::debug!("vfs: core dump disabled for pid={}", _pid);
}

// ============================================================================
// ELF Core Dump Support (stub)
// ============================================================================

/// ELF header for core dump
#[repr(C)]
#[derive(Debug, Default)]
pub struct Elf32Header {
    pub e_ident: [u8; 16],
    pub e_type: u16,
    pub e_machine: u16,
    pub e_version: u32,
    pub e_entry: u32,
    pub e_phoff: u32,
    pub e_shoff: u32,
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,
    pub e_phnum: u16,
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

/// Write ELF header for core dump
pub fn write_elf_header(buf: &mut [u8]) -> usize {
    if buf.len() < core::mem::size_of::<Elf32Header>() {
        return 0;
    }

    let header = Elf32Header {
        e_ident: [
            0x7f, b'E', b'L', b'F',  // magic
            1,                          // 32-bit
            1,                          // little endian
            1,                          // ELF version
            0,                          // SYSV
            0, 0, 0, 0, 0, 0, 0, 0,  // padding
        ],
        e_type: 4,     // ET_CORE
        e_machine: 3,  // EM_386
        e_version: 1,
        e_entry: 0,
        e_phoff: core::mem::size_of::<Elf32Header>() as u32,
        e_flags: 0,
        e_ehsize: core::mem::size_of::<Elf32Header>() as u16,
        e_phentsize: 32,
        e_phnum: 0,
        e_shoff: 0,
        e_shentsize: 0,
        e_shnum: 0,
        e_shstrndx: 0,
    };

    let header_bytes = unsafe {
        core::slice::from_raw_parts(
            &header as *const Elf32Header as *const u8,
            core::mem::size_of::<Elf32Header>(),
        )
    };

    buf[..header_bytes.len()].copy_from_slice(header_bytes);
    header_bytes.len()
}
