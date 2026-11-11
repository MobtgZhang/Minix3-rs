//! Stat / fstat / lstat / getdents / statvfs.
//!
//! This module handles file metadata operations:
//! - stat/fstat/lstat: get file metadata
//! - getdents: read directory entries
//! - statvfs/fstatvfs: get filesystem statistics
//! - getcwd: get current working directory
//!
//! The stat structure matches Linux's stat structure for compatibility.

use common::error::Error;
use common::RawMessage;
use crate::comm;
use crate::filedes;
use crate::path;
use crate::request;
use crate::vnode;
use crate::mount;

/// Directory entry structure (Linux-compatible format)
#[repr(C)]
#[derive(Debug, Clone)]
pub struct Dirent {
    /// Inode number
    pub d_ino: u64,
    /// Offset to next entry
    pub d_off: i64,
    /// Length of this record
    pub d_reclen: u16,
    /// File type (DT_UNKNOWN, DT_REG, DT_DIR, etc.)
    pub d_type: u8,
    /// Filename (null-terminated)
    pub d_name: [u8; 256],
}

impl Dirent {
    pub const fn new() -> Self {
        Self {
            d_ino: 0,
            d_off: 0,
            d_reclen: 0,
            d_type: 0,
            d_name: [0; 256],
        }
    }

    /// Calculate total record length
    pub fn total_len(&self) -> u16 {
        // offset of d_name + name_len + null + padding to 8-byte align
        let name_len = self.d_name.iter().position(|&b| b == 0).unwrap_or(0);
        let base_size = 8 + 2 + 1 + 1; // d_ino + d_off + d_reclen + d_type
        let name_part = (name_len + 1 + 7) & !7; // round up to 8 bytes
        (base_size + name_part) as u16
    }
}

/// File type constants (matching Linux DT_*)
pub const DT_UNKNOWN: u8 = 0;
pub const DT_FIFO: u8 = 1;
pub const DT_CHR: u8 = 2;
pub const DT_DIR: u8 = 4;
pub const DT_BLK: u8 = 6;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;
pub const DT_SOCK: u8 = 12;

/// Convert mode to dirent d_type
fn mode_to_dtype(mode: u32) -> u8 {
    match mode & 0o170000 {
        0o040000 => DT_DIR,
        0o100000 => DT_REG,
        0o120000 => DT_LNK,
        0o060000 => DT_BLK,
        0o020000 => DT_CHR,
        0o010000 => DT_FIFO,
        0o140000 => DT_SOCK,
        _ => DT_UNKNOWN,
    }
}

/// Stat structure (Linux-compatible)
/// This structure is 128 bytes on 64-bit systems
#[repr(C)]
#[derive(Debug, Clone, Default)]
pub struct Stat {
    /// Device ID
    pub st_dev: u64,
    /// Inode number
    pub st_ino: u64,
    /// File mode (type + permissions)
    pub st_mode: u32,
    /// Number of hard links
    pub st_nlink: u32,
    /// Owner user ID
    pub st_uid: u32,
    /// Owner group ID
    pub st_gid: u32,
    /// Device ID (for special files)
    pub st_rdev: u64,
    /// Size in bytes
    pub st_size: i64,
    /// Preferred I/O block size
    pub st_blksize: i32,
    /// Number of 512-byte blocks allocated
    pub st_blocks: i64,
    /// Last access time (seconds)
    pub st_atime: i64,
    /// Last access time (nanoseconds)
    pub st_atime_nsec: i64,
    /// Last modification time (seconds)
    pub st_mtime: i64,
    /// Last modification time (nanoseconds)
    pub st_mtime_nsec: i64,
    /// Last status change time (seconds)
    pub st_ctime: i64,
    /// Last status change time (nanoseconds)
    pub st_ctime_nsec: i64,
}

