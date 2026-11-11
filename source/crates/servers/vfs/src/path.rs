//! Path lookup and normalization.
//!
//! This module implements path resolution, lookup, and normalization for the VFS layer.
//! It provides canonical path computation, symlink resolution, and mount point handling.

use alloc::vec::Vec;

use common::error::Error;
use crate::vnode;
use crate::mount;
use crate::filedes;
use crate::request;

const PATH_MAX: usize = 256;
const MAX_SYMLINK_RECURSE: usize = 40;  // POSIX_SYMLOOP_MAX
const MAX_CANONICAL_PATH: usize = 4096;

/// Path resolution flags
pub const PATH_NO_DOTDOT: u32 = 0x0001;
pub const PATH_NO_SYMLINK: u32 = 0x0002;
pub const PATH_EXPLICIT_PARENT: u32 = 0x0004;
pub const PATH_TRACK_BLOCK: u32 = 0x0008;
pub const PATH_GETNODE: u32 = 0x0010;
pub const TRAIL_SLASH: u32 = 0x0020;
pub const PATH_IS_TRAILING_DIR: u32 = 0x0040;

/// Path component types
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathComponentType {
    Dot,
    DotDot,
    Normal,
    Symlink,
}

/// Lookup error types
#[derive(Debug, Clone, Copy)]
pub enum LookupError {
    NotFound,
    PermissionDenied,
    NotADirectory,
    IsADirectory,
    LoopDetected,
    NameTooLong,
    TooManySymlinks,
    IOError,
    NoSpace,
    InvalidPath,
}

/// Path lookup state
#[derive(Debug)]
pub struct PathLookup {
    /// Starting vnode index
    pub start_idx: u16,
    /// Resolution flags
    pub flags: u32,
    /// Process index for relative paths
    pub proc_idx: usize,
    /// Last directory vnode index
    pub last_dir_idx: u16,
    /// Current vnode index during traversal
    pub current_idx: u16,
    /// Mount index
    pub mount_idx: u8,
    /// Whether we crossed a mount point
    pub crossed_mount: bool,
    /// Symlink resolution depth
    pub symlink_depth: usize,
    /// Last path component
    pub last_component: [u8; PATH_MAX],
    /// Length of last component
    pub last_component_len: usize,
}

impl PathLookup {
    /// Create a new path lookup state
    pub fn new(start_idx: u16, flags: u32, proc_idx: usize) -> Self {
        Self {
            start_idx,
            flags,
            proc_idx,
            last_dir_idx: 0,
            current_idx: 0,
            mount_idx: 0,
            crossed_mount: false,
            symlink_depth: 0,
            last_component: [0u8; PATH_MAX],
            last_component_len: 0,
        }
    }
}

impl LookupError {
    /// Convert to errno
    pub fn to_errno(&self) -> i32 {
        match self {
            LookupError::NotFound => -2,
            LookupError::PermissionDenied => -13,
            LookupError::NotADirectory => -20,
            LookupError::IsADirectory => -21,
            LookupError::LoopDetected => -40,
            LookupError::NameTooLong => -36,
            LookupError::TooManySymlinks => -40,
            LookupError::IOError => -5,
            LookupError::NoSpace => -28,
            LookupError::InvalidPath => -22,
        }
    }
}

pub fn init() {
    common::info!("vfs: path subsystem initialized (max_symlink_depth={})", MAX_SYMLINK_RECURSE);
}

/// Skip leading slashes in path
pub fn skip_slashes(path: &[u8]) -> &[u8] {
    let mut p = path;
    while !p.is_empty() && p[0] == b'/' {
        p = &p[1..];
    }
    p
}

/// Get the next path component
pub fn next_component(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let p = skip_slashes(path);
    if p.is_empty() {
        return None;
    }

    let null_pos = p.iter().position(|&c| c == b'/').unwrap_or(p.len());
    let component = &p[..null_pos];
    let remaining = &p[null_pos..];

    Some((component, skip_slashes(remaining)))
}

