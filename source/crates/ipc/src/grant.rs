//! Memory grants for zero-copy IPC.

use common::endpoint::Endpoint;

/// A grant descriptor handed between processes for safe memory sharing.
///
/// Grants give the recipient temporary access to a region of the grantor's
/// address space. The kernel enforces that the grantor cannot revoke while
/// the recipient holds the grant.
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct Grant {
    /// Endpoint owning the memory.
    pub owner: Endpoint,
    /// Virtual address of the start of the region.
    pub addr: u64,
    /// Size of the region in bytes.
    pub size: u64,
    /// Permissions (R=1, W=2, X=4).
    pub perms: u8,
    /// Whether the grant is currently active.
    pub active: bool,
}

impl Grant {
    pub const fn new(owner: Endpoint, addr: u64, size: u64, perms: u8) -> Self {
        Self {
            owner,
            addr,
            size,
            perms,
            active: false,
        }
    }
}
