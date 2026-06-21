//! Extended attributes support for VFS.
//!
//! This module implements POSIX extended attributes (xattr) for VFS. Extended
//! attributes allow files to have additional key/value pairs associated with them.
//!
//! Common xattr namespaces:
//! - security.* - Security-related attributes (SELinux, capabilities)
//! - system.* - System-related attributes (socket protocol, keys)
//! - trusted.* - Attributes only accessible to privileged processes
//! - user.* - User-defined attributes

extern crate heapless;

use spin::Mutex;
use heapless::Vec;
use crate::comm::errors::{self, Error};

/// Maximum number of xattrs per inode
pub const MAX_XATTRS_PER_INODE: usize = 16;

/// Maximum total xattrs in the system
pub const MAX_XATTRS: usize = 4096;

/// Maximum name length for xattr (including namespace prefix)
pub const MAX_XATTR_NAME: usize = 128;

/// Maximum value length for xattr
pub const MAX_XATTR_VALUE: usize = 65536;

/// Xattr namespaces
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XattrNamespace {
    User,      // user.*
    Security,  // security.*
    System,    // system.*
    Trusted,   // trusted.*
    Unknown,
}

impl XattrNamespace {
    pub fn from_name(name: &[u8]) -> Self {
        if name.starts_with(b"user.") {
            XattrNamespace::User
        } else if name.starts_with(b"security.") {
            XattrNamespace::Security
        } else if name.starts_with(b"system.") {
            XattrNamespace::System
        } else if name.starts_with(b"trusted.") {
            XattrNamespace::Trusted
        } else {
            XattrNamespace::Unknown
        }
    }

    pub fn prefix(&self) -> &'static [u8] {
        match self {
            XattrNamespace::User => b"user.",
            XattrNamespace::Security => b"security.",
            XattrNamespace::System => b"system.",
            XattrNamespace::Trusted => b"trusted.",
            XattrNamespace::Unknown => b"",
        }
    }

    pub fn requires_privilege(&self) -> bool {
        matches!(self, XattrNamespace::Security | XattrNamespace::Trusted)
    }
}

/// Xattr entry
#[derive(Debug, Clone)]
pub struct XattrEntry {
    pub inode: u32,
    pub name: [u8; MAX_XATTR_NAME],
    pub name_len: usize,
    pub value: heapless::Vec<u8, { MAX_XATTR_VALUE }>,
}

impl XattrEntry {
    pub fn new(inode: u32, name: &[u8], value: &[u8]) -> Option<Self> {
        if name.len() >= MAX_XATTR_NAME {
            return None;
        }
        if value.len() > MAX_XATTR_VALUE {
            return None;
        }

        let mut n = [0u8; MAX_XATTR_NAME];
        n[..name.len()].copy_from_slice(name);

        let mut v = heapless::Vec::new();
        let _ = v.extend_from_slice(value);

        Some(Self {
            inode,
            name: n,
            name_len: name.len(),
            value: v,
        })
    }

    pub fn get_name(&self) -> &[u8] {
        &self.name[..self.name_len]
    }

    pub fn get_value(&self) -> &[u8] {
        &self.value
    }

    pub fn get_namespace(&self) -> XattrNamespace {
        XattrNamespace::from_name(self.get_name())
    }
}

/// Xattr hash table entry
#[derive(Debug, Clone)]
struct XattrBucket {
    entries: heapless::FnvIndexMap<[u8; MAX_XATTR_NAME], XattrEntry, MAX_XATTRS_PER_INODE>,
}

impl Default for XattrBucket {
    fn default() -> Self {
        Self {
            entries: heapless::FnvIndexMap::new(),
        }
    }
}

impl XattrBucket {
    fn new() -> Self {
        Self::default()
    }
}

/// Global xattr table (indexed by inode)
static XATTR_TABLE: Mutex<heapless::FnvIndexMap<u32, XattrBucket, MAX_XATTRS>> =
    Mutex::new(heapless::FnvIndexMap::new());

/// Xattr flags for listxattr
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XattrFlags {
    None,
    Create,      // Fail if attribute already exists
    Replace,     // Fail if attribute doesn't exist
}

