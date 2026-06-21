//! RS Privilege management.
//!
//! This module handles privilege (capability) management for services.

use common::Endpoint;

/// Maximum number of privileges
const MAX_PRIVS: usize = 32;

/// Maximum call mask size
const CALL_MASK_SIZE: usize = 32;

/// Privilege ID type
pub type PrivId = u8;

/// No privilege
pub const NO_PRIV: PrivId = 0;

/// Privilege flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivFlags {
    pub system: bool,
    pub driver: bool,
    pub user: bool,
    pub vm: bool,
    pub memory: bool,
}

impl PrivFlags {
    pub const fn system() -> Self {
        Self {
            system: true,
            driver: false,
            user: false,
            vm: false,
            memory: true,
        }
    }

    pub const fn driver() -> Self {
        Self {
            system: false,
            driver: true,
            user: false,
            vm: false,
            memory: true,
        }
    }

    pub const fn user() -> Self {
        Self {
            system: false,
            driver: false,
            user: true,
            vm: false,
            memory: false,
        }
    }
}

/// Privilege structure
#[derive(Debug, Clone, Copy)]
pub struct Privilege {
    pub id: PrivId,
    pub endpoint: Endpoint,
    pub flags: PrivFlags,
    pub call_mask: [u8; CALL_MASK_SIZE],
    pub send_mask: [u32; 8],
    pub trap_vec: u8,
}

impl Privilege {
    pub const fn empty() -> Self {
        Self {
            id: 0,
            endpoint: Endpoint::new(0),
            flags: PrivFlags {
                system: false,
                driver: false,
                user: false,
                vm: false,
                memory: false,
            },
            call_mask: [0; CALL_MASK_SIZE],
            send_mask: [0; 8],
            trap_vec: 0,
        }
    }

    pub fn is_system(&self) -> bool {
        self.flags.system
    }

    pub fn is_driver(&self) -> bool {
        self.flags.driver
    }
}

/// Privilege table
static mut PRIVILEGES: [Privilege; MAX_PRIVS] = [Privilege::empty(); MAX_PRIVS];

/// Static privilege IDs
pub const PRIV_INIT: PrivId = 1;
pub const PRIV_SYS: PrivId = 2;
pub const PRIV_IPC: PrivId = 3;

/// Initialize privileges.
pub fn init_privs() {
    unsafe {
        for pr in PRIVILEGES.iter_mut() {
            *pr = Privilege::empty();
        }
    }
    common::info!("rs: privilege table initialized");
}

/// Get privilege by ID.
pub fn get_priv(id: PrivId) -> Option<&'static Privilege> {
    if id == 0 || id as usize >= MAX_PRIVS {
        return None;
    }
    unsafe {
        let pr = &PRIVILEGES[(id - 1) as usize];
        if pr.endpoint.raw() != 0 {
            Some(pr)
        } else {
            None
        }
    }
}

/// Allocate privilege for a service.
pub fn alloc_priv(ep: Endpoint, flags: PrivFlags) -> Result<PrivId, i32> {
    unsafe {
        for (i, pr) in PRIVILEGES.iter_mut().enumerate() {
            if pr.endpoint.raw() == 0 {
                pr.endpoint = ep;
                pr.flags = flags;
                pr.id = (i + 1) as PrivId;
                common::info!("rs: allocated privilege {} for endpoint {:?}", pr.id, ep);
                return Ok(pr.id);
            }
        }
    }
    Err(-1)
}

/// Free privilege.
pub fn free_priv(id: PrivId) {
    if id == 0 || id as usize >= MAX_PRIVS {
        return;
    }
    unsafe {
        PRIVILEGES[(id - 1) as usize] = Privilege::empty();
    }
}

/// Check if a call is allowed.
pub fn check_call(priv_id: PrivId, call: u32) -> bool {
    let pr = match get_priv(priv_id) {
        Some(p) => p,
        None => return false,
    };

    let call_byte = (call / 8) as usize;
    let call_bit = (call % 8) as usize;

    if call_byte >= CALL_MASK_SIZE {
        return false;
    }

    (pr.call_mask[call_byte] & (1 << call_bit)) != 0
}

/// Add a call to the mask.
pub fn add_call(priv_id: PrivId, call: u32) {
    if priv_id == 0 || priv_id as usize >= MAX_PRIVS {
        return;
    }

    let call_byte = (call / 8) as usize;
    let call_bit = (call % 8) as usize;

    if call_byte >= CALL_MASK_SIZE {
        return;
    }

    unsafe {
        PRIVILEGES[(priv_id - 1) as usize].call_mask[call_byte] |= 1 << call_bit;
    }
}

/// Set up privileges for a system service.
pub fn setup_system_privs(ep: Endpoint) -> Result<PrivId, i32> {
    let priv_id = alloc_priv(ep, PrivFlags::system())?;

    // System services can receive basic calls
    add_call(priv_id, 0x300); // RS calls
    add_call(priv_id, 0x400); // DS calls

    // System services can send anywhere
    unsafe {
        let pr = &mut PRIVILEGES[(priv_id - 1) as usize];
        for word in pr.send_mask.iter_mut() {
            *word = 0xFFFFFFFF;
        }
    }

    Ok(priv_id)
}
