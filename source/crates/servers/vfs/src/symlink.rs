//! Symbolic link support for VFS.
//!
//! This module implements symbolic links (symlinks) in VFS. A symbolic link is
//! a special file that contains a reference to another file or directory.
//! Unlike hard links, symbolic links can span across filesystems.

use crate::vnode;
use crate::comm::errors;
use alloc::vec::Vec;

/// Maximum symbolic link depth to prevent infinite loops
pub const MAX_SYMLINK_DEPTH: usize = 8;

/// Maximum target path length for symbolic links
pub const MAX_SYMLINK_TARGET: usize = 256;

/// Path resolution flags
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolveFlags {
    pub follow_symlinks: bool,    // Follow symbolic links (default: true)
    pub no_symlink_this: bool,    // Don't follow symlinks in the last component
    pub no_dots: bool,            // Reject . and .. components
    pub no_xdev: bool,            // Don't cross filesystem boundaries
}

impl Default for ResolveFlags {
    fn default() -> Self {
        Self {
            follow_symlinks: true,
            no_symlink_this: false,
            no_dots: false,
            no_xdev: false,
        }
    }
}

/// Symbolic link entry stored in vnode
#[derive(Debug, Clone)]
pub struct SymlinkEntry {
    pub inode: u32,
    pub target: [u8; MAX_SYMLINK_TARGET],
    pub target_len: usize,
}

impl SymlinkEntry {
    pub fn new(inode: u32, target: &[u8]) -> Self {
        let len = target.len().min(MAX_SYMLINK_TARGET - 1);
        let mut t = [0u8; MAX_SYMLINK_TARGET];
        t[..len].copy_from_slice(&target[..len]);
        
        Self {
            inode,
            target: t,
            target_len: len,
        }
    }

    pub fn get_target(&self) -> &[u8] {
        &self.target[..self.target_len]
    }

    pub fn get_target_str(&self) -> Option<&str> {
        core::str::from_utf8(self.get_target()).ok()
    }
}

/// Global symbolic link table (for symlinks that don't have vnodes)
static SYMLINK_TABLE: spin::Mutex<
    Option<FixedMap<u32, SymlinkEntry, 64>>
> = spin::Mutex::new(None);

/// Initialize the symbolic link subsystem
pub fn init() {
    let mut table = SYMLINK_TABLE.lock();
    *table = Some(FixedMap::new());
    common::info!("vfs: symlink subsystem initialized (max symlinks=64)");
}

// ============================================================================
// Symbolic Link Operations
// ============================================================================

/// Create a symbolic link
///
/// # Arguments
/// * `inode` - Inode number for the symlink
/// * `target` - Target path the symlink should point to
/// * `uid` - Owner UID
/// * `gid` - Owner GID
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn create(inode: u32, target: &[u8], uid: u32, gid: u32) -> Result<(), i32> {
    if target.len() >= MAX_SYMLINK_TARGET {
        return Err(errors::ENAMETOOLONG);
    }

    let entry = SymlinkEntry::new(inode, target);
    
    let mut table = SYMLINK_TABLE.lock();
    if let Some(ref mut map) = *table {
        match map.insert(inode, entry) {
            Ok(_) => {
                common::info!("vfs: symlink created inode={} target={:?}", 
                             inode, core::str::from_utf8(target).unwrap_or("(binary)"));
                Ok(())
            }
            Err(_) => Err(errors::ENOSPC),
        }
    } else {
        Err(errors::ENOSPC)
    }
}

/// Read a symbolic link target
///
/// # Arguments
/// * `inode` - Inode number of the symlink
///
/// # Returns
/// * `Ok(target)` - Target path
/// * `Err(errno)` - Error code
pub fn readlink(inode: u32) -> Result<Vec<u8>, i32> {
    let table = SYMLINK_TABLE.lock();
    if let Some(ref map) = *table {
        if let Some(entry) = map.get(&inode) {
            let mut result = Vec::new();
            let _ = result.extend_from_slice(entry.get_target());
            return Ok(result);
        }
    }
    Err(errors::ENOENT)
}

/// Remove a symbolic link
///
/// # Arguments
/// * `inode` - Inode number of the symlink to remove
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn unlink(inode: u32) -> Result<(), i32> {
    let mut table = SYMLINK_TABLE.lock();
    if let Some(ref mut map) = *table {
        if map.remove(&inode).is_some() {
            common::info!("vfs: symlink removed inode={}", inode);
            return Ok(());
        }
    }
    Err(errors::ENOENT)
}

/// Check if an inode is a symbolic link
pub fn is_symlink(inode: u32) -> bool {
    let table = SYMLINK_TABLE.lock();
    if let Some(ref map) = *table {
        map.contains_key(&inode)
    } else {
        false
    }
}

