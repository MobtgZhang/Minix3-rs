//! RS Slot management.
//!
//! This module provides slot management for the RS service table,
//! matching the C implementation in slot.c.

use common::{Endpoint, RawMessage};

/// Maximum number of service slots
pub const RS_MAX_SLOTS: usize = 32;

/// No slot assigned
pub const NO_SLOT: usize = 0;

/// No parent service
pub const NO_PARENT: usize = 0;

/// Service state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    /// Slot is unused
    Idle,
    /// Service is being started
    Starting,
    /// Service is running
    Running,
    /// Service is being stopped
    Stopping,
    /// Service crashed and is being restarted
    Restarting,
    /// Service is being updated (hot update)
    Updating,
    /// Service is paused
    Paused,
}

/// Update state for hot updates
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateState {
    /// Not updating
    None,
    /// Preparing for update
    Prepare,
    /// Update in progress
    Active,
    /// Rolling back update
    Rollback,
    /// Update completed
    Done,
}

/// Service slot entry
#[derive(Debug, Clone, Copy)]
pub struct ServiceSlot {
    /// Whether this slot is in use
    pub in_use: bool,
    /// Service label (name)
    pub label: [u8; 32],
    /// Label length
    pub label_len: u8,
    /// Service endpoint
    pub endpoint: Endpoint,
    /// Parent endpoint (for forked services)
    pub parent: Endpoint,
    /// Service slot index
    pub slot: usize,
    /// Current state
    pub state: ServiceState,
    /// Number of restarts
    pub restarts: u32,
    /// Priority
    pub priority: i32,
    /// Quantum (time slice)
    pub quantum: u32,
    /// Scheduler endpoint
    pub scheduler: Endpoint,
    /// System or user service
    pub is_system: bool,
    /// Trapped signal
    pub trapped_sig: i32,
    /// Exit status (if dead)
    pub exit_status: i32,
    /// Last heartbeat time (ticks)
    pub heartbeat_ticks: u64,
    /// Period between heartbeats (ms)
    pub period_ms: u32,
    /// Alive timeout (ticks)
    pub alive_ticks: u64,
    /// Check timeout (ticks)
    pub check_ticks: u64,
    /// Backoff counter
    pub backoff: u32,
    /// Command path
    pub cmd_path: [u8; 64],
    /// Command name
    pub cmd_name: [u8; 32],
    /// Script path (for interpreted services)
    pub script_path: [u8; 64],
    /// Executable path
    pub exec_path: [u8; 64],
    /// Update state
    pub update_state: UpdateState,
    /// Previous update state
    pub prev_update_state: UpdateState,
    /// Old process (for hot update)
    pub old_rp: usize,
    /// New process (for hot update)
    pub new_rp: usize,
    /// Previous slot in update chain
    pub prev_rp: usize,
    /// Next slot in update chain
    pub next_rp: usize,
    /// Update flags
    pub update_flags: u32,
    /// Bootstrap timer
    pub prepare_ticks: u64,
    /// Device major number (for drivers)
    pub major: u32,
    /// Device minor number (for drivers)
    pub minor: u32,
}

impl ServiceSlot {
    pub const fn empty() -> Self {
        Self {
            in_use: false,
            label: [0; 32],
            label_len: 0,
            endpoint: Endpoint::new(0),
            parent: Endpoint::new(0),
            slot: 0,
            state: ServiceState::Idle,
            restarts: 0,
            priority: 0,
            quantum: 0,
            scheduler: Endpoint::new(0),
            is_system: true,
            trapped_sig: 0,
            exit_status: 0,
            heartbeat_ticks: 0,
            period_ms: 0,
            alive_ticks: 0,
            check_ticks: 0,
            backoff: 0,
            cmd_path: [0; 64],
            cmd_name: [0; 32],
            script_path: [0; 64],
            exec_path: [0; 64],
            update_state: UpdateState::None,
            prev_update_state: UpdateState::None,
            old_rp: NO_SLOT,
            new_rp: NO_SLOT,
            prev_rp: NO_SLOT,
            next_rp: NO_SLOT,
            update_flags: 0,
            prepare_ticks: 0,
            major: 0,
            minor: 0,
        }
    }

