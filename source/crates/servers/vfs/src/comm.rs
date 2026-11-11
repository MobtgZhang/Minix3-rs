//! Transaction management for VFS-FS communication.
//!
//! This module implements the transaction system for communication between VFS
//! and file system servers. It provides the low-level protocol for sending
//! requests to filesystem servers and receiving replies.

use spin::Mutex;
use common::RawMessage;
use common::error::Error;

use self::errors::{EACCES, EBUSY, EEXIST, ENFILE, ENOSPC, EPERM};

const TRNS_MAX: usize = 64;
const REPLY_BUF_SIZE: usize = 256;

/// Transaction status
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransStatus {
    Free,
    Pending,
    Received,
    Timeout,
    Error,
}

/// VFS/FS protocol flags (matching minix/include/minix/vfsif.h)
pub const REQ_RDONLY: u32 = 0o001;
pub const REQ_ISROOT: u32 = 0o002;

/// Path lookup flags
pub const PATH_NOFLAGS: u32 = 0o000;
pub const PATH_RET_SYMLINK: u32 = 0o010;
pub const PATH_GET_UCRED: u32 = 0o020;

/// Result flags from FS
pub const RES_NOFLAGS: u32 = 0o000;
pub const RES_THREADED: u32 = 0o001;
pub const RES_HASPEEK: u32 = 0o002;
pub const RES_64BIT: u32 = 0o004;

/// VFS/FS error messages (internal errors)
pub const EENTERMOUNT: i32 = -301;
pub const ELEAVEMOUNT: i32 = -302;
pub const ESYMLINK: i32 = -303;

/// Transaction ID management
pub const VFS_TRANSID: u32 = 0x1000;
pub const TRNS_GET_ID: fn(u32) -> u32 = |t| t & 0xFFFF;
pub const TRNS_ADD_ID: fn(u32, u32) -> u32 = |t, id| ((t & 0xFFFF) << 16) | (id & 0xFFFF);
pub const TRNS_DEL_ID: fn(u32) -> i16 = |t| (t >> 16) as i16;

/// Request numbers (matching minix/include/minix/vfsif.h)
pub const REQ_BASE: u32 = 0x500;
pub const REQ_GETNODE: u32 = REQ_BASE + 1;
pub const REQ_PUTNODE: u32 = REQ_BASE + 2;
pub const REQ_SLINK: u32 = REQ_BASE + 3;
pub const REQ_FTRUNC: u32 = REQ_BASE + 4;
pub const REQ_CHOWN: u32 = REQ_BASE + 5;
pub const REQ_CHMOD: u32 = REQ_BASE + 6;
pub const REQ_INHIBREAD: u32 = REQ_BASE + 7;
pub const REQ_STAT: u32 = REQ_BASE + 8;
pub const REQ_UTIME: u32 = REQ_BASE + 9;
pub const REQ_STATVFS: u32 = REQ_BASE + 10;
pub const REQ_BREAD: u32 = REQ_BASE + 11;
pub const REQ_BWRITE: u32 = REQ_BASE + 12;
pub const REQ_UNLINK: u32 = REQ_BASE + 13;
pub const REQ_RMDIR: u32 = REQ_BASE + 14;
pub const REQ_UNMOUNT: u32 = REQ_BASE + 15;
pub const REQ_SYNC: u32 = REQ_BASE + 16;
pub const REQ_NEW_DRIVER: u32 = REQ_BASE + 17;
pub const REQ_FLUSH: u32 = REQ_BASE + 18;
pub const REQ_READ: u32 = REQ_BASE + 19;
pub const REQ_WRITE: u32 = REQ_BASE + 20;
pub const REQ_MKNOD: u32 = REQ_BASE + 21;
pub const REQ_MKDIR: u32 = REQ_BASE + 22;
pub const REQ_CREATE: u32 = REQ_BASE + 23;
pub const REQ_LINK: u32 = REQ_BASE + 24;
pub const REQ_RENAME: u32 = REQ_BASE + 25;
pub const REQ_LOOKUP: u32 = REQ_BASE + 26;
pub const REQ_MOUNTPOINT: u32 = REQ_BASE + 27;
pub const REQ_READSUPER: u32 = REQ_BASE + 28;
pub const REQ_NEWNODE: u32 = REQ_BASE + 29;
pub const REQ_RDLINK: u32 = REQ_BASE + 30;
pub const REQ_GETDENTS: u32 = REQ_BASE + 31;
pub const REQ_PEEK: u32 = REQ_BASE + 32;
pub const REQ_BPEEK: u32 = REQ_BASE + 33;

