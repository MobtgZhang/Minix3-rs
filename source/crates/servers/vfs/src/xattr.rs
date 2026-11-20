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


use spin::Mutex;
use crate::comm;
use crate::comm::errors as errors;
use crate::filedes;
use crate::vnode;
use alloc::vec::Vec;

/// Maximum number of xattrs per inode
pub const MAX_XATTRS_PER_INODE: usize = 16;

/// Maximum total xattrs in the system
pub const MAX_XATTRS: usize = 4096;

/// Maximum name length for xattr (including namespace prefix)
pub const MAX_XATTR_NAME: usize = 128;

/// Maximum value length for xattr
pub const MAX_XATTR_VALUE: usize = 65536;

const UNVERIFIED_UID: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileId {
    pub fs_ep: u32,
    pub inode: u32,
}

impl From<vnode::Vnode> for FileId {
    fn from(vnode: vnode::Vnode) -> Self {
        Self { fs_ep: vnode.fs_ep, inode: vnode.inode }
    }
}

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
        matches!(self, Self::Security | Self::System | Self::Trusted)
    }
}

/// Xattr entry
#[derive(Debug, Clone)]
pub struct XattrEntry {
    pub name: [u8; MAX_XATTR_NAME],
    pub name_len: usize,
    pub value: Vec<u8>,
}

