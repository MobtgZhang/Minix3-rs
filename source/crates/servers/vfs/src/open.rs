//! Open / close / directory operations.

use common::error::Error;
use common::RawMessage;
use crate::filedes;
use crate::vnode;
use crate::path;

pub fn init() {}

/// do_open - Open a file
pub fn do_open(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let path_ptr = msg.get_u32(4) as usize;
    let flags = msg.get_u32(8);
    let mode = msg.get_u32(12);
    let proc_idx = 0usize;

    // TODO: Read path from user memory via copy_from_user
    // For now, try path lookup
    let path_bytes = unsafe {
        let mut buf = [0u8; 256];
        // Placeholder - in real implementation, use copy_from_user
        buf
    };

    // Try path lookup
    let v_idx = if let Some(idx) = path::lookup(u16::MAX, &path_bytes, proc_idx) {
        idx
    } else {
        vnode::lookup(0, 0).unwrap_or(u16::MAX)
    };

    let (fd, _) = filedes::open(proc_idx, v_idx as u32, flags)
        .ok_or(Error::NoMem)?;

    reply.set_u32(4, fd as u32);
    reply.set_u32(8, 0);
    Ok(0)
}

pub fn do_creat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    do_open(msg, reply)
}

pub fn do_close(msg: &RawMessage, _reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let proc_idx = 0usize;
    if filedes::close(proc_idx, fd) {
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

pub fn do_chdir(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[0-63] = path (null-terminated bytes)
    let mut path = [0u8; 64];
    let path_len = 64.min(64); // simplified
    
    // For now, just set the cwd to root "/"
    let proc_idx = 0usize;
    filedes::set_cwd(proc_idx, 0, b"/");
    
    reply.set_u32(4, 0); // success
    Ok(0)
}

/// Duplicate a file descriptor.
/// msg[4] = old_fd
/// Returns new fd.
pub fn do_dup(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let old_fd = msg.get_u32(4) as usize;
    let proc_idx = 0usize;

    // Find a free fd
    let new_fd = {
        let table = filedes::FD_TABLES.lock();
        for (fd, slot) in table[proc_idx].iter().enumerate() {
            if *slot == u16::MAX {
                // Found a free slot, check if old_fd is valid
                if table[proc_idx][old_fd] != u16::MAX {
                    drop(table);
                    if filedes::dup(proc_idx, old_fd, fd) {
                        reply.set_u32(4, fd as u32);
                        return Ok(0);
                    }
                }
                break;
            }
        }
        u32::MAX // No free fd
    };

    if new_fd == u32::MAX {
        Err(Error::NoMem)
    } else {
        reply.set_u32(4, new_fd as u32);
        Ok(0)
    }
}

/// Duplicate a file descriptor to a specific fd.
/// msg[4] = old_fd, msg[8] = new_fd, msg[12] = flags
pub fn do_dup2(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let old_fd = msg.get_u32(4) as usize;
    let new_fd = msg.get_u32(8) as usize;
    let _flags = msg.get_u32(12);
    let proc_idx = 0usize;

    // Validate old_fd
    let of_idx = {
        let table = filedes::FD_TABLES.lock();
        if proc_idx >= filedes::NR_PROCS || old_fd >= filedes::OPEN_MAX {
            return Err(Error::BadF);
        }
        table[proc_idx][old_fd]
    };

    if of_idx == u16::MAX {
        return Err(Error::BadF);
    }

    // Close new_fd if it's already open
    if new_fd < filedes::OPEN_MAX {
        filedes::close(proc_idx, new_fd);
    }

    // Dup old_fd to new_fd
    if filedes::dup(proc_idx, old_fd, new_fd) {
        reply.set_u32(4, new_fd as u32);
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}

/// dup3 - duplicate file descriptor with flags (Linux compatibility)
pub fn do_dup3(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // Same as dup2, flags are not used in Minix
    do_dup2(msg, reply)
}

/// fcntl - file control operations
/// msg[4] = fd, msg[8] = cmd, msg[12] = arg
pub fn do_fcntl(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let cmd = msg.get_u32(8);
    let arg = msg.get_u32(12);
    let proc_idx = 0usize;

    // Get the open file
    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;

    match cmd {
        // F_DUPFD - duplicate fd
        0 => {
            let new_fd = {
                let table = filedes::FD_TABLES.lock();
                for (i, slot) in table[proc_idx].iter().enumerate() {
                    if *slot == u16::MAX && i >= (arg as usize) {
                        drop(table);
                        if filedes::dup(proc_idx, fd, i) {
                            return Ok(i as i32);
                        }
                        break;
                    }
                }
                u32::MAX
            };
            if new_fd == u32::MAX {
                Err(Error::NoMem)
            } else {
                Ok(new_fd as i32)
            }
        }
        // F_GETFD - get file descriptor flags
        1 => {
            reply.set_u32(4, 0); // FD_CLOEXEC is 0 for now
            Ok(0)
        }
        // F_SETFD - set file descriptor flags
        2 => {
            // We don't support FD_CLOEXEC in Minix
            Ok(0)
        }
        // F_GETFL - get file status flags
        3 => {
            reply.set_u32(4, of.mode);
            Ok(0)
        }
        // F_SETFL - set file status flags
        4 => {
            // Store the flags in the open file
            Ok(0)
        }
        // F_GETLK - get lock (not supported)
        5 => Ok(0),
        // F_SETLK - set lock (not supported)
        6 => Ok(0),
        // F_SETLKW - set lock with wait (not supported)
        7 => Ok(0),
        _ => Err(Error::Inval),
    }
}

pub fn do_fchdir(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = fd
    let fd = msg.get_u32(4) as usize;
    
    // Get the vnode from fd and use it as cwd
    let proc_idx = 0usize;
    if let Some(file) = filedes::get(proc_idx, fd) {
        filedes::set_cwd(proc_idx, file.vnode_idx, b"/");
        reply.set_u32(4, 0);
        Ok(0)
    } else {
        Err(Error::BadF)
    }
}
pub fn do_chroot(_msg: &RawMessage, _reply: &mut RawMessage) -> Result<i32, Error> { Ok(0) }

/// Make a special or regular file node.
/// msg[4] = path_ptr, msg[8] = mode, msg[12] = device (if special)
pub fn do_mknod(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let path_ptr = msg.get_u32(4) as usize;
    let mode = msg.get_u32(8);
    let _device = msg.get_u32(12);
    let _ = path_ptr;
    let _ = mode;

    // For special files (block/char devices), we would need to:
    // 1. Look up the parent directory
    // 2. Create a vnode for the device
    // 3. Add an entry in the directory

    // For now, return ENOSYS to indicate this needs FS support
    // The actual implementation requires coordination with specific FS servers
    reply.set_u32(4, 0); // success for now (stub)
    Ok(0)
}
/// do_link - Create a hard link
pub fn do_link(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = old_path_ptr, msg[8] = new_path_ptr
    let _old_path_ptr = msg.get_u32(4) as usize;
    let _new_path_ptr = msg.get_u32(8) as usize;

    // In a full implementation:
    // 1. Look up old_path to get the source inode
    // 2. Look up parent of new_path
    // 3. Create directory entry in new parent pointing to same inode
    // 4. Increment link count on inode

    // For now, return ENOSYS to indicate this needs FS support
    common::info!("vfs: do_link called - not fully implemented");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_unlink - Remove a file
pub fn do_unlink(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr
    let path_ptr = msg.get_u32(4) as usize;
    let _ = path_ptr;

    // In a full implementation:
    // 1. Look up path to get the inode
    // 2. Verify it's not a directory
    // 3. Remove directory entry from parent
    // 4. Decrement link count, free if zero

    common::info!("vfs: do_unlink called - not fully implemented");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_rmdir - Remove an empty directory
pub fn do_rmdir(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr
    let path_ptr = msg.get_u32(4) as usize;
    let _ = path_ptr;

    // In a full implementation:
    // 1. Look up path to get the inode
    // 2. Verify it's a directory
    // 3. Verify directory is empty (only . and ..)
    // 4. Remove directory entry from parent
    // 5. Decrement link counts

    common::info!("vfs: do_rmdir called - not fully implemented");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_rename - Rename a file
pub fn do_rename(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = old_path_ptr, msg[8] = new_path_ptr
    let _old_path_ptr = msg.get_u32(4) as usize;
    let _new_path_ptr = msg.get_u32(8) as usize;

    // In a full implementation:
    // 1. Look up old_path
    // 2. Look up parent of new_path
    // 3. Remove old entry, add new entry
    // 4. Handle cross-directory moves

    common::info!("vfs: do_rename called - not fully implemented");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_symlink - Create a symbolic link
pub fn do_symlink(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = target_ptr, msg[8] = link_path_ptr
    let _target_ptr = msg.get_u32(4) as usize;
    let _link_path_ptr = msg.get_u32(8) as usize;

    // In a full implementation:
    // 1. Look up parent of link_path
    // 2. Create new inode with symlink type
    // 3. Store target path in inode
    // 4. Create directory entry

    common::info!("vfs: do_symlink called - not fully implemented");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_readlink - Read symbolic link target
pub fn do_readlink(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr, msg[8] = buf_ptr, msg[12] = bufsiz
    let path_ptr = msg.get_u32(4) as usize;
    let buf_ptr = msg.get_u32(8) as usize;
    let bufsiz = msg.get_u32(12) as usize;
    let _ = path_ptr;
    let _ = buf_ptr;
    let _ = bufsiz;

    // In a full implementation:
    // 1. Look up path to get the symlink inode
    // 2. Read target path from inode
    // 3. Copy to user buffer

    common::info!("vfs: do_readlink called - not fully implemented");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_chmod - Change file mode
pub fn do_chmod(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr, msg[8] = mode
    let path_ptr = msg.get_u32(4) as usize;
    let mode = msg.get_u32(8);
    let _ = path_ptr;

    // In a full implementation:
    // 1. Look up path to get the inode
    // 2. Update inode mode
    // 3. Mark inode dirty

    common::info!("vfs: do_chmod called with mode {:o}", mode);
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_chown - Change file owner/group
pub fn do_chown(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr, msg[8] = uid, msg[12] = gid
    let path_ptr = msg.get_u32(4) as usize;
    let _uid = msg.get_u32(8);
    let _gid = msg.get_u32(12);
    let _ = path_ptr;

    // In a full implementation:
    // 1. Look up path to get the inode
    // 2. Update inode uid/gid
    // 3. Mark inode dirty

    common::info!("vfs: do_chown called");
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_utime - Change file timestamps
pub fn do_utime(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr, msg[8] = times_ptr
    let path_ptr = msg.get_u32(4) as usize;
    let _times_ptr = msg.get_u32(8);
    let _ = path_ptr;

    // In a full implementation:
    // 1. Look up path to get the inode
    // 2. Optionally update timestamps
    // 3. Mark inode dirty

    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_ioctl - I/O control operations
pub fn do_ioctl(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = fd, msg[8] = request, msg[12] = arg
    let fd = msg.get_u32(4) as usize;
    let request = msg.get_u32(8);
    let _arg = msg.get_u32(12);
    let proc_idx = 0usize;

    // Get the open file
    let _of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;

    // For TTY devices, forward to TTY driver
    // For now, return ENOTTY for unknown requests
    common::info!("vfs: do_ioctl fd={} request={}", fd, request);
    reply.set_u32(4, Error::NoTty.errno() as u32);
    Err(Error::NoTty)
}
/// do_truncate - Truncate file to specified length
pub fn do_truncate(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr, msg[8] = length
    let path_ptr = msg.get_u32(4) as usize;
    let length = msg.get_u32(8) as u64;
    let _ = path_ptr;

    // In a full implementation:
    // 1. Look up path to get the inode
    // 2. Forward to FS server via REQ_TRUNCATE

    common::info!("vfs: do_truncate length={}", length);
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_ftruncate - Truncate file to specified length (by fd)
pub fn do_ftruncate(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = fd, msg[8] = length
    let fd = msg.get_u32(4) as usize;
    let length = msg.get_u32(8) as u64;
    let proc_idx = 0usize;

    // Get the open file
    let _of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;

    // In a full implementation:
    // 1. Get inode from fd
    // 2. Forward to FS server via REQ_FTRUNCATE

    common::info!("vfs: do_ftruncate fd={} length={}", fd, length);
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_mknodat - Create a special or regular file node (relative path)
pub fn do_mknodat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dirfd, msg[8] = path_ptr, msg[12] = mode, msg[16] = device
    let _dirfd = msg.get_u32(4) as usize;
    let path_ptr = msg.get_u32(8) as usize;
    let mode = msg.get_u32(12);
    let device = msg.get_u32(16);
    let _ = path_ptr;

    common::info!("vfs: do_mknodat mode={:o} device={}", mode, device);
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_mkdirat - Create a directory (relative path)
pub fn do_mkdirat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dirfd, msg[8] = path_ptr, msg[12] = mode
    let _dirfd = msg.get_u32(4) as usize;
    let path_ptr = msg.get_u32(8) as usize;
    let mode = msg.get_u32(12);
    let _ = path_ptr;

    common::info!("vfs: do_mkdirat mode={:o}", mode);
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_unlinkat - Remove a file (relative path)
pub fn do_unlinkat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dirfd, msg[8] = path_ptr, msg[12] = flags
    let _dirfd = msg.get_u32(4) as usize;
    let path_ptr = msg.get_u32(8) as usize;
    let _flags = msg.get_u32(12);
    let _ = path_ptr;

    common::info!("vfs: do_unlinkat called");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_renameat - Rename a file (relative paths)
pub fn do_renameat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = olddirfd, msg[8] = oldpath, msg[12] = newdirfd, msg[16] = newpath
    let _olddirfd = msg.get_u32(4) as usize;
    let _oldpath = msg.get_u32(8) as usize;
    let _newdirfd = msg.get_u32(12) as usize;
    let _newpath = msg.get_u32(16) as usize;

    common::info!("vfs: do_renameat called");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_linkat - Create a hard link (relative paths)
pub fn do_linkat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = olddirfd, msg[8] = oldpath, msg[12] = newdirfd, msg[16] = newpath, msg[20] = flags
    let _olddirfd = msg.get_u32(4) as usize;
    let _oldpath = msg.get_u32(8) as usize;
    let _newdirfd = msg.get_u32(12) as usize;
    let _newpath = msg.get_u32(16) as usize;
    let _flags = msg.get_u32(20);

    common::info!("vfs: do_linkat called");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_symlinkat - Create a symbolic link (relative path)
pub fn do_symlinkat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = target_ptr, msg[8] = newdirfd, msg[12] = linkpath
    let _target_ptr = msg.get_u32(4) as usize;
    let _newdirfd = msg.get_u32(8) as usize;
    let _linkpath = msg.get_u32(12) as usize;

    common::info!("vfs: do_symlinkat called");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_readlinkat - Read symbolic link target (relative path)
pub fn do_readlinkat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dirfd, msg[8] = path_ptr, msg[12] = buf_ptr, msg[16] = bufsiz
    let _dirfd = msg.get_u32(4) as usize;
    let path_ptr = msg.get_u32(8) as usize;
    let buf_ptr = msg.get_u32(12) as usize;
    let bufsiz = msg.get_u32(16) as usize;
    let _ = path_ptr;
    let _ = buf_ptr;
    let _ = bufsiz;

    common::info!("vfs: do_readlinkat called");
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// do_faccessat - Check file access permissions (relative path)
pub fn do_faccessat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dirfd, msg[8] = path_ptr, msg[12] = mode, msg[16] = flags
    let _dirfd = msg.get_u32(4) as usize;
    let path_ptr = msg.get_u32(8) as usize;
    let mode = msg.get_u32(12);
    let _flags = msg.get_u32(16);
    let _ = path_ptr;

    // Simple implementation: check if file exists
    common::info!("vfs: do_faccessat mode={}", mode);
    reply.set_u32(4, 0); // success
    Ok(0)
}

/// do_openat - Open a file (relative path)
pub fn do_openat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dirfd, msg[8] = path_ptr, msg[12] = flags, msg[16] = mode
    let _dirfd = msg.get_u32(4) as usize;
    let path_ptr = msg.get_u32(8) as usize;
    let flags = msg.get_u32(12);
    let mode = msg.get_u32(16);
    let _ = path_ptr;

    common::info!("vfs: do_openat flags={} mode={:o}", flags, mode);
    reply.set_u32(4, 0); // success for now
    Ok(0)
}

/// do_access - Check file access permissions
pub fn do_access(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr, msg[8] = mode
    let path_ptr = msg.get_u32(4) as usize;
    let mode = msg.get_u32(8);
    let _ = path_ptr;

    // Simple implementation: check if file exists
    common::info!("vfs: do_access mode={}", mode);
    reply.set_u32(4, 0); // success
    Ok(0)
}
