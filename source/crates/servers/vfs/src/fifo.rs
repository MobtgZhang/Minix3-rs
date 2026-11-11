//! FIFO (Named Pipe) support for VFS.
//!
//! This module implements POSIX named pipes (FIFOs) in VFS. A FIFO is a
//! named pipe - a pipe with a name in the filesystem that allows unrelated
//! processes to access it.

use spin::{Lazy, Mutex};
use crate::vnode;
use crate::pipe;
use crate::filedes;
use crate::comm::errors as errors;

/// Maximum number of FIFOs
pub const MAX_FIFOS: usize = 64;

/// FIFO open mode flags
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FifoMode {
    ReadEnd,   // O_RDONLY
    WriteEnd,  // O_WRONLY
    Both,      // O_RDWR
}

impl FifoMode {
    pub fn from_flags(flags: u32) -> Self {
        match flags & 0o3 {
            0 => FifoMode::ReadEnd,   // O_RDONLY = 0
            1 => FifoMode::WriteEnd,  // O_WRONLY = 1
            2 => FifoMode::Both,      // O_RDWR = 2
            _ => FifoMode::Both,
        }
    }
}

/// FIFO state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FifoState {
    Open,
    ReadEndClosed,
    WriteEndClosed,
    Closed,
}

/// FIFO entry in the FIFO table
#[derive(Debug, Clone)]
pub struct FifoEntry {
    pub in_use: bool,
    pub inode: u32,           // Associated inode number
    pub pipe_idx: u16,        // Associated pipe object index
    pub state: FifoState,
    pub readers: u32,         // Number of open read ends
    pub writers: u32,         // Number of open write ends
    pub mode: u32,           // FIFO mode (permissions)
    pub uid: u32,            // Owner UID
    pub gid: u32,            // Owner GID
}

impl Default for FifoEntry {
    fn default() -> Self {
        Self {
            in_use: false,
            inode: 0,
            pipe_idx: 0,
            state: FifoState::Open,
            readers: 0,
            writers: 0,
            mode: 0o640,
            uid: 0,
            gid: 0,
        }
    }
}

impl FifoEntry {
    pub fn new(inode: u32, mode: u32, uid: u32, gid: u32) -> Self {
        Self {
            in_use: true,
            inode,
            pipe_idx: 0,
            state: FifoState::Open,
            readers: 0,
            writers: 0,
            mode: mode & 0o777,
            uid,
            gid,
        }
    }

    pub fn is_read_end_open(&self) -> bool {
        self.readers > 0 && self.state != FifoState::Closed
    }

    pub fn is_write_end_open(&self) -> bool {
        self.writers > 0 && self.state != FifoState::Closed
    }

    pub fn all_closed(&self) -> bool {
        self.readers == 0 && self.writers == 0
    }

    pub fn open_read_end(&mut self) {
        self.readers += 1;
        self.state = FifoState::Open;
    }

    pub fn open_write_end(&mut self) {
        self.writers += 1;
        self.state = FifoState::Open;
    }

    pub fn close_read_end(&mut self) -> bool {
        if self.readers > 0 {
            self.readers -= 1;
        }
        if self.readers == 0 {
            self.state = FifoState::ReadEndClosed;
            // Check if write end is also closed
            if self.writers == 0 {
                self.state = FifoState::Closed;
            }
            true
        } else {
            false
        }
    }

    pub fn close_write_end(&mut self) -> bool {
        if self.writers > 0 {
            self.writers -= 1;
        }
        if self.writers == 0 {
            self.state = FifoState::WriteEndClosed;
            // Check if read end is also closed
            if self.readers == 0 {
                self.state = FifoState::Closed;
            }
            true
        } else {
            false
        }
    }
}

/// Global FIFO table
// `FifoEntry::default()` is not const; build the table lazily.
static FIFO_TABLE: Lazy<Mutex<[FifoEntry; MAX_FIFOS]>> =
    Lazy::new(|| Mutex::new(core::array::from_fn(|_| FifoEntry::default())));

