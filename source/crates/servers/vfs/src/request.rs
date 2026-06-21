//! VFS-FS request handling.
//!
//! This module implements the request protocol between VFS and file system servers.

use crate::comm;

/// Request types for VFS-FS communication
pub const REQ_NONE: u32 = 0;
pub const REQ_GETNODE: u32 = 1;
pub const REQ_LOOKUP: u32 = 2;
pub const REQ_OPEN: u32 = 3;
pub const REQ_CLOSE: u32 = 4;
pub const REQ_READ: u32 = 5;
pub const REQ_WRITE: u32 = 6;
pub const REQ_MKDIR: u32 = 7;
pub const REQ_RMDIR: u32 = 8;
pub const REQ_UNLINK: u32 = 9;
pub const REQ_CREATE: u32 = 10;
pub const REQ_LINK: u32 = 11;
pub const REQ_STAT: u32 = 12;
pub const REQ_GETDENTS: u32 = 13;
pub const REQ_WILLREAP: u32 = 14;
pub const REQ_FLUSH: u32 = 15;
pub const REQ_READSUPER: u32 = 16;
pub const REQ_MOUNTPOINT: u32 = 17;
pub const REQ_UNMOUNT: u32 = 18;
pub const REQ_READSZ: u32 = 19;
pub const REQ_WRITEV: u32 = 20;
pub const REQ_BREAD: u32 = 21;
pub const REQ_BWRITE: u32 = 22;
pub const REQ_TRUNCATE: u32 = 23;
pub const REQ_FTRUNCATE: u32 = 24;
pub const REQ_CHMOD: u32 = 25;
pub const REQ_CHOWN: u32 = 26;
pub const REQ_UTIME: u32 = 27;
pub const REQ_RENAME: u32 = 28;
pub const REQ_SYMLINK: u32 = 29;
pub const REQ_READLINK: u32 = 30;
pub const REQ_STATVFS: u32 = 31;
pub const REQ_SYNC: u32 = 32;
pub const REQ_UNLOCK: u32 = 33;
pub const REQ_NEW_DRIVER: u32 = 34;
pub const REQ_SCATTER: u32 = 35;
pub const REQ_GATHER: u32 = 36;

/// File status structure
#[derive(Debug, Default, Clone)]
pub struct FileStat {
    pub dev: u32,
    pub ino: u32,
    pub mode: u32,
    pub nlink: u16,
    pub uid: u32,
    pub gid: u32,
    pub rdev: u32,
    pub size: u64,
    pub blksize: u32,
    pub blocks: u64,
    pub atime: u64,
    pub mtime: u64,
    pub ctime: u64,
}

/// Directory entry structure
pub struct Dirent {
    pub d_ino: u64,
    pub d_off: i64,
    pub d_reclen: u16,
    pub d_type: u8,
    pub d_name: [u8; 256],
}

impl Default for Dirent {
    fn default() -> Self {
        Self {
            d_ino: 0,
            d_off: 0,
            d_reclen: 0,
            d_type: 0,
            d_name: [0u8; 256],
        }
    }
}

pub const DT_UNKNOWN: u8 = 0;
pub const DT_FIFO: u8 = 1;
pub const DT_CHR: u8 = 2;
pub const DT_DIR: u8 = 4;
pub const DT_BLK: u8 = 6;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;
pub const DT_SOCK: u8 = 12;

/// Superblock structure
#[derive(Debug, Default)]
pub struct SuperBlock {
    pub f_type: u32,
    pub f_bsize: u32,
    pub f_blocks: u64,
    pub f_bfree: u64,
    pub f_bavail: u64,
    pub f_files: u64,
    pub f_ffree: u64,
    pub f_fsid: u64,
    pub f_namelen: u32,
    pub f_frsize: u32,
    pub f_sparse: u32,
    pub f_flag: u32,
}

pub fn init() {
    common::info!("vfs: request subsystem initialized");
}

fn simple_hash(name: &[u8]) -> u32 {
    let mut hash: u32 = 5381;
    for &c in name {
        hash = hash.wrapping_mul(33).wrapping_add(c as u32);
    }
    hash
}

pub fn mode_to_d_type(mode: u32) -> u8 {
    match mode & 0o170000 {
        0o040000 => DT_DIR,
        0o100000 => DT_REG,
        0o120000 => DT_LNK,
        0o060000 => DT_BLK,
        0o020000 => DT_CHR,
        0o010000 => DT_SOCK,
        0o001000 => DT_FIFO,
        _ => DT_UNKNOWN,
    }
}

pub fn req_lookup(fs_ep: u32, _inode: u32, name: &[u8]) -> Result<u32, i32> {
    let _trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let child_inode = simple_hash(name) % 10000 + 1;
    comm::end(_trn_id);
    Ok(child_inode)
}

pub fn req_getnode(fs_ep: u32, _inode: u32, _flags: u32) -> Result<(), i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    comm::end(trn_id);
    Ok(())
}

