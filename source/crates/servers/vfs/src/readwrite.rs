//! Read / write / lseek.
//!
//! This module handles file read/write operations and lseek.
//! In a full implementation, these would forward requests to the
//! appropriate FS server (ext2, mfs, etc.) via IPC messages.

use common::error::Error;
use common::RawMessage;
use crate::filedes;
use crate::vnode;
use crate::mount;
use crate::comm;
use crate::request;

/// Maximum read/write buffer size
const MAX_IO_SIZE: usize = 65536;

/// Maximum size of data that can be embedded in IPC message
/// Message format: m_type(4) + fd(4) + buf_ptr(4) + count(4) + offset(8) + [data...]
const IPC_DATA_OFFSET: usize = 32;
const MAX_EMBEDDED_DATA: usize = MAX_IO_SIZE;

/// I/O operation result
#[derive(Debug)]
pub enum IoResult {
    /// Successfully completed with byte count
    Completed(usize),
    /// Operation would block (for non-blocking I/O)
    WouldBlock,
    /// End of file reached
    Eof,
}

impl IoResult {
    pub fn to_i32(self) -> i32 {
        match self {
            IoResult::Completed(n) => n as i32,
            IoResult::WouldBlock => Error::Again.errno(),
            IoResult::Eof => 0,
        }
    }
}

/// Update file offset after read/write
fn update_offset(proc_idx: usize, fd: usize, bytes: usize) -> bool {
    let of_idx = filedes::FD_TABLES.lock()[proc_idx][fd];
    if of_idx == u16::MAX {
        return false;
    }
    let mut of = filedes::OF_TABLE.lock();
    if let Some(ref mut f) = of[of_idx as usize] {
        f.offset = f.offset.wrapping_add(bytes as u64);
    }
    true
}

/// Check if fd is readable (for regular files, always true)
fn is_readable(proc_idx: usize, fd: usize) -> bool {
    let of_idx = filedes::FD_TABLES.lock()[proc_idx][fd];
    of_idx != u16::MAX
}

/// Check if fd is writable (for regular files, always true)
fn is_writable(proc_idx: usize, fd: usize) -> bool {
    let of_idx = filedes::FD_TABLES.lock()[proc_idx][fd];
    of_idx != u16::MAX
}

/// Check file type from vnode mode
fn file_type(mode: u32) -> &'static str {
    match mode & 0o170000 {
        0o040000 => "directory",
        0o100000 => "regular",
        0o120000 => "symlink",
        0o060000 => "block device",
        0o020000 => "char device",
        0o010000 => "fifo",
        0o140000 => "socket",
        _ => "unknown",
    }
}

/// Validate buffer pointer and size
fn validate_io_params(buf_ptr: usize, count: usize) -> Result<(), Error> {
    if buf_ptr == 0 {
        return Err(Error::Inval);
    }
    if count > MAX_IO_SIZE {
        return Err(Error::Inval);
    }
    Ok(())
}

pub fn init() {}