/// Normalize a path by removing redundant components.
///
/// Handles:
/// - Multiple consecutive slashes (-> single slash)
/// - Trailing slashes (removed unless path is "/")
/// - "." components (removed)
/// - ".." components (resolved if possible)
///
/// # Arguments
/// * `path` - Input path
/// * `cwd` - Current working directory for relative paths
///
/// # Returns
/// * `Ok(normalized_path)` - The normalized path
pub fn normalize_path(path: &[u8], cwd: Option<&[u8]>) -> Result<Vec<u8>, Error> {
    let mut result = Vec::new();
    let mut path = path;

    // Handle relative paths
    if !path.is_empty() && path[0] != b'/' {
        if let Some(c) = cwd {
            // Prepend CWD
            result.extend_from_slice(c);
            if !result.is_empty() && result.last() != Some(&b'/') {
                result.push(b'/');
            }
        }
    }

    // Process path components
    while !path.is_empty() || result.is_empty() {
        // Skip leading slashes
        while !path.is_empty() && path[0] == b'/' {
            path = &path[1..];
        }

        if path.is_empty() {
            break;
        }

        // Find next slash or end
        let slash_pos = path.iter().position(|&c| c == b'/').unwrap_or(path.len());
        let component = &path[..slash_pos];
        path = &path[slash_pos..];

        // Skip empty components
        if component.is_empty() {
            continue;
        }

        // Handle "."
        if component == b"." {
            continue;
        }

        // Handle ".."
        if component == b".." {
            // Find last component to remove
            let mut last_slash = result.iter().rposition(|&c| c == b'/');
            if let Some(pos) = last_slash {
                if pos > 0 {
                    result.truncate(pos);
                } else {
                    result.clear();
                }
            } else if !result.is_empty() {
                result.clear();
            }
            continue;
        }

        // Regular component
        if result.is_empty() || result.last() != Some(&b'/') {
            result.push(b'/');
        }
        result.extend_from_slice(component);
    }

    // Handle empty result (means root)
    if result.is_empty() {
        result.push(b'/');
    }

    Ok(result)
}

/// Compute the canonical (absolute, normalized) path.
///
/// # Arguments
/// * `path` - Input path (relative or absolute)
/// * `proc_idx` - Process index for CWD resolution
///
/// # Returns
/// * `Ok(canonical_path)` - The canonical path
pub fn canonical_path(path: &[u8], proc_idx: usize) -> Result<Vec<u8>, Error> {
    // Get current working directory
    let cwd = filedes::get_cwd_path(proc_idx);

    // Normalize the path
    // `get_cwd_path` returns a fixed-size array, not a slice; borrow it.
    let cwd_slice: Option<&[u8]> = cwd.as_ref().map(|c| &c[..]);
    normalize_path(path, cwd_slice)
}

/// Resolve a symlink to its target.
///
/// This follows the symlink at the end of a path, returning the target.
/// Does not recursively resolve - caller must handle further resolution.
///
/// # Arguments
/// * `symlink_vnode` - Vnode index of the symlink
///
/// # Returns
/// * `Ok(target)` - The symlink target
/// * `Err(Error::Loop)` - Too many symlinks
pub fn resolve_symlink(symlink_vnode: u16) -> Result<Vec<u8>, Error> {
    // Get the symlink target from the vnode
    if let Some(target) = vnode::get_symlink_target(symlink_vnode) {
        Ok(target.as_slice().to_vec())
    } else {
        Err(Error::Loop)
    }
}

/// Fully resolve a path, following symlinks.
///
/// # Arguments
/// * `path` - Path to resolve
/// * `proc_idx` - Process index
/// * `max_depth` - Maximum symlink resolution depth
///
/// # Returns
/// * `Ok(vnode_idx)` - The resolved vnode index
/// * `Err(Error)` - Error during resolution
pub fn resolve_path(path: &[u8], proc_idx: usize, max_depth: usize) -> Result<u16, Error> {
    if max_depth > MAX_SYMLINK_RECURSE {
        return Err(Error::Loop);
    }

    // First normalize the path
    let normalized = canonical_path(path, proc_idx)?;

    // Look up the normalized path
    lookup(u16::MAX, &normalized, proc_idx)
        .ok_or(Error::NoEnt)
}