impl Stat {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set stat fields from a vnode
    pub fn from_vnode(vp: &vnode::Vnode) -> Self {
        let mut s = Self::default();
        s.st_dev = vp.dev as u64;
        s.st_ino = vp.inode as u64;
        s.st_mode = vp.mode;
        s.st_nlink = vp.nlinks as u32;
        s.st_uid = vp.uid;
        s.st_gid = vp.gid;
        s.st_rdev = 0;
        s.st_size = vp.size as i64;
        s.st_blksize = 4096;
        s.st_blocks = ((vp.size + 511) / 512) as i64;
        s.st_atime = vp.atime as i64;
        s.st_atime_nsec = 0;
        s.st_mtime = vp.mtime as i64;
        s.st_mtime_nsec = 0;
        s.st_ctime = vp.ctime as i64;
        s.st_ctime_nsec = 0;
        s
    }
}

/// Statvfs structure (Linux-compatible)
#[repr(C)]
#[derive(Debug, Clone, Default)]
pub struct Statvfs {
    /// Filesystem block size
    pub f_bsize: u64,
    /// Fragment size
    pub f_frsize: u64,
    /// Total blocks
    pub f_blocks: u64,
    /// Free blocks
    pub f_bfree: u64,
    /// Free blocks for unprivileged users
    pub f_bavail: u64,
    /// Total inodes
    pub f_files: u64,
    /// Free inodes
    pub f_ffree: u64,
    /// Free inodes for unprivileged users
    pub f_favail: u64,
    /// Filesystem ID
    pub f_fsid: u64,
    /// Mount flags
    pub f_flag: u64,
    /// Maximum filename length
    pub f_namemax: u64,
}

impl Statvfs {
    pub fn new() -> Self {
        let mut s = Self::default();
        s.f_bsize = 4096;
        s.f_frsize = 4096;
        s.f_namemax = 255;
        s
    }
}

pub fn init() {}

/// Stat. msg[4]=path_ptr, msg[8]=stat_buf_ptr.
/// Gets file metadata by path.
pub fn do_stat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let path_ptr = msg.get_u32(4) as usize;
    let stat_buf_ptr = msg.get_u32(8) as usize;

    common::info!("vfs: do_stat path_ptr=0x{:x} stat_buf=0x{:x}", path_ptr, stat_buf_ptr);

    // 1. Kernel-proxy mode: the path is embedded in the request message.
    let mut path_buf = [0u8; 256];
    let path_len = comm::copy_path_from_msg(msg, 24, &mut path_buf)
        .map_err(|_| Error::Fault)?;
    let path = &path_buf[..path_len];

    // 2. Resolve the path to a vnode in the cache.
    let vnode_idx = path::lookup(0, path, 0).ok_or(Error::NoEnt)?;
    let vp = vnode::get(vnode_idx).ok_or(Error::NoEnt)?;

    // 3. Ask the FS server for the authoritative stat data.
    let stat: Stat = if vp.fs_ep != 0 {
        match request::req_stat(vp.fs_ep, vp.inode) {
            Ok(fs) => Stat {
                st_dev: fs.dev as u64,
                st_ino: fs.ino as u64,
                st_mode: fs.mode,
                st_nlink: fs.nlink as u32,
                st_uid: fs.uid,
                st_gid: fs.gid,
                st_rdev: 0,
                st_size: fs.size as i64,
                st_blksize: 4096,
                st_blocks: 0,
                st_atime: fs.atime as i64,
                st_atime_nsec: 0,
                st_mtime: fs.mtime as i64,
                st_mtime_nsec: 0,
                st_ctime: fs.ctime as i64,
                st_ctime_nsec: 0,
            },
            Err(e) => return Err(Error::from_errno(e)),
        }
    } else {
        // Vnode cache data only (e.g. special devices VFS tracks itself).
        Stat::from_vnode(&vp)
    };

    // 4. Copy the stat structure into the reply (kernel proxy embeds it).
    fill_stat_reply(reply, &stat);
    Ok(0)
}

