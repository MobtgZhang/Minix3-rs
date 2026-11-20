//! Per-process file descriptor table.
//!
//! This module implements the file descriptor table and open file table.

use crate::vnode;
use common::Error;
use spin::Mutex;

/// Number of processes supported
pub const NR_PROCS: usize = 256;

/// Maximum file descriptors per process
pub const OPEN_MAX: usize = 64;

/// Maximum total open files
pub const MAX_OPEN_FILES: usize = 512;

/// Maximum path length
pub const PATH_MAX: usize = 256;

/// File descriptor flags
pub const FD_CLOEXEC: u32 = 0x0001;

/// Open file flags
pub const O_NONBLOCK: u32 = 0x0800;
pub const O_CLOEXEC: u32 = 0x80000;

/// Process flags
pub const FP_NOCHECK: u32 = 0x0001;
pub const FP_SRV: u32 = 0x0002;
pub const FP_EXITING: u32 = 0x0004;
pub const FP_DONTUSE: u32 = 0x8000;

/// Filp lock (simplified - using spinlock)
pub struct FilpLock {
    _private: [u8; 0],  // Empty marker
}

impl FilpLock {
    pub fn new() -> Self {
        Self { _private: [] }
    }
}

/// One open file description (shared by dup'd fds)
#[derive(Clone)]
pub struct OpenFile {
    pub vnode_idx: u32,
    pub offset: u64,
    pub mode: u32,
    pub flags: u32,
    pub refcount: u16,
}

impl Default for OpenFile {
    fn default() -> Self {
        Self {
            vnode_idx: 0,
            offset: 0,
            mode: 0,
            flags: 0,
            refcount: 1,
        }
    }
}

/// Per-process working directory information
#[derive(Clone)]
pub struct ProcessCwd {
    pub vnode_idx: u32,
    pub path: [u8; PATH_MAX],
    pub path_len: usize,
}

impl Default for ProcessCwd {
    fn default() -> Self {
        let mut path = [0u8; PATH_MAX];
        path[0] = b'/';
        Self {
            vnode_idx: 0,
            path,
            path_len: 1,
        }
    }
}

/// Global open-file table
static OF_TABLE: Mutex<[Option<OpenFile>; MAX_OPEN_FILES]> =
    Mutex::new([const { None }; MAX_OPEN_FILES]);

/// Per-process fd tables. fd = `u16::MAX` means "free".
static FD_TABLES: Mutex<[[u16; OPEN_MAX]; NR_PROCS]> =
    Mutex::new([[u16::MAX; OPEN_MAX]; NR_PROCS]);

/// Per-process working directories
static CWD_TABLE: Mutex<[ProcessCwd; NR_PROCS]> = Mutex::new([const {
    let mut path = [0u8; PATH_MAX];
    path[0] = b'/';
    ProcessCwd {
        vnode_idx: 0,
        path,
        path_len: 1,
    }
}; NR_PROCS]);

/// Initialize the file descriptor subsystem
pub fn init() {
    common::info!("vfs: file descriptor subsystem initialized ({} procs, {} fds/proc, {} open files)", 
                  NR_PROCS, OPEN_MAX, MAX_OPEN_FILES);
}

// ============================================================================
// Open File Table Operations
// ============================================================================

/// Allocate a slot in the open file table
fn alloc_of_slot() -> Option<u16> {
    let mut of = OF_TABLE.lock();
    for (i, slot) in of.iter_mut().enumerate() {
        if slot.is_none() {
            *slot = Some(OpenFile::default());
            return Some(i as u16);
        }
    }
    None
}

fn release_open_file(table: &mut [Option<OpenFile>], index: u16) -> Option<u16> {
    let slot = table.get_mut(usize::from(index))?;
    let file = slot.as_mut()?;
    file.refcount -= 1;
    if file.refcount == 0 {
        return slot.take().map(|file| file.vnode_idx as u16);
    }
    None
}

// ============================================================================
// File Descriptor Operations
// ============================================================================

/// Open a file for a process
pub fn open(proc: usize, vnode_idx: u32, mode: u32) -> Option<(usize, u16)> {
    open_with_flags(proc, vnode_idx, mode, 0)
}