/// Initialize the FIFO subsystem
pub fn init() {
    let table = FIFO_TABLE.lock();
    let count = table.iter().filter(|e| e.in_use).count();
    common::info!("vfs: fifo subsystem initialized (max fifos={}, active={})",
                  MAX_FIFOS, count);
}

// ============================================================================
// FIFO Operations
// ============================================================================

/// Create a new FIFO
///
/// # Arguments
/// * `inode` - Inode number for the FIFO
/// * `mode` - FIFO mode (permissions)
/// * `uid` - Owner UID
/// * `gid` - Owner GID
///
/// # Returns
/// * `Ok(fifo_idx)` - Index into FIFO table
/// * `Err(errno)` - Error code
pub fn create(inode: u32, mode: u32, uid: u32, gid: u32) -> Result<usize, i32> {
    let mut table = FIFO_TABLE.lock();
    
    // Find free slot
    let fifo_idx = table.iter_mut()
        .position(|e| !e.in_use)
        .ok_or(errors::EMFILE)?;
    
    // Create associated pipe
    let pipe_idx = pipe::alloc()
        .ok_or(errors::ENFILE)?;
    
    // Initialize FIFO entry
    table[fifo_idx] = FifoEntry::new(inode, mode, uid, gid);
    table[fifo_idx].pipe_idx = pipe_idx;
    
    common::info!("vfs: fifo created idx={} inode={} pipe={}", 
                  fifo_idx, inode, pipe_idx);
    
    Ok(fifo_idx)
}

/// Open a FIFO
///
/// # Arguments
/// * `fifo_idx` - FIFO index
/// * `flags` - Open flags (O_RDONLY, O_WRONLY, O_RDWR, O_NONBLOCK)
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn open(fifo_idx: usize, flags: u32) -> Result<(), i32> {
    if fifo_idx >= MAX_FIFOS {
        return Err(errors::EBADF);
    }
    
    let mut table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS || !table[fifo_idx].in_use {
        return Err(errors::EBADF);
    }
    let fifo = &mut table[fifo_idx];
    
    let mode = FifoMode::from_flags(flags);
    let nonblock = (flags & 0o4000) != 0; // O_NONBLOCK
    
    match mode {
        FifoMode::ReadEnd => {
            fifo.open_read_end();
            
            // If no writers and non-blocking, return ENXIO
            if !fifo.is_write_end_open() && nonblock {
                fifo.close_read_end();
                return Err(errors::ENXIO);
            }
            
            // If no writers and blocking, would block here
            // In a real implementation, add to wait queue
        }
        FifoMode::WriteEnd => {
            // If no readers and non-blocking, return ENXIO
            if !fifo.is_read_end_open() && nonblock {
                return Err(errors::ENXIO);
            }
            
            fifo.open_write_end();
        }
        FifoMode::Both => {
            // O_RDWR never blocks
            fifo.open_read_end();
            fifo.open_write_end();
        }
    }
    
    // Set pipe vnode for select notifications
    pipe::add_reader(fifo.pipe_idx);
    pipe::add_writer(fifo.pipe_idx);
    
    common::info!("vfs: fifo open idx={} mode={:?} readers={} writers={}",
                  fifo_idx, mode, fifo.readers, fifo.writers);
    
    Ok(())
}

/// Close a FIFO end
pub fn close(fifo_idx: usize) -> Result<(), i32> {
    if fifo_idx >= MAX_FIFOS {
        return Err(errors::EBADF);
    }
    
    let mut table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS || !table[fifo_idx].in_use {
        return Err(errors::EBADF);
    }
    let fifo = &mut table[fifo_idx];
    
    // Update pipe state
    pipe::remove_reader(fifo.pipe_idx);
    pipe::remove_writer(fifo.pipe_idx);
    
    // Close both ends
    fifo.close_read_end();
    fifo.close_write_end();
    
    // If completely closed, free the associated pipe
    if fifo.all_closed() {
        pipe::free(fifo.pipe_idx);
        fifo.in_use = false;
        common::info!("vfs: fifo closed idx={} (resources freed)", fifo_idx);
    } else {
        common::info!("vfs: fifo closed idx={} readers={} writers={}",
                      fifo_idx, fifo.readers, fifo.writers);
    }
    
    Ok(())
}