impl XattrEntry {
    pub fn new(name: &[u8], value: &[u8]) -> Option<Self> {
        if name.len() >= MAX_XATTR_NAME {
            return None;
        }
        if value.len() > MAX_XATTR_VALUE {
            return None;
        }

        let mut n = [0u8; MAX_XATTR_NAME];
        n[..name.len()].copy_from_slice(name);

        let mut v = Vec::new();
        let _ = v.extend_from_slice(value);

        Some(Self {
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
    entries: FixedMap<[u8; MAX_XATTR_NAME], XattrEntry, MAX_XATTRS_PER_INODE>,
}

impl Default for XattrBucket {
    fn default() -> Self {
        Self {
            entries: FixedMap::new(),
        }
    }
}

impl XattrBucket {
    fn new() -> Self {
        Self::default()
    }
}

/// Global xattr table (indexed by filesystem endpoint and inode)
static XATTR_TABLE: Mutex<FixedMap<FileId, XattrBucket, MAX_XATTRS>> =
    Mutex::new(FixedMap::new());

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

fn xattr_key(name: &[u8]) -> Result<[u8; MAX_XATTR_NAME], i32> {
    if name.len() >= MAX_XATTR_NAME {
        return Err(errors::ERANGE);
    }
    if name.is_empty() || name.contains(&0) {
        return Err(errors::EINVAL);
    }
    let mut key = [0; MAX_XATTR_NAME];
    key[..name.len()].copy_from_slice(name);
    Ok(key)
}

fn check_access(name: &[u8], uid: u32) -> Result<(), i32> {
    if handlers::is_allowed(name, uid) { Ok(()) } else { Err(errors::EPERM) }
}

// ============================================================================
// Xattr Operations
// ============================================================================

/// Set an extended attribute
///
/// # Arguments
/// * `inode` - Filesystem endpoint and inode number
/// * `name` - Attribute name
/// * `value` - Attribute value
/// * `flags` - XattrFlags::Create or XattrFlags::Replace
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn set(
    inode: FileId,
    name: &[u8],
    value: &[u8],
    flags: XattrFlags,
    uid: u32,
) -> Result<(), i32> {
    let key = xattr_key(name)?;
    check_access(name, uid)?;
    if value.len() > MAX_XATTR_VALUE {
        return Err(errors::ERANGE);
    }

    let mut table = XATTR_TABLE.lock();

    // Get or create bucket for this inode
    let bucket = match table.get_mut(&inode) {
        Some(b) => b,
        None if flags == XattrFlags::Replace => return Err(errors::ENOATTR),
        None => {
            if table.insert(inode, XattrBucket::new()).is_err() {
                return Err(errors::ENOSPC);
            }
            table.get_mut(&inode).expect("inserted just above")
        }
    };

    // Check if attribute exists
    let exists = bucket.entries.contains_key(&key);

    match (flags, exists) {
        (XattrFlags::Create, true) => return Err(errors::EEXIST),
        (XattrFlags::Replace, false) => return Err(errors::ENOATTR),
        _ => {}
    }

    // Create entry
    let entry = XattrEntry::new(name, value)
        .ok_or(errors::ENOSPC)?;

    // Insert or replace (heapless map keys are fixed-size arrays)
    match bucket.entries.insert(key, entry) {
        Ok(_) => {
            common::debug!("vfs: xattr set file={:?} name={:?}", inode, core::str::from_utf8(name).unwrap_or("(binary)"));
            Ok(())
        }
        Err(_) => Err(errors::ENOSPC),
    }
}

/// Get an extended attribute
///
/// # Arguments
/// * `inode` - Filesystem endpoint and inode number
/// * `name` - Attribute name
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(value)` - Attribute value
/// * `Err(errno)` - Error code
pub fn get(inode: FileId, name: &[u8], uid: u32) -> Result<Vec<u8>, i32> {
    let key = xattr_key(name)?;
    check_access(name, uid)?;
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        if let Some(entry) = bucket.entries.get(&key) {
            return Ok(entry.value.clone());
        }
    }

    Err(errors::ENOATTR)
}

/// List extended attributes for an inode
///
/// # Arguments
/// * `inode` - Filesystem endpoint and inode number
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(names)` - List of attribute names
/// * `Err(errno)` - Error code
pub fn list(inode: FileId, uid: u32) -> Result<Vec<Vec<u8>>, i32> {
    let table = XATTR_TABLE.lock();
    let mut result = Vec::new();

    if let Some(bucket) = table.get(&inode) {
        for entry in bucket.entries.values() {
            if handlers::is_allowed(entry.get_name(), uid) {
                result.push(entry.get_name().to_vec());
            }
        }
    }

    Ok(result)
}

/// Remove an extended attribute
///
/// # Arguments
/// * `inode` - Filesystem endpoint and inode number
/// * `name` - Attribute name
/// * `uid` - User ID for permission checking
///
/// # Returns
/// * `Ok(())` - Success
/// * `Err(errno)` - Error code
pub fn remove(inode: FileId, name: &[u8], uid: u32) -> Result<(), i32> {
    let key = xattr_key(name)?;
    check_access(name, uid)?;
    let mut table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get_mut(&inode) {
        if bucket.entries.remove(&key).is_some() {
            if bucket.entries.len() == 0 {
                table.remove(&inode);
            }
            common::debug!("vfs: xattr removed file={:?} name={:?}", inode, core::str::from_utf8(name).unwrap_or("(binary)"));
            return Ok(());
        }
    }

    Err(errors::ENOATTR)
}

/// Check if an attribute exists
pub fn exists(inode: FileId, name: &[u8]) -> bool {
    let Ok(key) = xattr_key(name) else { return false };
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        bucket.entries.contains_key(&key)
    } else {
        false
    }
}

/// Get attribute value size without copying
pub fn get_size(inode: FileId, name: &[u8]) -> Result<usize, i32> {
    let key = xattr_key(name)?;
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        if let Some(entry) = bucket.entries.get(&key) {
            return Ok(entry.value.len());
        }
    }

    Err(errors::ENOATTR)
}

/// Get total size needed for listing all xattrs (for listxattr buffer sizing)
pub fn list_size(inode: FileId) -> usize {
    let table = XATTR_TABLE.lock();

    if let Some(bucket) = table.get(&inode) {
        let mut size = 0;
        for entry in bucket.entries.values() {
            size += entry.name_len + 1;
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

    /// Read the stored label, not a computed SELinux security context.
    pub fn get_selinux_context(inode: FileId) -> Option<Vec<u8>> {
        get(inode, security::SELINUX_CONTEXTS, 0).ok()
    }

    /// Set SELinux context (requires CAP_MAC_ADMIN)
    pub fn set_selinux_context(_inode: FileId, _context: &[u8]) -> Result<(), i32> {
        Err(errors::ENOSYS)
    }

    /// Get socket protocol name ("system.sockprotoname.*", Linux interface).
    ///
    /// The socket table does not track inode numbers, so there is no mapping
    /// to consult: per POSIX xattr semantics this reports ENODATA (None)
    /// rather than a fabricated protocol name.
    pub fn get_sockprotoname(_inode: FileId) -> Option<Vec<u8>> {
        None
    }

    /// Get file capability (security.capability)
    pub fn get_capability(inode: FileId) -> Option<Vec<u8>> {
        get(inode, b"security.capability", 0).ok()
    }

    /// Restricted namespace access requires a trusted root identity.
    pub fn is_allowed(name: &[u8], uid: u32) -> bool {
        uid == 0 || !XattrNamespace::from_name(name).requires_privilege()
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
    pub fn get_selinux(inode: FileId) -> Option<Vec<u8>> {
        handlers::get_selinux_context(inode)
    }

    /// Set security.selinux context
    pub fn set_selinux(inode: FileId, context: &[u8]) -> Result<(), i32> {
        handlers::set_selinux_context(inode, context)
    }

    /// Get all security.* xattrs for an inode
    pub fn list_security(inode: FileId) -> Vec<Vec<u8>> {
        let table = XATTR_TABLE.lock();
        let mut result = Vec::new();

        if let Some(bucket) = table.get(&inode) {
            for entry in bucket.entries.values() {
                if entry.get_namespace() == XattrNamespace::Security {
                    result.push(entry.get_name().to_vec());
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
    pub fn get_sockprotoname(inode: FileId) -> Option<Vec<u8>> {
        handlers::get_sockprotoname(inode)
    }

    /// Get all system.* xattrs for an inode
    pub fn list_system(inode: FileId) -> Vec<Vec<u8>> {
        let table = XATTR_TABLE.lock();
        let mut result = Vec::new();

        if let Some(bucket) = table.get(&inode) {
            for entry in bucket.entries.values() {
                if entry.get_namespace() == XattrNamespace::System {
                    result.push(entry.get_name().to_vec());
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
use crate::FixedMap;

/// Handle getxattr() system call
pub fn do_getxattr(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let name_ptr = msg.get_u32(8) as usize;
    let value_ptr = msg.get_u32(12) as usize;
    let size = msg.get_u32(16) as usize;
    let proc_idx = 0usize;

    let mut name_buf = [0u8; MAX_XATTR_NAME];
    // Kernel-proxy mode: the name is embedded in the request message.
    let name_len = match comm::copy_path_from_msg(msg, 24, &mut name_buf) {
        Ok(n) => n,
        Err(_) => comm::copy_path_from_user(name_ptr, &mut name_buf)?,
    };
    let name = &name_buf[..name_len];

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode = vnode::get(of.vnode_idx as u16).ok_or(Error::NoEnt)?;

    match get(vnode.into(), name, UNVERIFIED_UID) {
        Ok(value) => {
            if size > 0 {
                if size < value.len() {
                    return Err(Error::Range);
                }
                comm::copy_to_user(&value, value_ptr, value.len())?;
            }
            // Return the total attribute size (like the POSIX getxattr)
            reply.set_u32(4, value.len() as u32);
            Ok(0)
        }
        Err(errors::ENOATTR) => Err(Error::NoData),
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle setxattr() system call
pub fn do_setxattr(msg: &RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let name_ptr = msg.get_u32(8) as usize;
    let value_ptr = msg.get_u32(12) as usize;
    let size = msg.get_u32(16) as usize;
    let flags = msg.get_u32(20);
    let proc_idx = 0usize;

    let mut name_buf = [0u8; MAX_XATTR_NAME];
    // Kernel-proxy mode: the name is embedded in the request message.
    let name_len = match comm::copy_path_from_msg(msg, 24, &mut name_buf) {
        Ok(n) => n,
        Err(_) => comm::copy_path_from_user(name_ptr, &mut name_buf)?,
    };
    let name = &name_buf[..name_len];

    let mut value_buf: Vec<u8> = Vec::new();
    let copy_size = size.min(4096);
    let mut copied = 0usize;
    while copied < copy_size {
        let mut tmp = [0u8; 64];
        let want = (copy_size - copied).min(tmp.len());
        let n = comm::copy_from_user(value_ptr + copied, &mut tmp[..want], want)?;
        if n == 0 {
            return Err(Error::Fault);
        }
        let _ = value_buf.extend_from_slice(&tmp[..n]);
        copied += n;
    }

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode = vnode::get(of.vnode_idx as u16).ok_or(Error::NoEnt)?;

    let xflags = match flags {
        0 => XattrFlags::None,    // no flags
        1 => XattrFlags::Create,  // XATTR_CREATE: fail if exists
        2 => XattrFlags::Replace, // XATTR_REPLACE: fail if missing
        _ => return Err(Error::Inval),
    };

    match set(vnode.into(), name, &value_buf, xflags, UNVERIFIED_UID) {
        Ok(()) => Ok(0),
        Err(errors::EEXIST) => Err(Error::Exist),
        Err(errors::ENOATTR) => Err(Error::NoData),
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle listxattr() system call
pub fn do_listxattr(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let list_ptr = msg.get_u32(8) as usize;
    let size = msg.get_u32(12) as usize;
    let proc_idx = 0usize;

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode = vnode::get(of.vnode_idx as u16).ok_or(Error::NoEnt)?;

    let names = list(vnode.into(), UNVERIFIED_UID).map_err(Error::from_errno)?;
    let mut flat: Vec<u8> = Vec::new();
    for name in names.iter() {
        let _ = flat.extend_from_slice(name);
        let _ = flat.push(b'\0');
    }
    if size > 0 {
        if size < flat.len() {
            return Err(Error::Range);
        }
        comm::copy_to_user(&flat, list_ptr, flat.len())?;
    }
    // Return the total buffer size needed
    reply.set_u32(4, flat.len() as u32);
    Ok(0)
}

/// Handle removexattr() system call
pub fn do_removexattr(msg: &RawMessage) -> Result<i32, Error> {
    let fd = msg.get_u32(4) as usize;
    let name_ptr = msg.get_u32(8) as usize;
    let proc_idx = 0usize;

    let mut name_buf = [0u8; MAX_XATTR_NAME];
    // Kernel-proxy mode: the name is embedded in the request message.
    let name_len = match comm::copy_path_from_msg(msg, 24, &mut name_buf) {
        Ok(n) => n,
        Err(_) => comm::copy_path_from_user(name_ptr, &mut name_buf)?,
    };
    let name = &name_buf[..name_len];

    let of = filedes::get(proc_idx, fd).ok_or(Error::BadF)?;
    let vnode = vnode::get(of.vnode_idx as u16).ok_or(Error::NoEnt)?;

    match remove(vnode.into(), name, UNVERIFIED_UID) {
        Ok(()) => Ok(0),
        Err(errors::ENOATTR) => Err(Error::NoData),
        Err(e) => Err(Error::from_errno(e)),
    }
}