/// Serialize a Stat into the reply message (kernel-proxy stat layout).
fn fill_stat_reply(reply: &mut RawMessage, stat: &Stat) {
    reply.set_u32(4, stat.st_dev as u32);     // st_dev
    reply.set_u32(8, stat.st_ino as u32);     // st_ino
    reply.set_u32(12, stat.st_mode);          // st_mode
    reply.set_u32(16, stat.st_nlink);         // st_nlink
    reply.set_u32(20, stat.st_uid);           // st_uid
    reply.set_u32(24, stat.st_gid);           // st_gid
    reply.set_u32(28, stat.st_rdev as u32);   // st_rdev
    reply.set_u64(32, stat.st_size as u64);   // st_size
    reply.set_u32(48, stat.st_blksize as u32);// st_blksize
    reply.set_u64(52, stat.st_blocks as u64); // st_blocks
    reply.set_u64(56, stat.st_atime as u64);  // st_atime
    reply.set_u64(64, stat.st_mtime as u64);  // st_mtime
    reply.set_u64(72, stat.st_ctime as u64);  // st_ctime
}

/// Fstat. msg[4]=fd, msg[8]=stat_buf_ptr.
/// Gets file metadata by file descriptor.
pub fn do_fstat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let stat_buf_ptr = msg.get_u32(8) as usize;
    let proc_idx = 0usize;

    common::info!("vfs: do_fstat fd={} stat_buf=0x{:x}", fd, stat_buf_ptr);

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode_idx = of.vnode_idx as u16;

    // Try to get vnode information
    if let Some(vnode) = vnode::get(vnode_idx) {
        // Authoritative data comes from the FS server; the vnode cache is
        // the fallback (e.g. special devices VFS tracks itself).
        let stat = if vnode.fs_ep != 0 {
            match request::req_stat(vnode.fs_ep, vnode.inode) {
                Ok(fs) => Stat {
                    st_dev: fs.dev as u64,
                    st_ino: fs.ino as u64,
                    st_mode: fs.mode,
                    st_nlink: fs.nlink as u32,
                    st_uid: fs.uid,
                    st_gid: fs.gid,
                    st_rdev: 0,
                    st_size: fs.size as i64,
                    st_blksize: 4096,
                    st_blocks: 0,
                    st_atime: fs.atime as i64,
                    st_atime_nsec: 0,
                    st_mtime: fs.mtime as i64,
                    st_mtime_nsec: 0,
                    st_ctime: fs.ctime as i64,
                    st_ctime_nsec: 0,
                },
                Err(_) => Stat::from_vnode(&vnode),
            }
        } else {
            Stat::from_vnode(&vnode)
        };

        reply.set_u64(4, stat.st_dev);           // st_dev
        reply.set_u64(8, stat.st_ino);           // st_ino
        reply.set_u32(16, stat.st_mode);         // st_mode
        reply.set_u32(20, stat.st_nlink);        // st_nlink
        reply.set_u32(24, stat.st_uid);          // st_uid
        reply.set_u32(28, stat.st_gid);          // st_gid
        reply.set_u64(32, stat.st_rdev);         // st_rdev
        reply.set_u64(40, stat.st_size as u64);   // st_size
        reply.set_u32(48, stat.st_blksize as u32); // st_blksize
        reply.set_u64(52, stat.st_blocks as u64); // st_blocks
        reply.set_u64(56, stat.st_atime as u64); // st_atime
        reply.set_u64(64, stat.st_mtime as u64); // st_mtime
        reply.set_u64(72, stat.st_ctime as u64); // st_ctime

        common::info!("vfs: do_fstat fd={} -> inode={} size={} mode={:o}",
                      fd, stat.st_ino, stat.st_size, stat.st_mode);
        Ok(0)
    } else {
        // A descriptor without a vnode is a dangling fd: POSIX reports EBADF.
        common::warn!("vfs: do_fstat fd={} has no vnode", fd);
        Err(Error::BadF)
    }
}