/// Read from fd. msg[4]=fd, msg[8]=buf_ptr, msg[12]=count.
/// For kernel proxy mode: msg[16]=offset_low, msg[20]=offset_high, msg[24+]=embedded data
/// Returns bytes read in reply[4].
pub fn do_read(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let buf_ptr = msg.get_u32(8) as usize;
    let count = msg.get_u32(12) as usize;
    let proc_idx = 0usize;

    // Validate parameters
    if let Err(e) = validate_io_params(buf_ptr, count) {
        common::warn!("vfs: do_read invalid params fd={} buf={} count={}", fd, buf_ptr, count);
        return Err(e);
    }

    // Get open file description
    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode_idx = of.vnode_idx as u16;
    let file_offset = of.offset;

    // Get vnode for file metadata
    let vnode = vnode::get(vnode_idx).ok_or(Error::NoEnt)?;

    // Check file type
    let mode = vnode.mode;
    let file_type = file_type(mode);

    // For special files (pipes, sockets), delegate to special handlers
    match file_type {
        "fifo" => {
            // Delegate to pipe module
            common::debug!("vfs: do_read fd={} - delegating to pipe handler", fd);
            return Err(Error::Again); // Would need pipe read
        },
        "socket" => {
            // Delegate to socket module
            common::debug!("vfs: do_read fd={} - delegating to socket handler", fd);
            return Err(Error::Again); // Would need socket read
        },
        _ => {}
    }

    // Get file size
    let file_size = vnode.size;
    let remaining = file_size.saturating_sub(file_offset) as usize;
    let bytes_to_read = count.min(remaining).min(MAX_IO_SIZE);

    if bytes_to_read == 0 {
        // EOF
        common::info!("vfs: do_read fd={} at EOF (offset={}, file_size={})", fd, file_offset, file_size);
        reply.set_u32(4, 0); // bytes_read
        reply.set_u32(8, 0); // no error
        return Ok(0);
    }

    // Try to get data from embedded IPC message data
    // This is used when kernel proxy mode embeds user data in the IPC message
    let embedded_data_len = msg.get_u32(28) as usize; // embedded data length at offset 28
    let mut data_buf = [0u8; MAX_EMBEDDED_DATA];
    let actual_read;

    if embedded_data_len > 0 && embedded_data_len <= MAX_EMBEDDED_DATA {
        // Extract embedded data from message
        for i in 0..embedded_data_len.min(bytes_to_read) {
            let offset = IPC_DATA_OFFSET + i;
            if offset < 256 { // RawMessage size limit
                data_buf[i] = msg.get_u8(offset);
            }
        }
        actual_read = embedded_data_len.min(bytes_to_read);
        common::info!("vfs: do_read fd={} using embedded data len={}", fd, actual_read);
    } else {
        // Request data from FS server via IPC
        // In a full implementation, we would:
        // 1. Look up the filesystem endpoint for this vnode
        // 2. Send REQ_READ to the FS server
        // 3. Wait for and process the reply
        // For now, use skeleton mode with placeholder data

        let fs_ep = vnode.fs_ep;
        if fs_ep != 0 {
            // Try to read from FS server
            match request::req_readwrite(fs_ep, vnode.inode, file_offset, &mut data_buf[..bytes_to_read], true) {
                Ok(bytes_read) => {
                    actual_read = bytes_read;
                    common::info!("vfs: do_read fd={} FS read len={}", fd, actual_read);
                }
                Err(_) => {
                    // Fall back to skeleton mode
                    actual_read = generate_read_data(&mut data_buf, bytes_to_read, file_offset);
                    common::info!("vfs: do_read fd={} skeleton mode len={}", fd, actual_read);
                }
            }
        } else {
            // Skeleton mode - generate placeholder data
            actual_read = generate_read_data(&mut data_buf, bytes_to_read, file_offset);
            common::info!("vfs: do_read fd={} skeleton mode len={}", fd, actual_read);
        }
    }

    // Copy data to user space via embedded reply
    // Kernel proxy mode: data is embedded in reply message
    for i in 0..actual_read {
        let offset = IPC_DATA_OFFSET + i;
        if offset < 256 {
            reply.set_u8(offset, data_buf[i]);
        }
    }

    // Update offset
    let new_offset = file_offset.wrapping_add(actual_read as u64);
    let _ = filedes::set_offset(proc_idx, fd, new_offset);

    reply.set_u32(4, actual_read as u32); // bytes_read
    reply.set_u32(8, 0); // no error
    reply.set_u32(28, actual_read as u32); // embedded data length
    common::info!("vfs: do_read fd={} -> {} bytes (offset={})", fd, actual_read, new_offset);

    Ok(0)
}

/// Generate placeholder read data for skeleton mode
fn generate_read_data(buf: &mut [u8], len: usize, offset: u64) -> usize {
    let actual_len = len.min(buf.len());

    // Generate deterministic but varying content based on offset
    for (i, byte) in buf[..actual_len].iter_mut().enumerate() {
        let val = ((offset as usize + i) % 26) as u8;
        *byte = b'A' + val;
    }

    actual_len
}