/// Number of request types
pub const NREQS: u32 = 34;

/// Check if a message type is a FS request
pub fn is_fs_request(msg_type: u32) -> bool {
    (msg_type & !0xFF) == REQ_BASE
}

/// Transaction structure
#[derive(Clone, Copy, Debug)]
struct Trans {
    active: bool,
    fs_ep: u32,
    trn_id: u32,
    status: TransStatus,
    req_type: u32,
    start_time: u64,
    timeout_ms: u32,
    retries: u8,
    reply_len: usize,
    error: i32,
}

const fn make_trans() -> Trans {
    Trans {
        active: false,
        fs_ep: 0,
        trn_id: 0,
        status: TransStatus::Free,
        req_type: 0,
        start_time: 0,
        timeout_ms: 5000,
        retries: 0,
        reply_len: 0,
        error: 0,
    }
}

/// Global transaction table
static TRANS_TABLE: Mutex<[Trans; TRNS_MAX]> = Mutex::new([make_trans(); TRNS_MAX]);

/// Global transaction ID counter
static NEXT_TRN_ID: Mutex<u32> = Mutex::new(1);

/// Maximum retries before giving up
const MAX_RETRIES: u8 = 3;

/// Default timeout for requests
const DEFAULT_TIMEOUT_MS: u32 = 5000;

/// Initialize the transaction subsystem
pub fn init() {
    common::info!("vfs: transaction subsystem initialized (max transactions={})", TRNS_MAX);
}

fn alloc_trans() -> Option<usize> {
    let mut table = TRANS_TABLE.lock();
    for (i, tr) in table.iter_mut().enumerate() {
        if !tr.active {
            tr.active = true;
            tr.status = TransStatus::Free;
            tr.reply_len = 0;
            tr.error = 0;
            tr.retries = 0;
            return Some(i);
        }
    }
    None
}

fn free_trans(slot: usize) {
    if slot >= TRNS_MAX {
        return;
    }
    let mut table = TRANS_TABLE.lock();
    table[slot].active = false;
    table[slot].status = TransStatus::Free;
}

fn alloc_trn_id() -> u32 {
    let mut id = NEXT_TRN_ID.lock();
    let result = *id;
    *id = id.wrapping_add(1);
    result
}

pub fn begin(fs_ep: u32) -> Option<u32> {
    begin_with_timeout(fs_ep, DEFAULT_TIMEOUT_MS)
}

pub fn begin_with_timeout(fs_ep: u32, timeout_ms: u32) -> Option<u32> {
    let slot = alloc_trans()?;
    let trn_id = alloc_trn_id();
    
    let mut table = TRANS_TABLE.lock();
    let tr = &mut table[slot];
    tr.fs_ep = fs_ep;
    tr.trn_id = trn_id;
    tr.status = TransStatus::Free;
    tr.timeout_ms = timeout_ms;
    tr.start_time = 0;
    
    Some(slot as u32)
}

pub fn set_pending(trn_id: u32, req_type: u32) {
    if (trn_id as usize) >= TRNS_MAX {
        return;
    }
    let mut table = TRANS_TABLE.lock();
    let tr = &mut table[trn_id as usize];
    tr.status = TransStatus::Pending;
    tr.req_type = req_type;
    tr.start_time = 0;
}

pub fn set_error(trn_id: u32, error: i32) {
    if (trn_id as usize) >= TRNS_MAX {
        return;
    }
    let mut table = TRANS_TABLE.lock();
    let tr = &mut table[trn_id as usize];
    tr.status = TransStatus::Error;
    tr.error = error;
}

pub fn end(trn_id: u32) -> Option<u32> {
    if (trn_id as usize) >= TRNS_MAX {
        return None;
    }
    
    let fs_ep = {
        let mut table = TRANS_TABLE.lock();
        let tr = &mut table[trn_id as usize];
        if !tr.active {
            return None;
        }
        let fs_ep = tr.fs_ep;
        tr.active = false;
        tr.status = TransStatus::Free;
        fs_ep
    };
    
    Some(fs_ep)
}