/// Lstat. msg[4]=path_ptr, msg[8]=stat_buf_ptr.
/// Like stat, but doesn't follow symbolic links.
pub fn do_lstat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // For now, just call do_stat
    // A full implementation would not follow symlinks
    common::info!("vfs: do_lstat");
    do_stat(msg, reply)
}

/// Getdents. msg[4]=fd, msg[8]=buf_ptr, msg[12]=count.
/// Reads directory entries into a buffer.
pub fn do_getdents(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let buf_ptr = msg.get_u32(8) as usize;
    let count = msg.get_u32(12) as usize;
    let proc_idx = 0usize;

    common::info!("vfs: do_getdents fd={} buf=0x{:x} count={}", fd, buf_ptr, count);

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode_idx = of.vnode_idx as u16;

    // In a full implementation:
    // 1. Get inode from fd
    // 2. Verify it's a directory
    // 3. Forward REQ_GETDENTS to FS server
    // 4. Copy directory entries to user buffer

    // For now, check if it's a directory from vnode
    let is_dir = if let Some(vnode) = vnode::get(vnode_idx) {
        (vnode.mode & 0o170000) == 0o040000
    } else {
        false
    };

    if !is_dir {
        // Not a directory - return 0 entries
        reply.set_u32(4, 0);  // number of bytes written
        reply.set_u32(8, 0);  // remaining bytes
        return Ok(0);
    }

    // Forward REQ_GETDENTS to the FS server; entries come back in the
    // message payload and are embedded in the reply for the kernel proxy.
    let vp = vnode::get(vnode_idx).ok_or(Error::NoEnt)?;
    if vp.fs_ep == 0 {
        common::warn!("vfs: do_getdents fd={} no FS endpoint bound", fd);
        return Err(Error::Io);
    }

    const GETDENTS_BUF: usize = common::consts::MSG_SIZE - 24; // payload capacity
    let want = count.min(GETDENTS_BUF);
    let mut buf = [0u8; GETDENTS_BUF];

    let n = request::req_getdents(vp.fs_ep, vp.inode, of.offset, &mut buf[..want])
        .map_err(|e| {
            common::warn!("vfs: do_getdents fd={} FS error errno={}", fd, e);
            Error::Io
        })?;

    // Embed the raw dirent bytes in the reply (offset 32, like read data).
    for i in 0..n {
        let off = 32 + i;
        if off < 64 {
            reply.set_u8(off, buf[i]);
        }
    }

    // Advance the directory offset by the bytes consumed.
    let _ = filedes::set_offset(proc_idx, fd, of.offset + n as u64);

    common::info!("vfs: do_getdents fd={} -> {} bytes", fd, n);
    reply.set_u32(4, n as u32);              // number of bytes returned
    reply.set_u32(8, (count.saturating_sub(n)) as u32); // bytes remaining
    Ok(0)
}