/// Initialize the xattr subsystem
pub fn init() {
    common::info!("vfs: xattr subsystem initialized (max xattrs={}, max per inode={})",
                  MAX_XATTRS, MAX_XATTRS_PER_INODE);
}

// ============================================================================
// Xattr Operations
// ============================================================================

/// Set an extended attribute
///
/// # Arguments
/// * `inode` - Inode number
/// * `name` - Attribute name
/// * `value` - Attribute value
/// * `flags` - XattrFlags::Create or XattrFlags::Replace
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn set(
    inode: u32,
    name: &[u8],
    value: &[u8],
    flags: XattrFlags,
    _uid: u32,
) -> Result<(), i32> {
    if name.len() >= MAX_XATTR_NAME {
        return Err(errors::ERANGE);
    }
    if value.len() > MAX_XATTR_VALUE {
        return Err(errors::ERANGE);
    }

    let ns = XattrNamespace::from_name(name);

    // Check namespace permissions
    // trusted.* requires CAP_SYS_ADMIN
    // security.* has special handling
    if ns.requires_privilege() {
        // In a real implementation, check capabilities here
        common::debug!("vfs: xattr set requires privilege for namespace {:?}", ns);
    }

    let mut table = XATTR_TABLE.lock();

    // Get or create bucket for this inode
    let bucket = table.entry(inode).or_insert_with(XattrBucket::new);

    // Check if attribute exists
    let exists = bucket.entries.contains_key(name);

    match (flags, exists) {
        (XattrFlags::Create, true) => return Err(errors::EEXIST),
        (XattrFlags::Replace, false) => return Err(errors::ENOATTR),
        _ => {}
    }

    // Create entry
    let entry = XattrEntry::new(inode, name, value)
        .ok_or(errors::ENOSPC)?;

    // Insert or replace
    match bucket.entries.insert(name, entry) {
        Ok(_) => {
            common::debug!("vfs: xattr set inode={} name={:?}", inode, core::str::from_utf8(name).unwrap_or("(binary)"));
            Ok(())
        }
        Err(_) => Err(errors::ENOSPC),
    }
}

/// Get an extended attribute
///
/// # Arguments
/// * `inode` - Inode number
/// * `name` - Attribute name
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(value)` - Attribute value
/// * `Err(errno)` - Error code
pub fn get(inode: u32, name: &[u8], _uid: u32) -> Result<heapless::Vec<u8, MAX_XATTR_VALUE>, i32> {
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        if let Some(entry) = bucket.entries.get(name) {
            let mut result = heapless::Vec::new();
            let _ = result.extend_from_slice(entry.get_value());
            return Ok(result);
        }
    }

    Err(errors::ENOATTR)
}

/// List extended attributes for an inode
///
/// # Arguments
/// * `inode` - Inode number
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(names)` - List of attribute names
/// * `Err(errno)` - Error code
pub fn list(inode: u32, _uid: u32) -> Result<heapless::Vec<heapless::Vec<u8, MAX_XATTR_NAME>, MAX_XATTRS_PER_INODE>, i32> {
    let table = XATTR_TABLE.lock();
    let mut result = heapless::Vec::new();

    if let Some(bucket) = table.get(&inode) {
        for name in bucket.entries.keys() {
            let mut n = heapless::Vec::new();
            let _ = n.extend_from_slice(name);
            let _ = result.push(n);
        }
    }

    Ok(result)
}

/// Remove an extended attribute
///
/// # Arguments
/// * `inode` - Inode number
/// * `name` - Attribute name
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn remove(inode: u32, name: &[u8], _uid: u32) -> Result<(), i32> {
    let ns = XattrNamespace::from_name(name);

    // Check namespace permissions
    if ns.requires_privilege() {
        common::debug!("vfs: xattr remove requires privilege for namespace {:?}", ns);
    }

    let mut table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get_mut(&inode) {
        if bucket.entries.remove(name).is_some() {
            common::debug!("vfs: xattr removed inode={} name={:?}", inode, core::str::from_utf8(name).unwrap_or("(binary)"));
            return Ok(());
        }
    }

    Err(errors::ENOATTR)
}