/// Read from a FIFO
pub fn read(fifo_idx: usize, buf: &mut [u8]) -> Result<usize, i32> {
    if fifo_idx >= MAX_FIFOS {
        return Err(errors::EBADF);
    }
    
    let table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS || !table[fifo_idx].in_use {
        return Err(errors::EBADF);
    }
    let fifo = &table[fifo_idx];
    
    // Read from the underlying pipe
    let n = pipe::read(fifo.pipe_idx, buf);
    
    // If no data and all writers closed, return EOF (0)
    if n == 0 && !fifo.is_write_end_open() {
        return Ok(0);
    }
    
    Ok(n)
}

/// Write to a FIFO
pub fn write(fifo_idx: usize, buf: &[u8]) -> Result<usize, i32> {
    if fifo_idx >= MAX_FIFOS {
        return Err(errors::EBADF);
    }
    
    let table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS || !table[fifo_idx].in_use {
        return Err(errors::EBADF);
    }
    let fifo = &table[fifo_idx];
    
    // If no readers, return SIGPIPE/EPIPE
    if !fifo.is_read_end_open() {
        return Err(errors::EPIPE);
    }
    
    // Write to the underlying pipe
    let n = pipe::write(fifo.pipe_idx, buf);
    
    Ok(n)
}

/// Check if FIFO can be read (has data or EOF)
pub fn can_read(fifo_idx: usize) -> bool {
    let table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS {
        return false;
    }
    
    let fifo = &table[fifo_idx];
    if !fifo.in_use {
        return false;
    }
    
    pipe::can_read(fifo.pipe_idx) || !fifo.is_write_end_open()
}

/// Check if FIFO can be written
pub fn can_write(fifo_idx: usize) -> bool {
    let table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS {
        return false;
    }
    
    let fifo = &table[fifo_idx];
    if !fifo.in_use {
        return false;
    }
    
    // Can write if there are readers and pipe has space
    fifo.is_read_end_open() && pipe::can_write(fifo.pipe_idx)
}

/// Get FIFO by inode
pub fn get_by_inode(inode: u32) -> Option<usize> {
    let table = FIFO_TABLE.lock();
    table.iter()
        .position(|e| e.in_use && e.inode == inode)
}

/// Get FIFO by pipe index
pub fn get_by_pipe(pipe_idx: u16) -> Option<usize> {
    let table = FIFO_TABLE.lock();
    table.iter()
        .position(|e| e.in_use && e.pipe_idx == pipe_idx)
}

/// Get FIFO entry
pub fn get(fifo_idx: usize) -> Option<FifoEntry> {
    let table = FIFO_TABLE.lock();
    if fifo_idx >= MAX_FIFOS {
        return None;
    }
    table[fifo_idx].clone().into()
}

// ============================================================================
// Statistics
// ============================================================================

#[derive(Debug, Default)]
pub struct FifoStats {
    pub max_fifos: usize,
    pub active: usize,
    pub total_readers: usize,
    pub total_writers: usize,
}

pub fn get_stats() -> FifoStats {
    let table = FIFO_TABLE.lock();
    let mut stats = FifoStats::default();
    stats.max_fifos = MAX_FIFOS;
    
    for fifo in table.iter() {
        if fifo.in_use {
            stats.active += 1;
            stats.total_readers += fifo.readers as usize;
            stats.total_writers += fifo.writers as usize;
        }
    }
    
    stats
}