/// Statvfs. msg[4]=path_ptr, msg[8]=buf_ptr.
/// Gets filesystem statistics.
pub fn do_statvfs(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _path_ptr = msg.get_u32(4) as usize;
    let _stat_buf_ptr = msg.get_u32(8) as usize;

    common::info!("vfs: do_statvfs path_ptr=0x{:x}", _path_ptr);

    // Resolve the path to a mounted filesystem and ask the FS server.
    // Without an embedded path there is no reachable filesystem, so fall
    // back to safe defaults (matches POSIX statvfs of an unmounted root).
    let mut path_buf = [0u8; 256];
    let fs_ep = comm::copy_path_from_msg(msg, 24, &mut path_buf).ok()
        .and_then(|len| path::lookup(0, &path_buf[..len], 0))
        .and_then(|idx| vnode::get(idx))
        .map(|vp| vp.fs_ep)
        .unwrap_or(0);

    if fs_ep != 0 {
        if let Ok(sb) = request::req_statvfs(fs_ep) {
            reply.set_u32(4, sb.f_bsize);   // f_bsize
            reply.set_u32(8, sb.f_bsize);   // f_frsize
            reply.set_u64(12, sb.f_blocks); // f_blocks
            reply.set_u64(20, sb.f_bfree);  // f_bfree
            reply.set_u64(28, sb.f_bavail); // f_bavail
            reply.set_u64(36, sb.f_files);  // f_files
            reply.set_u64(44, sb.f_ffree);  // f_ffree
            reply.set_u64(52, sb.f_ffree);  // f_favail
            reply.set_u64(60, sb.f_fsid);   // f_fsid
            reply.set_u32(68, sb.f_flag);   // f_flag
            reply.set_u32(72, sb.f_namelen);// f_namemax
            return Ok(0);
        }
    }

    // Defaults (matches Linux statvfs)
    reply.set_u32(4, 4096);   // f_bsize
    reply.set_u32(8, 4096);   // f_frsize
    reply.set_u64(12, 0);     // f_blocks
    reply.set_u64(20, 0);     // f_bfree
    reply.set_u64(28, 0);     // f_bavail
    reply.set_u64(36, 0);     // f_files
    reply.set_u64(44, 0);     // f_ffree
    reply.set_u64(52, 0);     // f_favail
    reply.set_u64(60, 0);     // f_fsid
    reply.set_u32(68, 0);     // f_flag
    reply.set_u32(72, 255);   // f_namemax

    Ok(0)
}

/// Fstatvfs. msg[4]=fd, msg[8]=buf_ptr.
/// Gets filesystem statistics for filesystem containing fd.
pub fn do_fstatvfs(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let _stat_buf_ptr = msg.get_u32(8) as usize;
    let proc_idx = 0usize;

    common::info!("vfs: do_fstatvfs fd={}", fd);

    // Get the vnode to find the filesystem
    if let Some(of) = filedes::get(proc_idx, fd) {
        let vnode_idx = of.vnode_idx as u16;
        let fs_ep = if let Some(vnode) = vnode::get(vnode_idx) {
            vnode.fs_ep
        } else {
            0
        };
        common::info!("vfs: do_fstatvfs fd={} fs_ep={}", fd, fs_ep);
    }

    // Same as statvfs for now
    reply.set_u32(4, 4096);   // f_bsize
    reply.set_u32(8, 4096);   // f_frsize
    reply.set_u64(12, 0);     // f_blocks
    reply.set_u64(20, 0);     // f_bfree
    reply.set_u64(28, 0);     // f_bavail
    reply.set_u64(36, 0);     // f_files
    reply.set_u64(44, 0);     // f_ffree
    reply.set_u64(52, 0);     // f_favail
    reply.set_u64(60, 0);     // f_fsid
    reply.set_u32(68, 0);     // f_flag
    reply.set_u32(72, 255);   // f_namemax

    Ok(0)
}

/// Get current working directory.
/// msg[4] = buf_ptr, msg[8] = size
pub fn do_getcwd(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let buf_ptr = msg.get_u32(4) as usize;
    let size = msg.get_u32(8) as usize;
    let proc_idx = 0usize;

    common::info!("vfs: do_getcwd buf=0x{:x} size={}", buf_ptr, size);

    if let Some(path) = filedes::get_cwd_path(proc_idx) {
        // Find null terminator
        let _path_len = path.iter().position(|&b| b == 0).unwrap_or(path.len());

        // Use "/" as default cwd
        let cwd = b"/";
        let copy_len = cwd.len().min(size.saturating_sub(1));

        // In a full implementation, copy cwd to user buffer
        // For now, just return success
        reply.set_u32(4, 0);           // success
        reply.set_u32(8, copy_len as u32); // actual length
        reply.set_u32(12, 0);           // errno
        Ok(0)
    } else {
        reply.set_u32(4, 0);
        reply.set_u32(8, 1);
        reply.set_u32(12, 0);
        Ok(0)
    }
}