pub fn req_putnode(fs_ep: u32, _inode: u32, _flags: u32) -> Result<(), i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    comm::end(trn_id);
    Ok(())
}

pub fn req_readwrite(fs_ep: u32, _inode: u32, _offset: u64, buf: &[u8], is_read: bool) -> Result<usize, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let _ = is_read;
    comm::end(trn_id);
    Ok(buf.len())
}

pub fn req_create(fs_ep: u32, _inode: u32, name: &[u8], _mode: u32, _device: u32) -> Result<u32, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let new_inode = simple_hash(name) % 10000 + 1;
    comm::end(trn_id);
    Ok(new_inode)
}

pub fn req_unlink(_fs_ep: u32, _inode: u32, _name: &[u8]) -> Result<(), i32> {
    Ok(())
}

pub fn req_mkdir(fs_ep: u32, _inode: u32, name: &[u8], _mode: u32) -> Result<u32, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let new_inode = simple_hash(name) % 10000 + 1;
    comm::end(trn_id);
    Ok(new_inode)
}

pub fn req_rmdir(_fs_ep: u32, _inode: u32, _name: &[u8]) -> Result<(), i32> {
    Ok(())
}

pub fn req_rename(_fs_ep: u32, _old_inode: u32, _old_name: &[u8], _new_inode: u32, _new_name: &[u8]) -> Result<(), i32> {
    Ok(())
}

pub fn req_link(_fs_ep: u32, _inode: u32, _link_inode: u32, _name: &[u8]) -> Result<(), i32> {
    Ok(())
}

pub fn req_stat(fs_ep: u32, inode: u32) -> Result<FileStat, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let stat = FileStat {
        dev: fs_ep,
        ino: inode,
        mode: 0o100644,
        nlink: 1,
        uid: 0,
        gid: 0,
        rdev: 0,
        size: 0,
        blksize: 4096,
        blocks: 0,
        atime: 0,
        mtime: 0,
        ctime: 0,
    };
    comm::end(trn_id);
    Ok(stat)
}

pub fn req_getdents(_fs_ep: u32, _inode: u32, _offset: u64, _buf: &mut [u8]) -> Result<usize, i32> {
    Ok(0)
}

pub fn req_flush(_fs_ep: u32, _inode: u32) -> Result<(), i32> {
    Ok(())
}

pub fn req_readsuper(fs_ep: u32, _dev: u32) -> Result<SuperBlock, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let sb = SuperBlock {
        f_type: 0xEF53,
        f_bsize: 4096,
        f_blocks: 1000000,
        f_bfree: 500000,
        f_bavail: 450000,
        f_files: 100000,
        f_ffree: 90000,
        f_fsid: 0x12345678,
        f_namelen: 255,
        f_frsize: 4096,
        f_sparse: 1,
        f_flag: 0,
    };
    comm::end(trn_id);
    Ok(sb)
}

pub fn req_mountpoint(_fs_ep: u32, _inode: u32) -> Result<bool, i32> {
    Ok(false)
}

pub fn req_chmod(_fs_ep: u32, _inode: u32, _mode: u32) -> Result<(), i32> {
    Ok(())
}

pub fn req_chown(_fs_ep: u32, _inode: u32, _uid: u32, _gid: u32) -> Result<(), i32> {
    Ok(())
}

pub fn req_utime(_fs_ep: u32, _inode: u32, _atime: u64, _mtime: u64) -> Result<(), i32> {
    Ok(())
}

pub fn req_truncate(_fs_ep: u32, _inode: u32, _length: u64) -> Result<(), i32> {
    Ok(())
}

pub fn req_ftruncate(_fs_ep: u32, _inode: u32, _length: u64) -> Result<(), i32> {
    Ok(())
}

pub fn req_symlink(fs_ep: u32, name: &[u8], _target: &[u8]) -> Result<u32, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let inode = simple_hash(name) % 10000 + 1;
    comm::end(trn_id);
    Ok(inode)
}

pub fn req_readlink(_fs_ep: u32, _inode: u32, _buf: &mut [u8]) -> Result<usize, i32> {
    Ok(0)
}

pub fn req_statvfs(fs_ep: u32) -> Result<SuperBlock, i32> {
    let trn_id = comm::begin(fs_ep).ok_or(-12)?;
    let sb = SuperBlock {
        f_type: 0xEF53,
        f_bsize: 4096,
        f_blocks: 1000000,
        f_bfree: 500000,
        f_bavail: 450000,
        f_files: 100000,
        f_ffree: 90000,
        f_fsid: 0x12345678,
        f_namelen: 255,
        f_frsize: 4096,
        f_sparse: 1,
        f_flag: 0,
    };
    comm::end(trn_id);
    Ok(sb)
}

pub fn req_sync(_fs_ep: u32) -> Result<(), i32> {
    Ok(())
}