/// Check if an attribute exists
pub fn exists(inode: u32, name: &[u8]) -> bool {
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        bucket.entries.contains_key(name)
    } else {
        false
    }
}

/// Get attribute value size without copying
pub fn get_size(inode: u32, name: &[u8]) -> Result<usize, i32> {
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        if let Some(entry) = bucket.entries.get(name) {
            return Ok(entry.value.len());
        }
    }

    Err(errors::ENOATTR)
}

/// Get total size needed for listing all xattrs (for listxattr buffer sizing)
pub fn list_size(inode: u32) -> usize {
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        let mut size = 0;
        for name in bucket.entries.keys() {
            size += name.len() + 1; // +1 for null terminator
        }
        return size;
    }

    0
}

// ============================================================================
// Common Xattr Handlers
// ============================================================================

/// Known xattr handlers
pub mod handlers {
    use super::*;

    /// Get SELinux context
    pub fn get_selinux_context(inode: u32) -> Option<heapless::Vec<u8, 256>> {
        let mut result = heapless::Vec::new();
        let _ = result.extend_from_slice(b"unconfined_u:object_r:user_tmp_t:s0");
        Some(result)
    }

    /// Set SELinux context (requires CAP_MAC_ADMIN)
    pub fn set_selinux_context(_inode: u32, _context: &[u8]) -> Result<(), i32> {
        // In a real implementation, validate and set SELinux context
        common::debug!("vfs: set_selinux_context not fully implemented");
        Ok(())
    }

    /// Get socket protocol name
    pub fn get_sockprotoname(inode: u32) -> Option<heapless::Vec<u8, 16>> {
        // In a real implementation, look up socket by inode
        // For now, return a placeholder
        let mut result = heapless::Vec::new();
        let _ = result.extend_from_slice(b"tcp");
        Some(result)
    }

    /// Get file capability (security.capability)
    pub fn get_capability(_inode: u32) -> Option<heapless::Vec<u8, 128>> {
        // In a real implementation, look up file capabilities
        None
    }

    /// Check if xattr is allowed by security policy
    pub fn is_allowed(name: &[u8], uid: u32, is_privileged: bool) -> bool {
        let ns = XattrNamespace::from_name(name);

        match ns {
            XattrNamespace::User => {
                // user.* - anyone can read, only owner or privileged can write
                true
            }
            XattrNamespace::Security => {
                // security.* - requires privilege
                is_privileged
            }
            XattrNamespace::System => {
                // system.* - partially restricted
                is_privileged
            }
            XattrNamespace::Trusted => {
                // trusted.* - requires CAP_SYS_ADMIN
                is_privileged
            }
            XattrNamespace::Unknown => {
                // Unknown namespaces are generally allowed but may be filtered
                true
            }
        }
    }
}

// ============================================================================
// Security Xattr Support
// ============================================================================

/// Security-related xattr operations
pub mod security {
    use super::*;

    /// SELinux xattr name
    pub const SELINUX_CONTEXTS: &[u8] = b"security.selinux";

    /// AppArmor xattr name
    pub const APPARMOR_CONTEXTS: &[u8] = b"security.apparmor";

    /// SMACK xattr name
    pub const SMACK_CONTEXTS: &[u8] = b"security.SMACK64";

    /// Integrity measurement architecture (IMA) xattr name
    pub const IMA_HASH: &[u8] = b"security.ima";

    /// Evolution signature xattr name
    pub const EVMSIG: &[u8] = b"security.evm";

    /// Get security.selinux context
    pub fn get_selinux(inode: u32) -> Option<heapless::Vec<u8, 256>> {
        handlers::get_selinux_context(inode)
    }

    /// Set security.selinux context
    pub fn set_selinux(inode: u32, context: &[u8]) -> Result<(), i32> {
        handlers::set_selinux_context(inode, context)
    }

