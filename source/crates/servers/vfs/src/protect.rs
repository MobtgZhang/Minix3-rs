//! VFS protection and access control.
//!
//! This module implements file system protection checks similar to Minix3's
//! `references/minix/minix/servers/vfs/protect.c`.
//!
//! It provides:
//! - Permission checking (forbidden function)
//! - chmod/fchmod implementation
//! - chown/fchown implementation
//! - access() system call

#![no_std]

use crate::vnode::{self, Vnode};

// ============================================================================
// Permission Constants
// ============================================================================

/// Permission bits
pub const R_BIT: u32 = 0o004;  // Read
pub const W_BIT: u32 = 0o002;  // Write
pub const X_BIT: u32 = 0o001;  // Execute

/// File type bits
pub const I_TYPE: u32 = 0o170000;  // File type mask
pub const I_REGULAR: u32 = 0o100000;  // Regular file
pub const I_DIRECTORY: u32 = 0o040000;  // Directory
pub const I_CHAR_SPECIAL: u32 = 0o020000;  // Character device
pub const I_BLOCK_SPECIAL: u32 = 0o060000;  // Block device
pub const I_NAMED_PIPE: u32 = 0o010000;  // Named pipe
pub const I_SYMLINK: u32 = 0o120000;  // Symbolic link
pub const I_SOCKET: u32 = 0o140000;  // Socket

/// Special bits
pub const I_SET_UID: u32 = 0o004000;  // Set user ID
pub const I_SET_GID: u32 = 0o002000;  // Set group ID
pub const I_STICKY: u32 = 0o001000;  // Sticky bit

/// Superuser UID
pub const SU_UID: u32 = 0;

/// Maximum supplementary groups per process
pub const NGROUPS_MAX: usize = 32;

// ============================================================================
// Access Mode Constants (for access() system call)
// ============================================================================

/// Check for read permission
pub const R_OK: u32 = 0;
/// Check for write permission
pub const W_OK: u32 = 1;
/// Check for execute permission
pub const X_OK: u32 = 2;
/// Check for existence
pub const F_OK: u32 = 4;

// ============================================================================
// Error Codes
// ============================================================================

/// Permission denied
pub const EACCES: i32 = 13;
/// Not owner
pub const ENOTOWN: i32 = 1;  // Simplified
/// Read-only file system
pub const EROFS: i32 = 30;

// ============================================================================
// Process Credentials
// ============================================================================

/// Process credentials for permission checking
#[derive(Copy, Clone, Default)]
pub struct ProcessCreds {
    pub euid: u32,   // Effective user ID
    pub egid: u32,   // Effective group ID
    pub ruid: u32,   // Real user ID
    pub rgid: u32,   // Real group ID
    pub supp_groups: [u32; NGROUPS_MAX],
    pub num_groups: usize,
}

impl ProcessCreds {
    /// Create credentials for root (superuser)
    pub fn root() -> Self {
        Self {
            euid: SU_UID,
            egid: SU_UID,
            ruid: SU_UID,
            rgid: SU_UID,
            supp_groups: [0; NGROUPS_MAX],
            num_groups: 0,
        }
    }

    /// Check if this is the superuser
    pub fn is_root(&self) -> bool {
        self.euid == SU_UID
    }

    /// Check if the process is in a specific group
    pub fn in_group(&self, gid: u32) -> bool {
        if self.egid == gid {
            return true;
        }
        for i in 0..self.num_groups {
            if self.supp_groups[i] == gid {
                return true;
            }
        }
        false
    }
}

// ============================================================================
// Permission Checking
// ============================================================================

/// Result of permission check
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum AccessResult {
    Allowed,
    Denied,
    ReadOnlyFs,
}

