//! DS Authorization module.
//!
//! This module provides authorization checking for DS entries.

use crate::store::{EntryFlags, MAX_ENTRIES, STORE};
use common::Endpoint;

/// Authorization flags
pub const DSF_PRIV_RETRIEVE: u32 = 0x01;
pub const DSF_PRIV_OVERWRITE: u32 = 0x02;
pub const DSF_PRIV_SUBSCRIBE: u32 = 0x04;
pub const DSF_PRIV_DELETE: u32 = 0x08;
pub const DSF_PRIV_ADMIN: u32 = 0x10;

/// System services have full access
pub const SYSTEM_PRIVS: u32 = 0xFF;

/// Check if an endpoint has retrieve permission.
pub fn can_retrieve(owner: Endpoint, requester: Endpoint) -> bool {
    owner == requester || is_system_privilege(requester)
}

/// Check if an endpoint has overwrite permission.
pub fn can_overwrite(owner: Endpoint, requester: Endpoint) -> bool {
    owner == requester || is_system_privilege(requester)
}

/// Check if an endpoint has subscribe permission.
pub fn can_subscribe(_owner: Endpoint, _requester: Endpoint) -> bool {
    true
}

/// Check if an endpoint has delete permission.
pub fn can_delete(owner: Endpoint, requester: Endpoint) -> bool {
    owner == requester || is_system_privilege(requester)
}

/// Check authorization for an operation.
pub fn check_auth(owner: Endpoint, requester: Endpoint, op: u32) -> bool {
    match op {
        DSF_PRIV_RETRIEVE => can_retrieve(owner, requester),
        DSF_PRIV_OVERWRITE => can_overwrite(owner, requester),
        DSF_PRIV_SUBSCRIBE => can_subscribe(owner, requester),
        DSF_PRIV_DELETE => can_delete(owner, requester),
        _ => false,
    }
}

/// Check if endpoint is a system service.
pub fn is_system_privilege(ep: Endpoint) -> bool {
    let ep_val = ep.raw();
    ep_val != 0 && ep_val < 0x20
}

/// Get privilege level for an endpoint.
pub fn get_privilege(ep: Endpoint) -> u32 {
    if is_system_privilege(ep) {
        SYSTEM_PRIVS
    } else {
        DSF_PRIV_RETRIEVE | DSF_PRIV_SUBSCRIBE
    }
}