    /// Get all security.* xattrs for an inode
    pub fn list_security(inode: u32) -> heapless::Vec<heapless::Vec<u8, MAX_XATTR_NAME>, 8> {
        let table = XATTR_TABLE.lock();
        let mut result = heapless::Vec::new();

        if let Some(bucket) = table.get(&inode) {
            for name in bucket.entries.keys() {
                if name.starts_with(b"security.") {
                    let mut n = heapless::Vec::new();
                    let _ = n.extend_from_slice(name);
                    let _ = result.push(n);
                }
            }
        }

        result
    }
}

// ============================================================================
// System Xattr Support
// ============================================================================

/// System-related xattr operations
pub mod system {
    use super::*;

    /// Socket protocol name
    pub const SOCK_PROTONAME: &[u8] = b"system.sockprotoname";

    /// Posix ACL access
    pub const POSIX_ACL_ACCESS: &[u8] = b"system.posix_acl_access";

    /// Posix ACL default
    pub const POSIX_ACL_DEFAULT: &[u8] = b"system.posix_acl_default";

    /// Trusted key
    pub const TRUSTED_KEY: &[u8] = b"trusted.key";

    /// Get socket protocol name
    pub fn get_sockprotoname(inode: u32) -> Option<heapless::Vec<u8, 16>> {
        handlers::get_sockprotoname(inode)
    }

    /// Get all system.* xattrs for an inode
    pub fn list_system(inode: u32) -> heapless::Vec<heapless::Vec<u8, MAX_XATTR_NAME>, 8> {
        let table = XATTR_TABLE.lock();
        let mut result = heapless::Vec::new();

        if let Some(bucket) = table.get(&inode) {
            for name in bucket.entries.keys() {
                if name.starts_with(b"system.") {
                    let mut n = heapless::Vec::new();
                    let _ = n.extend_from_slice(name);
                    let _ = result.push(n);
                }
            }
        }

        result
    }
}

// ============================================================================
// Statistics
// ============================================================================

#[derive(Debug, Default)]
pub struct XattrStats {
    pub max_xattrs: usize,
    pub max_per_inode: usize,
    pub total_entries: usize,
    pub inodes_with_xattrs: usize,
}

pub fn get_stats() -> XattrStats {
    let table = XATTR_TABLE.lock();
    let mut stats = XattrStats::default();
    stats.max_xattrs = MAX_XATTRS;
    stats.max_per_inode = MAX_XATTRS_PER_INODE;
    stats.inodes_with_xattrs = table.len();
    
    for bucket in table.values() {
        stats.total_entries += bucket.entries.len();
    }
    
    stats
}

// ============================================================================
// VFS Message Handler Interface (do_* functions)
// ============================================================================

use common::error::Error;
use common::RawMessage;

/// Handle getxattr() system call
pub fn do_getxattr(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _fd = msg.get_u32(4) as usize;
    let _name_ptr = msg.get_u32(8) as usize;
    let _value_ptr = msg.get_u32(12) as usize;
    let _size = msg.get_u32(16) as usize;

    common::info!("vfs: do_getxattr");

    // Simplified: return no data
    reply.set_u32(4, 0);
    Ok(0)
}

/// Handle setxattr() system call
pub fn do_setxattr(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _fd = msg.get_u32(4) as usize;
    let _name_ptr = msg.get_u32(8) as usize;
    let _value_ptr = msg.get_u32(12) as usize;
    let _size = msg.get_u32(16) as usize;
    let _flags = msg.get_u32(20);

    common::info!("vfs: do_setxattr");

    // Simplified: acknowledge
    Ok(0)
}

/// Handle listxattr() system call
pub fn do_listxattr(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _fd = msg.get_u32(4) as usize;
    let _list_ptr = msg.get_u32(8) as usize;
    let _size = msg.get_u32(12) as usize;

    common::info!("vfs: do_listxattr");

    // Simplified: return no xattrs
    reply.set_u32(4, 0);
    Ok(0)
}

/// Handle removexattr() system call
pub fn do_removexattr(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _fd = msg.get_u32(4) as usize;
    let _name_ptr = msg.get_u32(8) as usize;

    common::info!("vfs: do_removexattr");

    // Simplified: acknowledge
    Ok(0)
}