    pub fn set_label(&mut self, label: &[u8]) {
        let len = label.len().min(31);
        self.label[..len].copy_from_slice(&label[..len]);
        self.label_len = len as u8;
        self.label[len] = 0;
    }

    pub fn get_label(&self) -> Option<&str> {
        let len = self.label[..self.label_len as usize]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.label_len as usize);
        core::str::from_utf8(&self.label[..len]).ok()
    }

    pub fn is_alive(&self) -> bool {
        self.state == ServiceState::Running
    }

    pub fn is_active(&self) -> bool {
        self.in_use && self.state != ServiceState::Idle
    }
}

/// Service table
pub static mut SERVICE_SLOTS: [ServiceSlot; RS_MAX_SLOTS] = [ServiceSlot::empty(); RS_MAX_SLOTS];

/// Allocate a free slot.
pub fn alloc_slot() -> Option<&'static mut ServiceSlot> {
    unsafe {
        for slot in SERVICE_SLOTS.iter_mut() {
            if !slot.in_use {
                slot.in_use = true;
                slot.state = ServiceState::Starting;
                return Some(slot);
            }
        }
    }
    None
}

/// Free a slot.
pub fn free_slot(slot_idx: usize) {
    if slot_idx < RS_MAX_SLOTS {
        unsafe {
            SERVICE_SLOTS[slot_idx] = ServiceSlot::empty();
        }
    }
}

/// Get slot by index.
pub fn get_slot(slot_idx: usize) -> Option<&'static mut ServiceSlot> {
    if slot_idx < RS_MAX_SLOTS {
        unsafe {
            if SERVICE_SLOTS[slot_idx].in_use {
                return Some(&mut SERVICE_SLOTS[slot_idx]);
            }
        }
    }
    None
}

/// Find slot by label.
pub fn find_by_label(label: &[u8]) -> Option<usize> {
    unsafe {
        for (i, slot) in SERVICE_SLOTS.iter().enumerate() {
            if slot.in_use {
                if let Some(name) = slot.get_label() {
                    if name.as_bytes() == label {
                        return Some(i);
                    }
                }
            }
        }
    }
    None
}

/// Find slot by endpoint.
pub fn find_by_endpoint(ep: Endpoint) -> Option<usize> {
    unsafe {
        for (i, slot) in SERVICE_SLOTS.iter().enumerate() {
            if slot.in_use && slot.endpoint == ep {
                return Some(i);
            }
        }
    }
    None
}

/// Find slot by device.
pub fn find_by_device(major: u32, minor: u32) -> Option<usize> {
    unsafe {
        for (i, slot) in SERVICE_SLOTS.iter().enumerate() {
            if slot.in_use && slot.major == major && slot.minor == minor {
                return Some(i);
            }
        }
    }
    None
}

/// Count active services.
pub fn count_active() -> usize {
    unsafe {
        SERVICE_SLOTS.iter().filter(|s| s.in_use && s.is_active()).count()
    }
}

/// Clone a service slot (for hot update/replica).
pub fn clone_slot(src_idx: usize) -> Option<usize> {
    let src = get_slot(src_idx)?;
    let dst = alloc_slot()?;

    // Copy all fields except slot index
    *dst = *src;
    dst.slot = RS_MAX_SLOTS; // Will be set properly

    // Reset update chain
    dst.old_rp = NO_SLOT;
    dst.new_rp = NO_SLOT;
    dst.prev_rp = NO_SLOT;
    dst.next_rp = NO_SLOT;

    Some(src_idx) // Return source index (caller should update dst.slot)
}

/// Swap two service slots.
pub fn swap_slots(idx1: usize, idx2: usize) -> bool {
    if idx1 >= RS_MAX_SLOTS || idx2 >= RS_MAX_SLOTS {
        return false;
    }

    unsafe {
        core::ptr::swap(
            &mut SERVICE_SLOTS[idx1] as *mut ServiceSlot,
            &mut SERVICE_SLOTS[idx2] as *mut ServiceSlot,
        );

        // Update slot indices
        SERVICE_SLOTS[idx1].slot = idx1;
        SERVICE_SLOTS[idx2].slot = idx2;

        true
    }
}

/// Reset all slots.
pub fn reset_all() {
    unsafe {
        for slot in SERVICE_SLOTS.iter_mut() {
            *slot = ServiceSlot::empty();
        }
    }
}