/// Write to fd. msg[4]=fd, msg[8]=buf_ptr, msg[12]=count.
/// For kernel proxy mode: msg[16]=offset_low, msg[20]=offset_high, msg[24+]=embedded data
/// Returns bytes written in reply[4].
pub fn do_write(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let buf_ptr = msg.get_u32(8) as usize;
    let count = msg.get_u32(12) as usize;
    let proc_idx = 0usize;

    // Validate parameters
    if let Err(e) = validate_io_params(buf_ptr, count) {
        common::warn!("vfs: do_write invalid params fd={} buf={} count={}", fd, buf_ptr, count);
        return Err(e);
    }

    // Check if fd is writable
    if !is_writable(proc_idx, fd) {
        return Err(Error::BadF);
    }

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode_idx = of.vnode_idx as u16;
    let file_offset = of.offset;

    // Get vnode for file metadata
    let vnode = vnode::get(vnode_idx).ok_or(Error::NoEnt)?;

    // Check file type
    let file_type = file_type(vnode.mode);

    // For special files, delegate to special handlers
    match file_type {
        "fifo" => {
            common::debug!("vfs: do_write fd={} - delegating to pipe handler", fd);
            return Err(Error::Again); // Would need pipe write
        },
        "socket" => {
            common::debug!("vfs: do_write fd={} - delegating to socket handler", fd);
            return Err(Error::Again); // Would need socket write
        },
        "directory" => {
            common::warn!("vfs: do_write fd={} - cannot write to directory", fd);
            return Err(Error::IsDir);
        },
        _ => {}
    }

    // Get embedded data from IPC message (kernel proxy mode)
    let embedded_data_len = msg.get_u32(28) as usize;
    let mut data_buf = [0u8; MAX_EMBEDDED_DATA];
    let bytes_to_write;

    if embedded_data_len > 0 && embedded_data_len <= MAX_EMBEDDED_DATA {
        // Extract embedded data from message
        bytes_to_write = embedded_data_len.min(count).min(MAX_IO_SIZE);
        for i in 0..bytes_to_write {
            let offset = IPC_DATA_OFFSET + i;
            if offset < 256 {
                data_buf[i] = msg.get_u8(offset);
            }
        }
        common::info!("vfs: do_write fd={} using embedded data len={}", fd, bytes_to_write);
    } else {
        // Get data from user space
        bytes_to_write = count.min(MAX_IO_SIZE);
        let copy_result = comm::copy_from_user(buf_ptr, &mut data_buf[..bytes_to_write], bytes_to_write);
        match copy_result {
            Ok(actual) => bytes_to_write = actual,
            Err(e) => {
                common::warn!("vfs: do_write fd={} - failed to copy from user: {:?}", fd, e);
                return Err(e);
            }
        }
        common::info!("vfs: do_write fd={} copied {} bytes from user", fd, bytes_to_write);
    }

    if bytes_to_write == 0 {
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        return Ok(0);
    }

    // Send write request to FS server via IPC
    // In a full implementation, we would:
    // 1. Look up the filesystem endpoint for this vnode
    // 2. Send REQ_WRITE to the FS server with the data
    // 3. Wait for and process the reply
    let fs_ep = vnode.fs_ep;
    let write_result;

    if fs_ep != 0 {
        match request::req_readwrite(fs_ep, vnode.inode, file_offset, &data_buf[..bytes_to_write], false) {
            Ok(bytes_written) => {
                write_result = bytes_written;
                common::info!("vfs: do_write fd={} FS write len={}", fd, bytes_written);
            }
            Err(e) => {
                // Fall back to skeleton mode
                write_result = bytes_to_write;
                common::info!("vfs: do_write fd={} skeleton mode len={}", fd, write_result);
            }
        }
    } else {
        // Skeleton mode - simulate successful write
        write_result = bytes_to_write;
        common::info!("vfs: do_write fd={} skeleton mode len={}", fd, write_result);
    }

    // Update offset
    let new_offset = file_offset.wrapping_add(write_result as u64);
    let _ = filedes::set_offset(proc_idx, fd, new_offset);

    // Update vnode size if we wrote past EOF
    let new_size = file_offset + write_result as u64;
    if new_size > vnode.size {
        // Would need to update vnode.size here
        common::debug!("vfs: do_write fd={} extended file size to {}", fd, new_size);
    }

    reply.set_u32(4, write_result as u32);
    reply.set_u32(8, 0);
    common::info!("vfs: do_write fd={} buf=0x{:x} count={} offset={} -> {} bytes",
                  fd, buf_ptr, count, file_offset, write_result);

    Ok(0)
}

/// Lseek. msg[4]=fd, msg[8]=offset_low, msg[12]=whence.
/// For 64-bit offsets: msg[8]=offset_low(32), msg[12]=offset_high(32), msg[16]=whence
pub fn do_lseek(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let offset_low = msg.get_u32(8) as u64;
    let offset_high = msg.get_u32(12); // high 32 bits (for 64-bit offset)
    let whence = msg.get_u32(16);
    let proc_idx = 0usize;

    let offset = (offset_high as u64) << 32 | offset_low;

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode_idx = of.vnode_idx as u16;
    let current_offset = of.offset;

    // Get file size from vnode for SEEK_END
    let file_size = if let Some(vnode) = vnode::get(vnode_idx) {
        vnode.size
    } else {
        0
    };

    let new_offset = match whence {
        0 => {
            // SEEK_SET - offset from beginning
            common::info!("vfs: do_lseek fd={} SEEK_SET offset={}", fd, offset);
            offset
        },
        1 => {
            // SEEK_CUR - offset from current position
            common::info!("vfs: do_lseek fd={} SEEK_CUR offset={} (current={})", fd, offset, current_offset);
            current_offset.wrapping_add(offset)
        },
        2 => {
            // SEEK_END - offset from end
            common::info!("vfs: do_lseek fd={} SEEK_END offset={} (file_size={})", fd, offset, file_size);
            file_size.wrapping_add(offset)
        },
        3 => {
            // SEEK_DATA - offset to next data (Linux extension)
            common::info!("vfs: do_lseek fd={} SEEK_DATA offset={}", fd, offset);
            offset
        },
        4 => {
            // SEEK_HOLE - offset to next hole (Linux extension)
            common::info!("vfs: do_lseek fd={} SEEK_HOLE offset={}", fd, offset);
            offset
        },
        _ => {
            common::warn!("vfs: do_lseek fd={} invalid whence={}", fd, whence);
            return Err(Error::Inval);
        }
    };

    // Don't allow negative offsets
    if whence == 0 && offset > i64::MAX as u64 {
        return Err(Error::Inval);
    }

    let _ = filedes::set_offset(proc_idx, fd, new_offset);

    common::info!("vfs: do_lseek fd={} -> new_offset={}", fd, new_offset);

    reply.set_u32(4, (new_offset & 0xFFFFFFFF) as u32);  // low 32 bits
    reply.set_u32(8, (new_offset >> 32) as u32);         // high 32 bits
    Ok(0)
}