/// Open a file with flags
pub fn open_with_flags(proc: usize, vnode_idx: u32, mode: u32, flags: u32) -> Option<(usize, u16)> {
    let mut of = OF_TABLE.lock();
    let mut fd_table = FD_TABLES.lock();
    let entries = fd_table.get_mut(proc)?;
    let fd = entries.iter().position(|&idx| idx == u16::MAX)?;
    let of_idx = of.iter().position(Option::is_none)? as u16;
    of[usize::from(of_idx)] = Some(OpenFile {
        vnode_idx,
        offset: 0,
        mode: mode & 0o3,
        flags,
        refcount: 1,
    });
    entries[fd] = of_idx;
    drop(fd_table);
    drop(of);

    common::debug!("vfs: open proc={} vnode={} fd={} of_idx={}", proc, vnode_idx, fd, of_idx);
    Some((fd, of_idx))
}

/// Close an fd
pub fn close(proc: usize, fd: usize) -> bool {
    if proc >= NR_PROCS || fd >= OPEN_MAX {
        return false;
    }
    
    let released = {
        let mut of = OF_TABLE.lock();
        let mut table = FD_TABLES.lock();
        let idx = core::mem::replace(&mut table[proc][fd], u16::MAX);
        if idx == u16::MAX {
            return false;
        }
        release_open_file(of.as_mut_slice(), idx)
    };

    if let Some(index) = released {
        vnode::release(index);
    }
    true
}

/// Close file descriptor and return error if not open
pub fn close_filp(proc: usize, fd: usize) -> Result<(), i32> {
    if close(proc, fd) {
        Ok(())
    } else {
        Err(-1)
    }
}

/// Look up the open file for a process fd
pub fn get(proc: usize, fd: usize) -> Option<OpenFile> {
    let table = OF_TABLE.lock();
    let fd_table = FD_TABLES.lock();
    let index = *fd_table.get(proc)?.get(fd)?;
    table.get(usize::from(index))?.clone()
}

pub fn has_open_files(fs_ep: u32) -> bool {
    OF_TABLE.lock().iter().flatten().any(|file| {
        u16::try_from(file.vnode_idx)
            .ok()
            .and_then(vnode::get)
            .is_some_and(|node| node.fs_ep == fs_ep)
    })
}

/// Check if fd is open
pub fn is_fd_open(proc: usize, fd: usize) -> bool {
    if proc >= NR_PROCS || fd >= OPEN_MAX {
        return false;
    }
    FD_TABLES.lock()[proc][fd] != u16::MAX
}

/// Get vnode index from fd
pub fn get_vnode_idx(proc: usize, fd: usize) -> Option<u32> {
    get(proc, fd).map(|f| f.vnode_idx)
}

// ============================================================================
// File Offset Operations
// ============================================================================

/// Update the file offset
pub fn set_offset(proc: usize, fd: usize, offset: u64) -> bool {
    with_open_file_mut(proc, fd, |file| file.offset = offset).is_some()
}

/// Get the file offset
pub fn get_offset(proc: usize, fd: usize) -> Option<u64> {
    get(proc, fd).map(|f| f.offset)
}

/// Advance the file offset by a given amount
pub fn advance_offset(proc: usize, fd: usize, count: u64) -> Option<u64> {
    with_open_file_mut(proc, fd, |file| {
        file.offset = file.offset.wrapping_add(count);
        file.offset
    })
}

fn with_open_file_mut<T>(proc: usize, fd: usize, update: impl FnOnce(&mut OpenFile) -> T) -> Option<T> {
    let mut of = OF_TABLE.lock();
    let fd_table = FD_TABLES.lock();
    let index = *fd_table.get(proc)?.get(fd)?;
    of.get_mut(usize::from(index))?.as_mut().map(update)
}

// ============================================================================
// Duplicate File Descriptor Operations
// ============================================================================

/// Duplicate an fd to the first free descriptor at or above `start`.
pub fn dup_from(proc: usize, old_fd: usize, start: usize) -> Result<usize, Error> {
    let mut of = OF_TABLE.lock();
    let mut tables = FD_TABLES.lock();
    let entries = tables.get_mut(proc).ok_or(Error::BadF)?;
    let index = *entries.get(old_fd).ok_or(Error::BadF)?;
    let file = of
        .get_mut(usize::from(index))
        .and_then(Option::as_mut)
        .ok_or(Error::BadF)?;
    if start >= OPEN_MAX {
        return Err(Error::Inval);
    }
    let fd = start
        + entries[start..]
            .iter()
            .position(|&idx| idx == u16::MAX)
            .ok_or(Error::MFile)?;
    file.refcount += 1;
    entries[fd] = index;
    Ok(fd)
}