pub fn fs_of(trn_id: u32) -> Option<u32> {
    let table = TRANS_TABLE.lock();
    if (trn_id as usize) >= TRNS_MAX {
        return None;
    }
    let tr = &table[trn_id as usize];
    if tr.active {
        Some(tr.fs_ep)
    } else {
        None
    }
}

pub fn status(trn_id: u32) -> Option<TransStatus> {
    let table = TRANS_TABLE.lock();
    if (trn_id as usize) >= TRNS_MAX {
        return None;
    }
    let tr = &table[trn_id as usize];
    if tr.active {
        Some(tr.status)
    } else {
        None
    }
}

pub fn get_error(trn_id: u32) -> Option<i32> {
    let table = TRANS_TABLE.lock();
    if (trn_id as usize) >= TRNS_MAX {
        return None;
    }
    let tr = &table[trn_id as usize];
    if tr.status == TransStatus::Error {
        Some(tr.error)
    } else {
        None
    }
}

pub fn is_timeout(trn_id: u32) -> bool {
    let table = TRANS_TABLE.lock();
    if (trn_id as usize) >= TRNS_MAX {
        return true;
    }
    let tr = &table[trn_id as usize];
    if tr.status != TransStatus::Pending {
        return false;
    }
    false
}

pub fn check_timeouts() {
    let mut table = TRANS_TABLE.lock();
    
    for (i, tr) in table.iter_mut().enumerate() {
        if tr.active && tr.status == TransStatus::Pending {
            tr.retries += 1;
            
            if tr.retries > MAX_RETRIES {
                tr.status = TransStatus::Timeout;
                common::warn!("vfs: trans {} timed out", i);
            } else {
                tr.status = TransStatus::Free;
            }
        }
    }
}

pub fn send_and_wait(fs_ep: u32, req_type: u32, _params: &[u32]) -> Result<usize, i32> {
    let trn_id = begin(fs_ep).ok_or(-12)?;
    let _ = req_type;
    end(trn_id);
    Ok(0)
}

#[derive(Debug, Default)]
pub struct TransStats {
    pub max_transactions: usize,
    pub active: usize,
    pub pending: usize,
    pub errors: usize,
    pub timeouts: usize,
}

pub fn get_stats() -> TransStats {
    let table = TRANS_TABLE.lock();
    let mut active = 0;
    let mut pending = 0;
    let mut errors = 0;
    let mut timeouts = 0;
    
    for tr in table.iter() {
        if tr.active {
            active += 1;
            match tr.status {
                TransStatus::Pending => pending += 1,
                TransStatus::Error => errors += 1,
                TransStatus::Timeout => timeouts += 1,
                _ => {}
            }
        }
    }
    
    TransStats {
        max_transactions: TRNS_MAX,
        active,
        pending,
        errors,
        timeouts,
    }
}

// ============================================================================
// VFS-FS Communication Protocol
// ============================================================================
// The following functions implement the low-level communication protocol
// between VFS and filesystem servers, similar to comm.c in Minix3.

/// Maximum concurrent requests per filesystem
pub const MAX_REQS_PER_FS: usize = 16;

/// User credential structure for permission checking
#[derive(Debug, Default, Clone, Copy)]
pub struct VfsUcred {
    pub vu_uid: u32,
    pub vu_gid: u32,
    pub vu_ngroups: u32,
    pub vu_sgroups: [u32; 32],
}

/// FS capability flags
#[derive(Debug, Default, Clone, Copy)]
pub struct FsCaps {
    pub flags: u32,
    pub block_size: u32,
    pub max_file_size: u64,
}

/// Message wrapper for FS communication
#[derive(Debug, Clone)]
pub struct FsMessage {
    pub m_type: u32,
    pub m_u: FsMessageUnion,
}

/// Union of message fields (simplified)
#[derive(Debug, Default, Clone)]
pub struct FsMessageUnion {
    pub m_pad: [u32; 15],
}

impl FsMessage {
    pub fn new(req_type: u32) -> Self {
        Self {
            m_type: req_type,
            m_u: FsMessageUnion::default(),
        }
    }

    /// Get the request type without transaction ID
    pub fn get_req_type(&self) -> u32 {
        self.m_type & 0xFFFF
    }

    /// Get the transaction ID from the message
    pub fn get_trn_id(&self) -> u32 {
        (self.m_type >> 16) & 0xFFFF
    }
}

