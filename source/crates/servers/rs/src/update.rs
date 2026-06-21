//! RS Hot Update System.
//!
//! This module implements the hot update functionality for services,
//! matching the C implementation in update.c.

use crate::slot::{ServiceSlot, ServiceState, UpdateState, get_slot, alloc_slot, NO_SLOT};
use common::{Endpoint, RawMessage};

/// Update flags
pub const UPDATE_FLAG_NONE: u32 = 0;
pub const UPDATE_FLAG_PREPARE: u32 = 1;
pub const UPDATE_FLAG_ABORT: u32 = 2;
pub const UPDATE_FLAG_COPY: u32 = 4;
pub const UPDATE_FLAG_OLD: u32 = 8;

/// Hot update phase
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePhase {
    /// No update
    None,
    /// Waiting for service to prepare
    PrepareWait,
    /// Service preparing
    Prepare,
    /// Ready to switch
    Switch,
    /// Waiting for new service to initialize
    StartWait,
    /// Old service exiting
    Exit,
    /// Update complete
    Done,
    /// Update failed
    Failed,
}

/// Update state machine
#[derive(Debug, Clone, Copy)]
pub struct UpdateContext {
    /// Service being updated
    pub slot_idx: usize,
    /// Old slot (being replaced)
    pub old_slot: usize,
    /// New slot (replacement)
    pub new_slot: usize,
    /// Previous update slot
    pub prev_slot: usize,
    /// Next update slot
    pub next_slot: usize,
    /// Update phase
    pub phase: UpdatePhase,
    /// Update flags
    pub flags: u32,
    /// Prepare timer
    pub prepare_ticks: u64,
    /// Is system update (VM, RS)
    pub is_system: bool,
}

impl UpdateContext {
    pub const fn new(slot_idx: usize) -> Self {
        Self {
            slot_idx,
            old_slot: NO_SLOT,
            new_slot: NO_SLOT,
            prev_slot: NO_SLOT,
            next_slot: NO_SLOT,
            phase: UpdatePhase::None,
            flags: 0,
            prepare_ticks: 0,
            is_system: false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.phase != UpdatePhase::None && self.phase != UpdatePhase::Done
    }
}

/// Maximum simultaneous updates
const MAX_UPDATES: usize = 4;

/// Update context storage
struct UpdateStore {
    ctx: Option<UpdateContext>,
}

impl UpdateStore {
    const fn new() -> Self {
        Self { ctx: None }
    }
}

pub static mut UPDATE_CONTEXTS: [UpdateStore; MAX_UPDATES] = [
    UpdateStore::new(),
    UpdateStore::new(),
    UpdateStore::new(),
    UpdateStore::new(),
];

/// Start a hot update for a service.
pub fn start_update(slot_idx: usize, new_cmd: &[u8]) -> Result<usize, i32> {
    // Allocate a new slot for the updated service
    let new_slot = match alloc_slot() {
        Some(s) => s,
        None => return Err(-1),
    };

    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(-2),
    };

    // Find an available update context
    let mut ctx_found = false;
    unsafe {
        for ctx in UPDATE_CONTEXTS.iter_mut() {
            if ctx.ctx.is_none() {
                ctx.ctx = Some(UpdateContext::new(slot_idx));
                ctx_found = true;
                break;
            }
        }
    }

    if !ctx_found {
        return Err(-3);
    }

    // Set up new slot
    if let Some(label) = slot.get_label() {
        new_slot.set_label(label.as_bytes());
    }
    new_slot.is_system = slot.is_system;
    new_slot.priority = slot.priority;
    new_slot.quantum = slot.quantum;

    // Copy command path
    let len = new_cmd.len().min(63);
    new_slot.cmd_path[..len].copy_from_slice(&new_cmd[..len]);

    common::info!(
        "rs: starting update for service at slot {}",
        slot_idx
    );

    Ok(slot_idx)
}

/// Abort an in-progress update.
pub fn abort_update(slot_idx: usize) -> Result<(), i32> {
    common::info!("rs: aborting update for slot {}", slot_idx);

    unsafe {
        for ctx in UPDATE_CONTEXTS.iter_mut() {
            if let Some(ref mut c) = ctx.ctx {
                if c.slot_idx == slot_idx && c.is_active() {
                    *ctx = UpdateStore::new();
                    return Ok(());
                }
            }
        }
    }

    Err(-2)
}

/// Complete an update.
pub fn finish_update(slot_idx: usize) -> Result<(), i32> {
    common::info!("rs: finishing update for slot {}", slot_idx);

    unsafe {
        for ctx in UPDATE_CONTEXTS.iter_mut() {
            if let Some(ref mut c) = ctx.ctx {
                if c.slot_idx == slot_idx {
                    *ctx = UpdateStore::new();
                    return Ok(());
                }
            }
        }
    }

    Err(-2)
}

/// Request a service to prepare for update.
pub fn request_prepare_update(slot_idx: usize, timeout_ticks: u64) -> Result<(), i32> {
    if let Some(slot) = get_slot(slot_idx) {
        common::info!(
            "rs: requesting update prepare from {:?} (timeout {} ticks)",
            slot.get_label(),
            timeout_ticks
        );
    }
    Ok(())
}

/// Notify service of update start.
pub fn notify_update_start(slot_idx: usize) -> Result<(), i32> {
    if let Some(slot) = get_slot(slot_idx) {
        common::info!("rs: notifying {:?} of update start", slot.get_label());
    }
    Ok(())
}

/// Handle update preparation complete from service.
pub fn on_prepare_complete(slot_idx: usize) {
    if let Some(slot) = get_slot(slot_idx) {
        common::info!(
            "rs: update prepare complete for {:?}",
            slot.get_label()
        );
        slot.update_state = UpdateState::Active;
    }
}

/// Handle update preparation failed.
pub fn on_prepare_failed(slot_idx: usize, reason: i32) {
    if let Some(slot) = get_slot(slot_idx) {
        common::error!(
            "rs: update prepare failed for {:?}: {}",
            slot.get_label(),
            reason
        );
        slot.update_state = UpdateState::None;
    }
}

/// Rollback an update.
pub fn rollback_update(slot_idx: usize) -> Result<(), i32> {
    common::info!("rs: rolling back update for slot {}", slot_idx);

    if let Some(slot) = get_slot(slot_idx) {
        slot.update_state = UpdateState::Rollback;
        slot.update_state = UpdateState::None;
    }

    Ok(())
}

/// Check if a service is being updated.
pub fn is_updating(slot_idx: usize) -> bool {
    unsafe {
        for ctx in UPDATE_CONTEXTS.iter() {
            if let Some(ref c) = ctx.ctx {
                if c.slot_idx == slot_idx && c.is_active() {
                    return true;
                }
            }
        }
    }
    false
}

/// Get update state for a service.
pub fn get_update_state(slot_idx: usize) -> Option<UpdatePhase> {
    unsafe {
        for ctx in UPDATE_CONTEXTS.iter() {
            if let Some(ref c) = ctx.ctx {
                if c.slot_idx == slot_idx {
                    return Some(c.phase);
                }
            }
        }
    }
    None
}

/// VM/RS updates must be handled specially
pub fn is_critical_system_update(slot_idx: usize) -> bool {
    if let Some(slot) = get_slot(slot_idx) {
        if let Some(label) = slot.get_label() {
            return label == "vm" || label == "rs";
        }
    }
    false
}