/// Duplicate fd to a specific position (like dup2)
pub fn dup2(proc: usize, old_fd: usize, new_fd: usize) -> bool {
    if proc >= NR_PROCS || old_fd >= OPEN_MAX || new_fd >= OPEN_MAX {
        return false;
    }
    
    let released = {
        let mut of = OF_TABLE.lock();
        let mut tables = FD_TABLES.lock();
        let entries = &mut tables[proc];
        let index = entries[old_fd];
        let Some(file) = of.get_mut(usize::from(index)).and_then(Option::as_mut) else {
            return false;
        };
        if entries[new_fd] == index {
            return true;
        }
        file.refcount += 1;
        let previous = core::mem::replace(&mut entries[new_fd], index);
        release_open_file(of.as_mut_slice(), previous)
    };
    if let Some(index) = released {
        vnode::release(index);
    }
    true
}

/// Duplicate fd with flags (dup3)
pub fn dup3(proc: usize, old_fd: usize, new_fd: usize, _flags: u32) -> bool {
    dup2(proc, old_fd, new_fd)
}

// ============================================================================
// FD Flags Operations
// ============================================================================

/// Set close-on-exec flag for an fd (simplified)
pub fn set_fd_cloexec(_proc: usize, _fd: usize, _enable: bool) {}

/// Check if fd has close-on-exec flag set (simplified)
pub fn is_fd_cloexec(_proc: usize, _fd: usize) -> bool {
    false
}

/// Close all fds with close-on-exec flag (simplified)
pub fn close_on_exec(_proc: usize) {}

// ============================================================================
// Working Directory Operations
// ============================================================================

/// Set the working directory for a process
pub fn set_cwd(proc: usize, vnode_idx: u32, path: &[u8]) {
    if proc >= NR_PROCS {
        return;
    }
    let mut cwd_table = CWD_TABLE.lock();
    let cwd = &mut cwd_table[proc];
    cwd.vnode_idx = vnode_idx;
    let len = path.len().min(PATH_MAX - 1);
    cwd.path[..len].copy_from_slice(&path[..len]);
    cwd.path[len] = 0;
    cwd.path_len = len;
}

/// Get the working directory vnode for a process
pub fn get_cwd(proc: usize) -> (u32, usize) {
    if proc >= NR_PROCS {
        return (0, 0);
    }
    let cwd_table = CWD_TABLE.lock();
    let cwd = &cwd_table[proc];
    (cwd.vnode_idx, cwd.path_len)
}

/// Get the working directory path for a process
pub fn get_cwd_path(proc: usize) -> Option<[u8; PATH_MAX]> {
    if proc >= NR_PROCS {
        return None;
    }
    let cwd_table = CWD_TABLE.lock();
    let cwd = &cwd_table[proc];
    Some(cwd.path)
}

// ============================================================================
// Process State Operations (simplified)
// ============================================================================

/// Set process flags (simplified)
pub fn set_proc_flags(_proc: usize, _flags: u32) {}

/// Get process flags (simplified)
pub fn get_proc_flags(_proc: usize) -> u32 {
    0
}

/// Add process flags (simplified)
pub fn add_proc_flags(_proc: usize, _flags: u32) {}

/// Remove process flags (simplified)
pub fn remove_proc_flags(_proc: usize, _flags: u32) {}

/// Set process endpoint (simplified)
pub fn set_proc_endpoint(_proc: usize, _endpoint: u32) {}

/// Get process endpoint (simplified)
pub fn get_proc_endpoint(_proc: usize) -> u32 {
    0
}

// ============================================================================
// Filp Locking Operations (simplified)
// ============================================================================

/// Lock a filp for reading
pub fn lock_filp(_of_idx: u16) {}

/// Unlock a filp from reading
pub fn unlock_filp(_of_idx: u16) {}

/// Lock a filp for writing
pub fn lock_filp_write(_of_idx: u16) {}

/// Unlock a filp from writing
pub fn unlock_filp_write(_of_idx: u16) {}

// ============================================================================
// Filp Search Operations
// ============================================================================

/// Find a filp that references the given vnode
pub fn find_filp_vnode(vnode_idx: u32) -> Option<(usize, usize)> {
    let of_table = OF_TABLE.lock();
    let fd_table = FD_TABLES.lock();
    
    for proc in 0..NR_PROCS {
        for fd in 0..OPEN_MAX {
            let of_idx = fd_table[proc][fd];
            if of_idx != u16::MAX {
                if let Some(ref f) = of_table[of_idx as usize] {
                    if f.vnode_idx == vnode_idx {
                        return Some((proc, fd));
                    }
                }
            }
        }
    }
    None
}

