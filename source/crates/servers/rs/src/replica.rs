//! RS Replica System.
//!
//! This module implements service replication for high availability.

use crate::slot::{ServiceSlot, ServiceState, get_slot, alloc_slot, NO_SLOT, swap_slots as do_swap};
use common::Endpoint;

/// Maximum replicas per service
const MAX_REPLICAS: usize = 2;

/// Replica state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplicaState {
    None,
    Primary,
    Backup,
    Syncing,
}

/// Replica information
#[derive(Debug, Clone, Copy)]
pub struct ReplicaInfo {
    pub slot: usize,
    pub state: ReplicaState,
    pub sync_progress: u8,
}

impl ReplicaInfo {
    pub const fn new(slot: usize) -> Self {
        Self {
            slot,
            state: ReplicaState::None,
            sync_progress: 0,
        }
    }
}

/// Create a replica of a service.
pub fn clone_slot(src_idx: usize) -> Result<usize, i32> {
    let src = match get_slot(src_idx) {
        Some(s) => s,
        None => return Err(-1),
    };

    if !src.is_active() {
        return Err(-2);
    }

    let new_slot = match alloc_slot() {
        Some(s) => s,
        None => return Err(-3),
    };

    if let Some(label) = src.get_label() {
        new_slot.set_label(label.as_bytes());
    }
    new_slot.is_system = src.is_system;
    new_slot.priority = src.priority;
    new_slot.quantum = src.quantum;

    common::info!("rs: created replica of service at slot {}", src_idx);

    Ok(src_idx)
}

/// Swap primary and backup replicas.
pub fn swap_replicas(idx1: usize, idx2: usize) -> bool {
    do_swap(idx1, idx2)
}

/// Sync a replica with the primary.
pub fn sync_replica(replica_idx: usize) -> Result<(), i32> {
    if let Some(slot) = get_slot(replica_idx) {
        common::info!("rs: syncing replica of {:?}", slot.get_label());
    }
    Ok(())
}

/// Promote a backup replica to primary.
pub fn promote_replica(replica_idx: usize) -> Result<(), i32> {
    if let Some(slot) = get_slot(replica_idx) {
        common::info!("rs: promoting replica of {:?} to primary", slot.get_label());
        slot.state = ServiceState::Running;
    }
    Ok(())
}

/// Demote primary to backup.
pub fn demote_primary(primary_idx: usize) -> Result<(), i32> {
    if let Some(slot) = get_slot(primary_idx) {
        common::info!("rs: demoting {:?} to backup", slot.get_label());
    }
    Ok(())
}