/// Check if a process has the requested access to a vnode.
///
/// This implements the core UNIX permission checking algorithm:
/// 1. If process is root (euid == 0), allow all access
/// 2. Check owner permissions if euid matches vnode owner
/// 3. Check group permissions if process is in vnode's group
/// 4. Check "other" permissions for everyone else
pub fn check_access(creds: &ProcessCreds, vp: &Vnode, access_desired: u32) -> AccessResult {
    // Superuser can do anything
    if creds.is_root() {
        return AccessResult::Allowed;
    }

    // Get the permission bits for owner, group, and other
    let mode = vp.mode;

    // Determine which permission bits to check
    let (shift, perm) = if creds.euid == vp.uid {
        // Owner
        (6, (mode >> 6) & 0o777)
    } else if creds.in_group(vp.gid) {
        // Group member
        (3, (mode >> 3) & 0o777)
    } else {
        // Other
        (0, mode & 0o777)
    };

    // Check the setgid bit: if set and we're checking write access
    // and we're in the group, we still need to check if we're really in the group
    if mode & I_SET_GID != 0 && access_desired & W_BIT != 0 && creds.egid != vp.gid {
        if !creds.in_group(vp.gid) {
            return AccessResult::Denied;
        }
    }

    // Actually check the permission bits
    if (perm & access_desired) != access_desired {
        return AccessResult::Denied;
    }

    AccessResult::Allowed
}

/// Convenience function for checking read access
pub fn can_read(creds: &ProcessCreds, vp: &Vnode) -> bool {
    check_access(creds, vp, R_BIT) == AccessResult::Allowed
}

/// Convenience function for checking write access
pub fn can_write(creds: &ProcessCreds, vp: &Vnode) -> bool {
    check_access(creds, vp, W_BIT) == AccessResult::Allowed
}

/// Convenience function for checking execute access
pub fn can_execute(creds: &ProcessCreds, vp: &Vnode) -> bool {
    check_access(creds, vp, X_BIT) == AccessResult::Allowed
}

// ============================================================================
// Chmod Implementation
// ============================================================================

/// Change file mode (permissions)
///
/// Returns Ok(()) on success, or an error code on failure.
pub fn do_chmod(creds: &ProcessCreds, vnode_idx: u16, mode: u32) -> Result<(), i32> {
    let vp = vnode::get(vnode_idx).ok_or(EACCES)?;

    // Only the owner or superuser can change the mode
    if creds.euid != SU_UID && creds.euid != vp.uid {
        return Err(EACCES);
    }

    // If not superuser, clear setgid bit if file's group is not process's group
    let mut new_mode = mode;
    if creds.euid != SU_UID && vp.gid != creds.egid && !creds.in_group(vp.gid) {
        new_mode &= !I_SET_GID;
    }

    // Update the vnode mode
    vnode::set_mode(vnode_idx, new_mode)?;

    Ok(())
}

/// Set file mode from raw mode value
pub fn set_mode(vnode_idx: u16, mode: u32) -> Result<(), i32> {
    // In a real implementation, this would:
    // 1. Update the vnode in memory
    // 2. Mark it as modified
    // 3. Write changes to disk when synced
    vnode::mark_modified(vnode_idx);
    Ok(())
}

// ============================================================================
// Chown Implementation
// ============================================================================

/// Change file owner
///
/// Returns Ok(()) on success, or an error code on failure.
pub fn do_chown(creds: &ProcessCreds, vnode_idx: u16, owner: u32, group: u32) -> Result<(), i32> {
    let vp = vnode::get(vnode_idx).ok_or(EACCES)?;

    // Superuser can do anything
    // Regular users can only:
    // - Change owner to themselves
    // - Change group to one of their groups
    if creds.euid != SU_UID {
        // Must be the current owner
        if vp.uid != creds.euid {
            return Err(EACCES);
        }
        // Cannot give away files
        if owner != creds.euid && owner != vp.uid {
            return Err(EACCES);
        }
        // New group must be current group or supplementary group
        if group != creds.egid && !creds.in_group(group) {
            return Err(EACCES);
        }
    }

    // Update the vnode
    vnode::set_owner(vnode_idx, owner, group)?;

    Ok(())
}

/// Set file owner and group
pub fn set_owner(vnode_idx: u16, owner: u32, group: u32) -> Result<(), i32> {
    vnode::mark_modified(vnode_idx);
    Ok(())
}

// ============================================================================
// Access System Call
// ============================================================================