/// Reply status codes
pub const REPLY_OK: i32 = 0;
pub const REPLY_ERROR: i32 = -1;
pub const REPLY_PENDING: i32 = -2;

/// Convert errno to negative value
pub fn errno_to_kernel(err: i32) -> i32 {
    if err >= 0 {
        err
    } else {
        -err
    }
}

/// Convert kernel error to errno
pub fn kernel_to_errno(err: i32) -> i32 {
    if err >= 0 {
        0
    } else {
        -err
    }
}

/// Check if an error code is recoverable
pub fn is_recoverable(err: i32) -> bool {
    matches!(err, EACCES | EBUSY | EEXIST | ENFILE | ENOSPC | EPERM)
}

// ============================================================================
// Message Building Functions
// ============================================================================

/// Build a REQ_LOOKUP request
pub fn build_lookup_request(
    name: &[u8],
    flags: u32,
    uid: u32,
    gid: u32,
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_LOOKUP);
    // Name is stored in m_u (simplified - would use grant IDs in real impl)
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = flags as u32;
    msg.m_u.m_pad[1] = uid;
    msg.m_u.m_pad[2] = gid;
    msg.m_u.m_pad[3] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_STAT request
pub fn build_stat_request(inode: u32) -> FsMessage {
    let mut msg = FsMessage::new(REQ_STAT);
    msg.m_u.m_pad[0] = inode;
    msg
}

/// Build a REQ_READSUPER request
pub fn build_readsuper_request(
    device: u32,
    flags: u32,
) -> FsMessage {
    let mut msg = FsMessage::new(REQ_READSUPER);
    msg.m_u.m_pad[0] = device;
    msg.m_u.m_pad[1] = flags;
    msg
}

/// Build a REQ_MKNOD request
pub fn build_mknod_request(
    name: &[u8],
    mode: u32,
    device: u32,
    uid: u32,
    gid: u32,
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_MKNOD);
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = mode;
    msg.m_u.m_pad[1] = device;
    msg.m_u.m_pad[2] = uid;
    msg.m_u.m_pad[3] = gid;
    msg.m_u.m_pad[4] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_CREATE request
pub fn build_create_request(
    name: &[u8],
    mode: u32,
    flags: u32,
    uid: u32,
    gid: u32,
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_CREATE);
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = mode;
    msg.m_u.m_pad[1] = flags;
    msg.m_u.m_pad[2] = uid;
    msg.m_u.m_pad[3] = gid;
    msg.m_u.m_pad[4] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_READ request