/// Look up `path` starting from `start_idx` (u16::MAX means use cwd)
pub fn lookup(start_idx: u16, path: &[u8], proc_idx: usize) -> Option<u16> {
    lookup_with_flags(start_idx, path, 0, proc_idx).map(|(idx, _)| idx)
}

/// Look up path with flags
pub fn lookup_with_flags(start_idx: u16, path: &[u8], flags: u32, proc_idx: usize) -> Option<(u16, u8)> {
    let path = skip_slashes(path);

    if path.is_empty() {
        if start_idx == u16::MAX {
            let (cwd_idx, _) = filedes::get_cwd(proc_idx);
            return Some((cwd_idx as u16, 0));
        }
        return Some((start_idx, 0));
    }

    let mut state = PathLookup::new(start_idx, flags, proc_idx);

    state.current_idx = if start_idx == u16::MAX {
        let (cwd_idx, _) = filedes::get_cwd(proc_idx);
        if cwd_idx == 0 {
            if let Some((fs_ep, _root_ino, _)) = mount::lookup_mount(b"/") {
                vnode::lookup(fs_ep, 1).unwrap_or(2) as u16
            } else {
                2
            }
        } else {
            cwd_idx as u16
        }
    } else {
        start_idx
    };

    state.last_dir_idx = state.current_idx;

    // Owned pending path: symlink targets replace it in place, so iteration
    // works on a local buffer rather than borrowing the caller's path.
    let mut pending: Vec<u8> = path.to_vec();
    let mut pos = 0usize;

    loop {
        // Split off the next component (POSIX: runs of '/' separate them).
        while pos < pending.len() && pending[pos] == b'/' {
            pos += 1;
        }
        if pos >= pending.len() {
            break;
        }
        let start = pos;
        while pos < pending.len() && pending[pos] != b'/' {
            pos += 1;
        }

        // Copy the component out so the buffer can be rewritten for symlinks.
        let mut comp_buf = [0u8; PATH_MAX];
        let comp_len = (pos - start).min(PATH_MAX - 1);
        comp_buf[..comp_len].copy_from_slice(&pending[start..start + comp_len]);
        let component = &comp_buf[..comp_len];

        state.last_dir_idx = state.current_idx;
        state.last_component[..comp_len].copy_from_slice(&component[..comp_len]);
        state.last_component_len = comp_len;

        if component == b"." {
            continue;
        }

        // Resolve the component through the FS server (REQ_LOOKUP). ".." is
        // a normal component here: the FS resolves it via the parent inode.
        let dir_vnode = vnode::get(state.current_idx)?;
        let fs_ep = dir_vnode.fs_ep;
        if fs_ep == 0 {
            return None;
        }

        let (child_inode, child_mode, child_size) =
            match request::req_lookup(fs_ep, dir_vnode.inode, component) {
                Ok(v) => v,
                Err(_) => return None, // ENOENT from the FS or transport failure
            };

        let child_idx = vnode::lookup(fs_ep, child_inode)?;
        state.current_idx = child_idx;

        // Refresh cached attributes from the authoritative lookup reply.
        vnode::set_attr(child_idx, child_mode, child_size);

        // Handle symlink following: splice the target in front of the rest
        // of the path and restart resolution.
        if flags & PATH_NO_SYMLINK == 0 && vnode::is_symlink(child_idx) {
            state.symlink_depth += 1;
            if state.symlink_depth > MAX_SYMLINK_RECURSE {
                return None;
            }
            let target = vnode::get_symlink_target(child_idx)?;
            let rest: Vec<u8> = pending[pos..].to_vec();
            pending.clear();
            pending.extend_from_slice(&target);
            if pending.last() != Some(&b'/') && !rest.is_empty() {
                pending.push(b'/');
            }
            pending.extend_from_slice(&rest);
            if target.first() == Some(&b'/') {
                // Absolute target: restart at the root directory.
                state.current_idx = if let Some((root_fs_ep, root_ino, _)) =
                    mount::lookup_mount(b"/")
                {
                    vnode::lookup(root_fs_ep, root_ino).unwrap_or(2) as u16
                } else {
                    2
                };
            }
            pos = 0;
            continue;
        }

        // Handle mount points
        if let Some(m_idx) = vnode::get_mount(state.current_idx) {
            if m_idx != state.mount_idx && state.mount_idx != 0 {
                state.crossed_mount = true;
            }
            state.mount_idx = m_idx;
        }
    }

    Some((state.current_idx, state.mount_idx))
}

