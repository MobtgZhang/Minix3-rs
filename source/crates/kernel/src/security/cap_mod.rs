//! Capability implementation for Minix3-Rust.
//!
//! This module implements Linux-style capabilities for fine-grained
//! permission control.

#![no_std]

use spin::Mutex;
use common::error::Error;

// ─── Linux Capabilities ─────────────────────────────────────────────────────

/// Linux capability
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    CapChown,
    CapDacOverride,
    CapDacReadSearch,
    CapFowner,
    CapFsetid,
    CapKill,
    CapSetgid,
    CapSetuid,
    CapSetpcap,
    CapLinuxImmutable,
    CapNetBindService,
    CapNetBroadcast,
    CapNetAdmin,
    CapNetRaw,
    CapIpcLock,
    CapIpcOwner,
    CapSysModule,
    CapSysRawio,
    CapSysChroot,
    CapSysPtrace,
    CapSysPacct,
    CapSysAdmin,
    CapSysBoot,
    CapSysNice,
    CapSysResource,
    CapSysTime,
    CapSysTtyConfig,
    CapMknod,
    CapLease,
    CapAuditWrite,
    CapAuditControl,
    CapSetfcap,
}

impl Capability {
    /// Get the bit position for this capability
    pub fn bit(&self) -> u64 {
        (*self as u32 as u64) << 1
    }

    /// Get the capability index (0-31)
    pub fn index(&self) -> u32 {
        *self as u32
    }

    /// Create a capability from an index
    pub fn from_index(idx: u32) -> Option<Self> {
        match idx {
            0 => Some(Capability::CapChown),
            1 => Some(Capability::CapDacOverride),
            2 => Some(Capability::CapDacReadSearch),
            3 => Some(Capability::CapFowner),
            4 => Some(Capability::CapFsetid),
            5 => Some(Capability::CapKill),
            6 => Some(Capability::CapSetgid),
            7 => Some(Capability::CapSetuid),
            8 => Some(Capability::CapSetpcap),
            9 => Some(Capability::CapLinuxImmutable),
            10 => Some(Capability::CapNetBindService),
            11 => Some(Capability::CapNetBroadcast),
            12 => Some(Capability::CapNetAdmin),
            13 => Some(Capability::CapNetRaw),
            14 => Some(Capability::CapIpcLock),
            15 => Some(Capability::CapIpcOwner),
            16 => Some(Capability::CapSysModule),
            17 => Some(Capability::CapSysRawio),
            18 => Some(Capability::CapSysChroot),
            19 => Some(Capability::CapSysPtrace),
            20 => Some(Capability::CapSysPacct),
            21 => Some(Capability::CapSysAdmin),
            22 => Some(Capability::CapSysBoot),
            23 => Some(Capability::CapSysNice),
            24 => Some(Capability::CapSysResource),
            25 => Some(Capability::CapSysTime),
            26 => Some(Capability::CapSysTtyConfig),
            27 => Some(Capability::CapMknod),
            28 => Some(Capability::CapLease),
            29 => Some(Capability::CapAuditWrite),
            30 => Some(Capability::CapAuditControl),
            31 => Some(Capability::CapSetfcap),
            _ => None,
        }
    }
}

/// Capability set for a process
#[derive(Clone, Copy, Default)]
pub struct CapabilitySet {
    bits: u64,
}

impl CapabilitySet {
    /// Create an empty capability set
    pub fn new() -> Self {
        Self { bits: 0 }
    }

    /// Create a set with all capabilities
    pub fn full() -> Self {
        Self { bits: 0xFFFF_FFFF }
    }

    /// Create an empty set
    pub fn empty() -> Self {
        Self { bits: 0 }
    }

    /// Create a set with only the ambient capability
    pub fn privileged() -> Self {
        Self { bits: 0xFFFF_FFFF }
    }

    /// Create a minimal set for unprivileged users
    pub fn unprivileged() -> Self {
        Self { bits: 0 }
    }

    /// Check if this set has a capability
    pub fn has(&self, cap: Capability) -> bool {
        (self.bits & cap.bit()) != 0
    }

    /// Grant a capability
    pub fn grant(&mut self, cap: Capability) {
        self.bits |= cap.bit();
    }

    /// Revoke a capability
    pub fn revoke(&mut self, cap: Capability) {
        self.bits &= !cap.bit();
    }

    /// Get the raw bits
    pub fn bits(&self) -> u64 {
        self.bits
    }

    /// Set from raw bits
    pub fn from_bits(bits: u64) -> Self {
        Self { bits }
    }

    /// Check if this set is empty
    pub fn is_empty(&self) -> bool {
        self.bits == 0
    }

    /// Check if this set has all capabilities
    pub fn is_full(&self) -> bool {
        self.bits == 0xFFFF_FFFF
    }
}

impl core::fmt::Debug for CapabilitySet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "CapabilitySet {{ bits: {:#x} }}", self.bits)
    }
}

// ─── Capability Checking ─────────────────────────────────────────────────────

/// Global capability state
static CAP_STATE: Mutex<CapState> = Mutex::new(CapState::new());

/// Capability state tracking
pub struct CapState {
    check_count: u64,
    fail_count: u64,
}

impl CapState {
    pub const fn new() -> Self {
        Self {
            check_count: 0,
            fail_count: 0,
        }
    }
}

/// Initialize capability system
pub fn init() {
    common::info!("cap: capability system initialized");
}

/// Check if current process has a capability
pub fn capable(cap: Capability) -> Result<(), Error> {
    let mut state = CAP_STATE.lock();
    state.check_count += 1;
    
    // Simplified: allow all for now
    // In real implementation, check current process' effective set
    let _ = cap;
    Ok(())
}

/// Check capability and increment failure counter if denied
pub fn check_cap(cap: Capability) -> Result<(), Error> {
    let result = capable(cap);
    if result.is_err() {
        let mut state = CAP_STATE.lock();
        state.fail_count += 1;
    }
    result
}

/// Get capability statistics
pub fn get_stats() -> (u64, u64) {
    let state = CAP_STATE.lock();
    (state.check_count, state.fail_count)
}

// ─── Common Capability Checks ────────────────────────────────────────────────

/// Check for CAP_NET_ADMIN
pub fn can_net_admin() -> bool {
    capable(Capability::CapNetAdmin).is_ok()
}

/// Check for CAP_SYS_ADMIN
pub fn can_sys_admin() -> bool {
    capable(Capability::CapSysAdmin).is_ok()
}

/// Check for CAP_SYS_RAWIO
pub fn can_sys_rawio() -> bool {
    capable(Capability::CapSysRawio).is_ok()
}