/// Get symlink entry
pub fn get_entry(inode: u32) -> Option<SymlinkEntry> {
    let table = SYMLINK_TABLE.lock();
    if let Some(ref map) = *table {
        map.get(&inode).cloned()
    } else {
        None
    }
}

/// Resolve a symbolic link (get the target)
/// 
/// This function resolves a symbolic link and returns the target path.
/// 
/// # Arguments
/// * `inode` - Inode number of the symlink
/// * `buf` - Buffer to store the resolved path
/// 
/// # Returns
/// * `Ok(len)` - Length of the target path
/// * `Err(errno)` - Error code
pub fn resolve(inode: u32, buf: &mut [u8]) -> Result<usize, i32> {
    let target = readlink(inode)?;
    let len = target.len().min(buf.len());
    buf[..len].copy_from_slice(&target[..len]);
    Ok(len)
}

/// Path resolution with symlink handling
///
/// This function walks a path, resolving symbolic links as needed.
/// It uses an iterative approach to avoid stack overflow from deep symlink chains.
///
/// # Arguments
/// * `path` - Path to resolve
/// * `flags` - Resolution flags
/// * `start_vnode` - Starting vnode index (0 for root)
/// * `uid` - User ID for permission checking
/// * `gid` - Group ID for permission checking
///
/// # Returns
/// * `Ok(vnode_idx)` - Resolved vnode index
/// * `Err(errno)` - Error code
pub fn resolve_path(
    path: &[u8],
    flags: ResolveFlags,
    _start_vnode: u16,
) -> Result<u16, i32> {
    use crate::path;
    use crate::mount;
    
    let mut components = path.split(|&b| b == b'/');
    
    // Skip leading empty component (for paths starting with /)
    if path.first() == Some(&b'/') {
        components.next();
    }
    
    let mut current_inode: u32 = 0;
    let mut depth = 0;
    let mut symlink_followed = false;
    
    // Get starting point from mount table
    if let Some((fs_ep, root_ino, _)) = mount::lookup_mount(path) {
        current_inode = root_ino;
        common::debug!("vfs: resolve_path starting from mount fs_ep={} root_ino={}", fs_ep, root_ino);
    }
    
    for component in components {
        // Check for . and ..
        if flags.no_dots {
            if component == b"." || component == b".." {
                return Err(errors::EINVAL);
            }
        }
        
        if component == b"." || component.is_empty() {
            continue;
        }
        
        if component == b".." {
            // Go up one directory level
            // In a real implementation, this would look up the parent inode
            continue;
        }
        
        // Look up the component (path layer works on vnode indices and
        // reports errors through `common::Error`).
        let next_inode = match path::lookup_component(current_inode, component) {
            Ok(i) => i as u32,
            Err(_) => return Err(errors::ENOENT),
        };
        
        // Check if it's a symlink
        if is_symlink(next_inode) {
            if flags.follow_symlinks && (!flags.no_symlink_this || depth > 0) {
                depth += 1;
                
                if depth > MAX_SYMLINK_DEPTH {
                    common::warn!("vfs: symlink loop detected at depth {}", depth);
                    return Err(errors::ELOOP);
                }
                
                // Read the symlink target
                let target = readlink(next_inode)?;
                symlink_followed = true;
                
                // Continue resolution with the target
                // This is a simplified version - real implementation would
                // need to handle relative paths correctly
                common::debug!("vfs: followed symlink inode={} target={:?}", 
                              next_inode, core::str::from_utf8(&target).unwrap_or("(binary)"));
                
                // For now, just continue with the next inode
                // A full implementation would restart resolution from the target
                current_inode = next_inode;
            } else {
                // Return the symlink vnode itself
                return Ok(vnode::lookup(0, next_inode).unwrap_or(u16::MAX));
            }
        } else {
            current_inode = next_inode;
        }
    }
    
    // Return the final vnode
    Ok(vnode::lookup(0, current_inode).unwrap_or(u16::MAX))
}

/// Check if following a symlink would cross a mount point
///
/// # Arguments
/// * `inode` - Inode of the symlink
/// * `target_inode` - Inode the symlink points to
///
/// # Returns
/// * `true` if crossing mount point
/// * `false` if staying within same filesystem
pub fn would_cross_mount(_inode: u32, _target_inode: u32) -> bool {
    // In a real implementation, compare mount points of source and target
    // For now, return false (allow all)
    false
}

// ============================================================================
// Symlink Path Handling
// ============================================================================