/// Count how many times a vnode is referenced
pub fn count_vnode_refs(vnode_idx: u32) -> usize {
    let of_table = OF_TABLE.lock();
    let mut count = 0;
    
    for slot in of_table.iter() {
        if let Some(ref f) = slot {
            if f.vnode_idx == vnode_idx {
                count += 1;
            }
        }
    }
    count
}

// ============================================================================
// Statistics
// ============================================================================

/// Get file descriptor subsystem statistics
pub fn get_stats() -> FdStats {
    let of_table = OF_TABLE.lock();
    let fd_table = FD_TABLES.lock();
    
    let mut open_files = 0;
    let mut active_procs = 0;
    let mut total_fds = 0;
    
    for slot in of_table.iter() {
        if slot.is_some() {
            open_files += 1;
        }
    }
    
    for proc in 0..NR_PROCS {
        let mut proc_fds = 0;
        for fd in 0..OPEN_MAX {
            if fd_table[proc][fd] != u16::MAX {
                proc_fds += 1;
            }
        }
        if proc_fds > 0 {
            total_fds += proc_fds;
            active_procs += 1;
        }
    }
    
    FdStats {
        max_open_files: MAX_OPEN_FILES,
        max_fds_per_proc: OPEN_MAX,
        max_procs: NR_PROCS,
        open_files,
        active_procs,
        total_fds,
    }
}

/// File descriptor statistics
#[derive(Debug, Default)]
pub struct FdStats {
    pub max_open_files: usize,
    pub max_fds_per_proc: usize,
    pub max_procs: usize,
    pub open_files: usize,
    pub active_procs: usize,
    pub total_fds: usize,
}

// ============================================================================
// Socket-related File Descriptor Operations
// ============================================================================

/// Process socket table (maps socket index to fd)
static PROC_SOCKETS: Mutex<[[Option<usize>; MAX_SOCKETS]; NR_PROCS]> =
    Mutex::new([[const { None }; MAX_SOCKETS]; NR_PROCS]);

const MAX_SOCKETS: usize = 64;

/// Open a socket as a file descriptor
pub fn open_socket(proc: usize, socket_idx: usize) -> Option<usize> {
    if proc >= NR_PROCS {
        return None;
    }

    // Find free fd
    {
        let fd_table = FD_TABLES.lock();
        for (i, slot) in fd_table[proc].iter().enumerate() {
            if *slot == u16::MAX {
                // Check if socket slot is also free
                let proc_socks = PROC_SOCKETS.lock();
                if proc_socks[proc][i].is_none() {
                    drop(fd_table);
                    // Allocate of_slot and fd
                    let of_idx = alloc_of_slot()?;
                    let mut fd_table = FD_TABLES.lock();
                    fd_table[proc][i] = of_idx;
                    let mut proc_socks = PROC_SOCKETS.lock();
                    proc_socks[proc][i] = Some(socket_idx);
                    common::debug!("vfs: open_socket proc={} socket={} fd={}", proc, socket_idx, i);
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Close a socket fd
pub fn close_socket(proc: usize, fd: usize) -> Option<usize> {
    if proc >= NR_PROCS || fd >= OPEN_MAX {
        return None;
    }

    let socket_idx = {
        let mut proc_socks = PROC_SOCKETS.lock();
        let idx = proc_socks[proc][fd];
        proc_socks[proc][fd] = None;
        idx
    };

    if socket_idx.is_some() {
        // Close the fd slot
        let of_idx = {
            let mut fd_table = FD_TABLES.lock();
            let idx = fd_table[proc][fd];
            fd_table[proc][fd] = u16::MAX;
            idx
        };

        if of_idx != u16::MAX {
            OF_TABLE.lock()[of_idx as usize] = None;
        }
    }

    socket_idx
}

/// Get socket index from fd
pub fn get_socket_idx(proc: usize, fd: usize) -> Option<usize> {
    if proc >= NR_PROCS || fd >= OPEN_MAX {
        return None;
    }
    let proc_socks = PROC_SOCKETS.lock();
    proc_socks[proc][fd]
}

/// Get fd from socket index
pub fn get_socket_fd(proc: usize, socket_idx: usize) -> Option<usize> {
    if proc >= NR_PROCS {
        return None;
    }
    let proc_socks = PROC_SOCKETS.lock();
    for (fd, sock_idx) in proc_socks[proc].iter().enumerate() {
        if *sock_idx == Some(socket_idx) {
            return Some(fd);
        }
    }
    None
}

/// Check if fd is a socket
pub fn is_socket_fd(proc: usize, fd: usize) -> bool {
    get_socket_idx(proc, fd).is_some()
}