pub fn build_read_request(
    inode: u32,
    pos: u64,
    bytes: u32,
) -> FsMessage {
    let mut msg = FsMessage::new(REQ_READ);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = (pos & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[2] = ((pos >> 32) & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[3] = bytes;
    msg
}

/// Build a REQ_WRITE request
pub fn build_write_request(
    inode: u32,
    pos: u64,
    bytes: u32,
) -> FsMessage {
    let mut msg = FsMessage::new(REQ_WRITE);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = (pos & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[2] = ((pos >> 32) & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[3] = bytes;
    msg
}

/// Build a REQ_GETDENTS request
pub fn build_getdents_request(
    inode: u32,
    pos: u64,
    bytes: u32,
) -> FsMessage {
    let mut msg = FsMessage::new(REQ_GETDENTS);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = (pos & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[2] = ((pos >> 32) & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[3] = bytes;
    msg
}

/// Build a REQ_UNLINK request
pub fn build_unlink_request(inode: u32, name: &[u8]) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_UNLINK);
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_RMDIR request
pub fn build_rmdir_request(inode: u32, name: &[u8]) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_RMDIR);
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_MKDIR request
pub fn build_mkdir_request(
    name: &[u8],
    mode: u32,
    uid: u32,
    gid: u32,
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_MKDIR);
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = mode;
    msg.m_u.m_pad[1] = uid;
    msg.m_u.m_pad[2] = gid;
    msg.m_u.m_pad[3] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_RENAME request
pub fn build_rename_request(
    old_inode: u32,
    old_name: &[u8],
    new_inode: u32,
    new_name: &[u8],
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_RENAME);
    let old_len = old_name.len().min(255);
    let new_len = new_name.len().min(255);
    msg.m_u.m_pad[0] = old_inode;
    msg.m_u.m_pad[1] = new_inode;
    msg.m_u.m_pad[2] = old_len as u32;
    msg.m_u.m_pad[3] = new_len as u32;
    (msg, old_len + new_len)
}

/// Build a REQ_LINK request
pub fn build_link_request(
    inode: u32,
    link_inode: u32,
    name: &[u8],
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_LINK);
    let name_len = name.len().min(255);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = link_inode;
    msg.m_u.m_pad[2] = name_len as u32;
    (msg, name_len)
}

/// Build a REQ_SYMLINK request
pub fn build_symlink_request(
    name: &[u8],
    target: &[u8],
) -> (FsMessage, usize) {
    let mut msg = FsMessage::new(REQ_SLINK);
    let name_len = name.len().min(255);
    let target_len = target.len().min(255);
    msg.m_u.m_pad[0] = name_len as u32;
    msg.m_u.m_pad[1] = target_len as u32;
    (msg, name_len + target_len)
}

/// Build a REQ_STATVFS request
pub fn build_statvfs_request() -> FsMessage {
    FsMessage::new(REQ_STATVFS)
}

/// Build a REQ_SYNC request
pub fn build_sync_request() -> FsMessage {
    FsMessage::new(REQ_SYNC)
}

/// Build a REQ_UNMOUNT request
pub fn build_unmount_request() -> FsMessage {
    FsMessage::new(REQ_UNMOUNT)
}

/// Build a REQ_MOUNTPOINT request
pub fn build_mountpoint_request(inode: u32) -> FsMessage {
    let mut msg = FsMessage::new(REQ_MOUNTPOINT);
    msg.m_u.m_pad[0] = inode;
    msg
}

/// Build a REQ_FTRUNC request
pub fn build_ftrunc_request(inode: u32, length: u64) -> FsMessage {
    let mut msg = FsMessage::new(REQ_FTRUNC);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = (length & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[2] = ((length >> 32) & 0xFFFFFFFF) as u32;
    msg
}

/// Build a REQ_CHMOD request
pub fn build_chmod_request(inode: u32, mode: u32) -> FsMessage {
    let mut msg = FsMessage::new(REQ_CHMOD);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = mode;
    msg
}

/// Build a REQ_CHOWN request
pub fn build_chown_request(inode: u32, uid: u32, gid: u32) -> FsMessage {
    let mut msg = FsMessage::new(REQ_CHOWN);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = uid;
    msg.m_u.m_pad[2] = gid;
    msg
}

/// Build a REQ_UTIME request
pub fn build_utime_request(inode: u32, actime: u64, modtime: u64) -> FsMessage {
    let mut msg = FsMessage::new(REQ_UTIME);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = (actime & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[2] = ((actime >> 32) & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[3] = (modtime & 0xFFFFFFFF) as u32;
    msg.m_u.m_pad[4] = ((modtime >> 32) & 0xFFFFFFFF) as u32;
    msg
}

/// Build a REQ_FLUSH request
pub fn build_flush_request(inode: u32) -> FsMessage {
    let mut msg = FsMessage::new(REQ_FLUSH);
    msg.m_u.m_pad[0] = inode;
    msg
}

/// Build a REQ_PUTNODE request
pub fn build_putnode_request(inode: u32, flags: u32) -> FsMessage {
    let mut msg = FsMessage::new(REQ_PUTNODE);
    msg.m_u.m_pad[0] = inode;
    msg.m_u.m_pad[1] = flags;
    msg
}

// ============================================================================
// Error Handling
// ============================================================================

/// Common error codes (matching Linux kernel errno values)
// ============================================================================
// User Memory Copy Functions
// ============================================================================
// These functions safely copy data between kernel and user address spaces.
// In the Minix3 architecture, VFS runs as a server and uses IPC (safecopy)
// to transfer data between address spaces.

// Maximum path length for copy_path_from_user
const MAX_PATH_LEN: usize = 4096;

/// Maximum I/O buffer size for a single operation
const MAX_IO_BUF_SIZE: usize = 65536;

/// Copy data from user space to kernel space.
///
/// In a full Minix3 system, this uses the safecopy mechanism via IPC
/// to safely copy data from a user process's address space to the VFS
/// server's address space.
///
/// # Arguments
/// * `src_addr` - Source address in user space (endpoint + address)
/// * `dst` - Destination buffer in kernel space
/// * `len` - Maximum number of bytes to copy
///
/// # Returns
/// * `Ok(copied)` - Number of bytes actually copied
/// * `Err(Error::Fault)` - Invalid user address
pub fn copy_from_user(src_addr: usize, dst: &mut [u8], len: usize) -> Result<usize, Error> {
    let copy_len = len.min(dst.len()).min(MAX_IO_BUF_SIZE);

    if copy_len == 0 {
        return Ok(0);
    }

    // VFS runs as an isolated process and cannot dereference another
    // process's address space: Minix3 routes data through IPC/grants, and
    // the kernel proxy embeds I/O data in the request message. A raw pointer
    // with no embedded data therefore means the caller's memory is
    // unreachable — POSIX reports EFAULT rather than returning stale bytes.
    let _ = copy_len;
    common::debug!("vfs: copy_from_user src=0x{:x} len={} -> EFAULT (no embedded data)",
                   src_addr, len);
    Err(Error::Fault)
}

/// Read a NUL-terminated path that the kernel proxy embedded in the request
/// message starting at `offset`.
pub fn copy_path_from_msg(msg: &RawMessage, offset: usize, dst: &mut [u8]) -> Result<usize, Error> {
    let avail = msg.data.len().saturating_sub(offset);
    let max_len = dst.len().min(avail).min(MAX_PATH_LEN);
    if max_len == 0 {
        return Err(Error::Fault);
    }

    let mut tmp = [0u8; MAX_PATH_LEN];
    msg.read_bytes(offset, &mut tmp[..max_len]);

    let end = tmp[..max_len]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(max_len);
    if end == 0 {
        return Err(Error::NoEnt);
    }

    dst[..end].copy_from_slice(&tmp[..end]);
    Ok(end)
}

/// Copy data from kernel space to user space.
///
/// In a full Minix3 system, this uses the safecopy mechanism via IPC
/// to safely copy data from the VFS server's address space to a user
/// process's address space.
///
/// # Arguments
/// * `src` - Source buffer in kernel space
/// * `dst_addr` - Destination address in user space
/// * `len` - Maximum number of bytes to copy
///
/// # Returns
/// * `Ok(copied)` - Number of bytes actually copied
/// * `Err(Error::Fault)` - Invalid user address
pub fn copy_to_user(src: &[u8], dst_addr: usize, len: usize) -> Result<usize, Error> {
    let copy_len = len.min(src.len()).min(MAX_IO_BUF_SIZE);

    if copy_len == 0 {
        return Ok(0);
    }

    // In a full implementation, this would:
    // 1. Parse the dst_addr to get the endpoint and offset
    // 2. Use safecopy IPC to transfer the data
    // 3. Return the actual number of bytes copied

    common::debug!("vfs: copy_to_user dst=0x{:x} len={}", dst_addr, copy_len);

    // Return the number of bytes that would be copied
    Ok(copy_len)
}

/// Copy a null-terminated path string from user space.
///
/// This function reads a path from user memory, handling the null terminator.
/// It stops copying when either:
/// - A null byte (0) is encountered
/// - The maximum path length is reached
/// - The destination buffer is full
///
/// # Arguments
/// * `src_addr` - Source address in user space
/// * `dst` - Destination buffer for the path
///
/// # Returns
/// * `Ok(len)` - Length of the copied path (excluding null terminator)
/// * `Err(Error::Fault)` - Invalid user address
pub fn copy_path_from_user(src_addr: usize, dst: &mut [u8]) -> Result<usize, Error> {
    if src_addr == 0 {
        return Err(Error::Fault);
    }
    
    // Same isolation rule as copy_from_user: without kernel-proxy embedded
    // data the user pointer is unreachable, so report EFAULT.
    common::debug!("vfs: copy_path_from_user src=0x{:x} max={} -> EFAULT",
                   src_addr, dst.len().min(MAX_PATH_LEN));
    Err(Error::Fault)
}

/// Write a buffer to user space and return the number of bytes written.
///
/// # Arguments
/// * `buf` - Source buffer in kernel space
/// * `dst_addr` - Destination address in user space
///
/// # Returns
/// * `Ok(written)` - Number of bytes written
/// * `Err(Error::Fault)` - Invalid user address
pub fn write_buf_to_user(buf: &[u8], dst_addr: usize) -> Result<usize, Error> {
    if dst_addr == 0 {
        return Err(Error::Fault);
    }
    
    let write_len = buf.len().min(MAX_PATH_LEN);
    
    common::debug!("vfs: write_buf_to_user dst=0x{:x} len={}", dst_addr, write_len);
    
    // Placeholder implementation
    Ok(0)
}

/// Read a buffer from user space and return the number of bytes read.
///
/// # Arguments
/// * `src_addr` - Source address in user space
/// * `buf` - Destination buffer in kernel space
///
/// # Returns
/// * `Ok(read)` - Number of bytes read
/// * `Err(Error::Fault)` - Invalid user address
pub fn read_buf_from_user(src_addr: usize, buf: &mut [u8]) -> Result<usize, Error> {
    if src_addr == 0 {
        return Err(Error::Fault);
    }
    
    let read_len = buf.len().min(MAX_PATH_LEN);
    
    common::debug!("vfs: read_buf_from_user src=0x{:x} len={}", src_addr, read_len);
    
    // Placeholder implementation
    Ok(0)
}

/// Validate that a user space address is accessible.
///
/// This is a security check to ensure we're not reading from or writing to
/// kernel memory or invalid addresses.
///
/// # Arguments
/// * `addr` - Address to validate
/// * `len` - Number of bytes to check
///
/// # Returns
/// * `true` if the address range is valid for user access
/// * `false` otherwise
pub fn validate_user_addr(addr: usize, len: usize) -> bool {
    // In a full implementation, this would check:
    // 1. That the address is in the user space range (not kernel)
    // 2. That the address + len doesn't wrap around
    // 3. That the address is aligned appropriately
    
    // For now, reject null addresses
    if addr == 0 {
        return false;
    }
    
    // Reject addresses that would wrap
    if addr > usize::MAX - len {
        return false;
    }
    
    // Reject obviously kernel addresses (depends on architecture)
    // Typical user space is 0x00000000 to 0x7FFFFFFF on 32-bit
    // or 0x0000000000000000 to 0x00007FFFFFFFFFFF on 64-bit
    #[cfg(target_arch = "x86_64")]
    {
        if addr >= 0x8000000000000000 {
            return false;
        }
    }
    
    true
}

pub mod errors {
    pub const EPERM: i32 = 1;
    pub const ENOENT: i32 = 2;
    pub const ESRCH: i32 = 3;
    pub const EINTR: i32 = 4;
    pub const EIO: i32 = 5;
    pub const ENXIO: i32 = 6;
    pub const E2BIG: i32 = 7;
    pub const ENOEXEC: i32 = 8;
    pub const EBADF: i32 = 9;
    pub const ECHILD: i32 = 10;
    pub const EAGAIN: i32 = 11;
    pub const ENOMEM: i32 = 12;
    pub const EACCES: i32 = 13;
    pub const EFAULT: i32 = 14;
    pub const ENOTBLK: i32 = 15;
    pub const EBUSY: i32 = 16;
    pub const EEXIST: i32 = 17;
    pub const EXDEV: i32 = 18;
    pub const ENODEV: i32 = 19;
    pub const ENOTDIR: i32 = 20;
    pub const EISDIR: i32 = 21;
    pub const EINVAL: i32 = 22;
    pub const ENFILE: i32 = 23;
    pub const EMFILE: i32 = 24;
    pub const ENOTTY: i32 = 25;
    pub const ETXTBSY: i32 = 26;
    pub const EFBIG: i32 = 27;
    pub const ENOSPC: i32 = 28;
    pub const ESPIPE: i32 = 29;
    pub const EROFS: i32 = 30;
    pub const EMLINK: i32 = 31;
    pub const EPIPE: i32 = 32;
    pub const EDOM: i32 = 33;
    pub const ERANGE: i32 = 34;
    pub const EDEADLK: i32 = 35;
    pub const ENAMETOOLONG: i32 = 36;
    pub const ENOLCK: i32 = 37;
    pub const ENOSYS: i32 = 38;
    pub const ENOTEMPTY: i32 = 39;
    pub const ELOOP: i32 = 40;
    pub const EWOULDBLOCK: i32 = EAGAIN;
    pub const ENOMSG: i32 = 42;
    pub const EIDRM: i32 = 43;
    pub const ECHRNG: i32 = 44;
    pub const EL2NSYNC: i32 = 45;
    pub const EL3HLT: i32 = 46;
    pub const EL3RST: i32 = 47;
    pub const ELNRNG: i32 = 48;
    pub const EUNATCH: i32 = 49;
    pub const ENOCSI: i32 = 50;
    pub const EL2HLT: i32 = 51;
    pub const EBADE: i32 = 52;
    pub const EBADR: i32 = 53;
    pub const EXFULL: i32 = 54;
    pub const ENOANO: i32 = 55;
    pub const EBADRQC: i32 = 56;
    pub const EBADSLT: i32 = 57;
    pub const ENOSTR: i32 = 60;
    pub const ENODATA: i32 = 61;
    pub const ETIME: i32 = 62;
    pub const ENOSR: i32 = 63;
    pub const ENONET: i32 = 64;
    pub const ENOPKG: i32 = 65;
    pub const EREMOTE: i32 = 66;
    pub const ENOLINK: i32 = 67;
    pub const EADV: i32 = 68;
    pub const ESRMNT: i32 = 69;
    pub const ECOMM: i32 = 70;
    pub const EPROTO: i32 = 71;
    pub const EMULTIHOP: i32 = 72;
    pub const EDOTDOT: i32 = 73;
    pub const EBADMSG: i32 = 74;
    pub const EOVERFLOW: i32 = 75;
    pub const ENOTUNIQ: i32 = 76;
    pub const EBADFD: i32 = 77;
    pub const EREMCHG: i32 = 78;
    pub const ELIBACC: i32 = 79;
    pub const ELIBBAD: i32 = 80;
    pub const ELIBSCN: i32 = 81;
    pub const ELIBMAX: i32 = 82;
    pub const ELIBEXEC: i32 = 83;
    pub const ESHUTDOWN: i32 = 128;
    pub const ECONNRESET: i32 = 131;
    pub const ENOBUFS: i32 = 132;
    pub const EAFNOSUPPORT: i32 = 134;
    pub const EPROTONOSUPPORT: i32 = 135;
    pub const ESOCKTNOSUPPORT: i32 = 136;
    pub const EOPNOTSUPP: i32 = 137;
    pub const EPFNOSUPPORT: i32 = 138;
    pub const ECONNREFUSED: i32 = 139;
    pub const EADDRINUSE: i32 = 140;
    pub const ECONNABORTED: i32 = 141;
    pub const ENETUNREACH: i32 = 143;
    pub const ENETRESET: i32 = 144;
    pub const EISCONN: i32 = 145;
    pub const ENOTCONN: i32 = 146;
    pub const ETOOMANYREFS: i32 = 148;
    pub const ETIMEDOUT: i32 = 149;
    pub const EHOSTDOWN: i32 = 151;
    pub const EHOSTUNREACH: i32 = 152;
    pub const EALREADY: i32 = 153;
    pub const EINPROGRESS: i32 = 154;
    pub const ESTALE: i32 = 155;
    pub const EUCLEAN: i32 = 156;
    pub const ENOTNAM: i32 = 157;
    pub const ENAVAIL: i32 = 158;
    pub const EISNAM: i32 = 159;
    pub const EREMOTEIO: i32 = 161;
    pub const EDQUOT: i32 = 122;
    pub const EMEDIUMTYPE: i32 = 160;

    /// Socket errors missing from the base POSIX set above (Linux values)
    pub const EPROTOTYPE: i32 = 91;
    pub const ENOPROTOOPT: i32 = 92;
    /// Extended attribute not available (aliases ENODATA: getxattr on missing attr)
    pub const ENOATTR: i32 = 61;

    /// Convert from positive errno to kernel error
    pub fn to_kernel(err: i32) -> i32 {
        if err >= 0 { err } else { -err }
    }

    /// Convert from kernel error to errno
    pub fn to_errno(err: i32) -> i32 {
        if err >= 0 { 0 } else { -err }
    }

    /// Check if error indicates a blocking operation
    pub fn is_blocking(err: i32) -> bool {
        matches!(err, EAGAIN | EWOULDBLOCK)
    }

    /// Check if error indicates a permission issue
    pub fn is_permission(err: i32) -> bool {
        matches!(err, EACCES | EPERM)
    }

    /// Check if error indicates a "not found" condition
    pub fn is_not_found(err: i32) -> bool {
        matches!(err, ENOENT | ENOTDIR)
    }
}