/// Check file access permissions
///
/// Returns Ok(()) if access is allowed, or an error code if denied.
pub fn do_access(creds: &ProcessCreds, vnode_idx: u16, mode: u32) -> Result<(), i32> {
    let vp = vnode::get(vnode_idx).ok_or(EACCES)?;

    // For F_OK (existence check), we don't need read permission
    if mode == F_OK {
        return Ok(());
    }

    // Check the access
    match check_access(creds, vp, mode) {
        AccessResult::Allowed => Ok(()),
        AccessResult::ReadOnlyFs => Err(EROFS),
        AccessResult::Denied => Err(EACCES),
    }
}

// ============================================================================
// Umask
// ============================================================================

/// Current umask (process file creation mode mask)
static UMASK: spin::Mutex<u32> = spin::Mutex::new(0o022);

/// Get the current umask
pub fn get_umask() -> u32 {
    *UMASK.lock()
}

/// Set the current umask, returning the old value
pub fn set_umask(mask: u32) -> u32 {
    let mut um = UMASK.lock();
    let old = *um;
    *um = mask & 0o777;
    old
}

/// Apply umask to a mode
pub fn apply_umask(mode: u32) -> u32 {
    mode & !get_umask()
}

/// Get umask for current process
/// Returns current umask value
pub fn do_umask(mask: u32) -> u32 {
    set_umask(mask)
}

/// Get umask value
pub fn do_umask_get() -> u32 {
    get_umask()
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn make_vnode(uid: u32, gid: u32, mode: u32) -> Vnode {
        Vnode {
            fs_ep: 0,
            inode: 0,
            refcount: 1,
            size: 0,
            mode,
            nlinks: 1,
            atime: 0,
            mtime: 0,
            deleted: false,
            uid,
            gid,
            dev: 0,
            mount_idx: 0,
            fs_refcount: 0,
            mapfs_refcount: 0,
            vnode_flags: 0,
            ctime: 0,
        }
    }

    #[test]
    fn test_owner_access() {
        let creds = ProcessCreds {
            euid: 1000,
            egid: 1000,
            ruid: 1000,
            rgid: 1000,
            supp_groups: [0; NGROUPS_MAX],
            num_groups: 0,
        };

        // File owned by user with mode 0o644 (rw-r--r--)
        let vp = make_vnode(1000, 1000, 0o644);
        
        assert!(can_read(&creds, &vp));
        assert!(can_write(&creds, &vp));
        assert!(!can_execute(&creds, &vp));
    }

    #[test]
    fn test_other_access() {
        let creds = ProcessCreds {
            euid: 2000,  // Different user
            egid: 2000,
            ruid: 2000,
            rgid: 2000,
            supp_groups: [0; NGROUPS_MAX],
            num_groups: 0,
        };

        // File owned by user with mode 0o644
        let vp = make_vnode(1000, 1000, 0o644);
        
        // Other can only read
        assert!(can_read(&creds, &vp));
        assert!(!can_write(&creds, &vp));
        assert!(!can_execute(&creds, &vp));
    }

    #[test]
    fn test_root_bypass() {
        let creds = ProcessCreds::root();
        
        // Any file should be accessible by root
        let vp = make_vnode(1000, 1000, 0o000);
        
        assert!(can_read(&creds, &vp));
        assert!(can_write(&creds, &vp));
        assert!(can_execute(&creds, &vp));
    }

    #[test]
    fn test_group_access() {
        let creds = ProcessCreds {
            euid: 2000,
            egid: 1000,  // In the file's group
            ruid: 2000,
            rgid: 1000,
            supp_groups: [0; NGROUPS_MAX],
            num_groups: 0,
        };

        // File owned by different user but same group
        let vp = make_vnode(1000, 1000, 0o640);  // rw-r-----
        
        assert!(can_read(&creds, &vp));
        assert!(can_write(&creds, &vp));
        assert!(!can_execute(&creds, &vp));
    }

    #[test]
    fn test_umask() {
        set_umask(0o022);
        assert_eq!(get_umask(), 0o022);
        
        // Creating a file with mode 0o666 should become 0o644
        let result = apply_umask(0o666);
        assert_eq!(result, 0o644);
    }
}