/// Get the parent directory and final component of a path
pub fn get_parent(path: &[u8], proc_idx: usize) -> Option<(u16, usize)> {
    let path = skip_slashes(path);
    if path.is_empty() {
        return None;
    }

    let mut last_slash = 0;
    for (i, &c) in path.iter().enumerate() {
        if c == b'/' {
            last_slash = i;
        }
    }

    let parent_idx = if last_slash == 0 && !path.is_empty() && path[0] != b'/' {
        let (cwd_idx, _) = filedes::get_cwd(proc_idx);
        cwd_idx as u16
    } else {
        let parent_path = if last_slash == 0 {
            b"/"
        } else {
            &path[..last_slash]
        };
        lookup(u16::MAX, parent_path, proc_idx)?
    };

    Some((parent_idx, last_slash + 1))
}

/// Check if a path exists
pub fn path_exists(path: &[u8], proc_idx: usize) -> bool {
    lookup(u16::MAX, path, proc_idx).is_some()
}

/// Check if a path is a directory
pub fn is_dir_path(path: &[u8], proc_idx: usize) -> bool {
    lookup(u16::MAX, path, proc_idx)
        .map(|idx| vnode::is_dir(idx))
        .unwrap_or(false)
}

/// Check if a path is a regular file
pub fn is_file_path(path: &[u8], proc_idx: usize) -> bool {
    lookup(u16::MAX, path, proc_idx)
        .map(|idx| vnode::is_file(idx))
        .unwrap_or(false)
}

/// Check if a path is a symbolic link
pub fn is_symlink_path(path: &[u8], proc_idx: usize) -> bool {
    lookup(u16::MAX, path, proc_idx)
        .map(|idx| vnode::is_symlink(idx))
        .unwrap_or(false)
}

/// Get error code for lookup failure
/// Resolve a single path component starting from an inode index.
///
/// Used by symlink resolution, which walks one component at a time. The
/// component is a relative path with no separators, so the full lookup runs
/// with no process CWD context (proc_idx 0).
pub fn lookup_component(start_idx: u32, component: &[u8]) -> Result<u16, Error> {
    let start = u16::try_from(start_idx).unwrap_or(0);
    lookup_with_flags(start, component, 0, 0)
        .map(|(idx, _)| idx)
        .ok_or(Error::NoEnt)
}

pub fn lookup_error(reason: LookupError) -> i32 {
    reason.to_errno()
}

/// Extract directory name from a path.
pub fn dirname(path: &[u8]) -> &[u8] {
    let path = skip_slashes(path);
    if path.is_empty() {
        return b".";
    }

    let last_slash = path.iter().rposition(|&c| c == b'/');
    match last_slash {
        Some(0) => b"/",
        Some(pos) => &path[..pos],
        None => b".",
    }
}

/// Extract base name from a path.
pub fn basename(path: &[u8]) -> &[u8] {
    let path = skip_slashes(path);
    if path.is_empty() {
        return b".";
    }

    let last_slash = path.iter().rposition(|&c| c == b'/');
    match last_slash {
        Some(pos) => &path[pos + 1..],
        None => path,
    }
}

/// Join two path components.
pub fn join_path(base: &[u8], name: &[u8]) -> Vec<u8> {
    let mut result = Vec::from(base);

    // Ensure exactly one slash between components
    if !result.is_empty() && result.last() != Some(&b'/') {
        result.push(b'/');
    }

    // Remove leading slashes from name
    let name = skip_slashes(name);
    result.extend_from_slice(name);

    result
}