/// Normalize a path, resolving . and .. components
pub fn normalize_path(path: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    let mut components = path.split(|&b| b == b'/');
    
    // Handle leading /
    if path.first() == Some(&b'/') {
        let _ = result.push(b'/');
        components.next();
    }
    
    for component in components {
        if component.is_empty() || component == b"." {
            continue;
        }
        
        if component == b".." {
            // Go up one level if possible
            // Remove last component (but not the leading /)
            let start = if result.first() == Some(&b'/') { 1 } else { 0 };
            if result.len() > start {
                // Find last /
                let last_slash = result[..start].len() 
                    + result[start..].iter().rposition(|&b| b == b'/').unwrap_or(0);
                result.truncate(last_slash.max(start));
            }
            continue;
        }
        
        // Add / if needed
        if result.last() != Some(&b'/') && !result.is_empty() {
            let _ = result.push(b'/');
        }
        
        // Add component
        let _ = result.extend_from_slice(component);
    }
    
    // Ensure path ends with / for directories
    if result.is_empty() || result.last() != Some(&b'/') {
        // Don't add trailing / for regular paths
    }
    
    // Handle empty path
    if result.is_empty() {
        let _ = result.push(b'.');
    }
    
    result
}

/// Join a directory path with a name
pub fn join_path(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    
    // Add directory
    let _ = result.extend_from_slice(dir);
    
    // Ensure / between
    if result.last() != Some(&b'/') && !name.starts_with(b"/") {
        let _ = result.push(b'/');
    }
    
    // Add name
    let _ = result.extend_from_slice(name);
    
    result
}

/// Get the directory part of a path
pub fn dirname(path: &[u8]) -> &[u8] {
    if path == b"/".as_slice() {
        return b"/".as_slice();
    }
    
    if let Some(last) = path.iter().rposition(|&b| b == b'/') {
        if last == 0 {
            return b"/".as_slice();
        }
        return &path[..last];
    }
    
    b".".as_slice()
}

/// Get the name part of a path
pub fn basename(path: &[u8]) -> &[u8] {
    if path == b"/".as_slice() {
        return b"/".as_slice();
    }
    
    if let Some(last) = path.iter().rposition(|&b| b == b'/') {
        if last + 1 < path.len() {
            return &path[last + 1..];
        }
        return b".".as_slice();
    }
    
    path
}

// ============================================================================
// Statistics
// ============================================================================

#[derive(Debug, Default)]
pub struct SymlinkStats {
    pub max_symlinks: usize,
    pub active: usize,
    pub max_depth_reached: usize,
}

pub fn get_stats() -> SymlinkStats {
    let table = SYMLINK_TABLE.lock();
    let mut stats = SymlinkStats::default();
    stats.max_symlinks = 64;
    
    if let Some(ref map) = *table {
        stats.active = map.len();
    }
    
    stats
}

// ============================================================================
// VFS Message Handler Interface (do_* functions)
// ============================================================================

use common::error::Error;
use common::RawMessage;
use crate::FixedMap;

/// Handle symlink() system call
pub fn do_symlink(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = target_ptr (user space)
    // msg[8] = linkpath_ptr (user space)
    // In a full implementation, we would:
    // 1. Copy target from user space
    // 2. Look up parent directory of linkpath
    // 3. Create new inode with symlink type
    // 4. Store target path in inode
    // 5. Create directory entry

    common::info!("vfs: do_symlink called - not fully implemented");

    // Return ENOSYS to indicate this needs FS support
    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// Handle readlink() system call
pub fn do_readlink(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = path_ptr (user space)
    // msg[8] = buf_ptr (user space)
    // msg[12] = bufsiz

    let _path_ptr = msg.get_u32(4) as usize;
    let buf_ptr = msg.get_u32(8) as usize;
    let bufsiz = msg.get_u32(12) as usize;

    common::info!("vfs: do_readlink path=0x{:x} buf=0x{:x} size={}",
                  _path_ptr, buf_ptr, bufsiz);

    // In a full implementation:
    // 1. Look up path to get the symlink inode
    // 2. Read target path from inode
    // 3. Copy to user buffer at buf_ptr

    // For now, return 0 (no data)
    reply.set_u32(4, 0);
    Ok(0)
}

/// Handle symlinkat() system call
pub fn do_symlinkat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = target_ptr (user space)
    // msg[8] = newdirfd (directory fd)
    // msg[12] = linkpath_ptr (user space)

    common::info!("vfs: do_symlinkat called - not fully implemented");

    reply.set_u32(4, Error::NoSys.errno() as u32);
    Err(Error::NoSys)
}

/// Handle readlinkat() system call
pub fn do_readlinkat(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    // msg[4] = dfd (directory fd)
    // msg[8] = path_ptr (user space)
    // msg[12] = buf_ptr (user space)
    // msg[16] = bufsiz

    let _dfd = msg.get_u32(4) as usize;
    let _path_ptr = msg.get_u32(8) as usize;
    let buf_ptr = msg.get_u32(12) as usize;
    let bufsiz = msg.get_u32(16) as usize;

    common::info!("vfs: do_readlinkat dfd={} buf=0x{:x} size={}",
                  _dfd, buf_ptr, bufsiz);

    // Same as readlink for now
    reply.set_u32(4, 0);
    Ok(0)
}
