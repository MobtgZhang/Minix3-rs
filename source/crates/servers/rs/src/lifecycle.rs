//! RS Service Lifecycle Management.
//!
//! This module handles the complete lifecycle of services including:
//! - Service creation (fork + exec)
//! - Service starting
//! - Service stopping
//! - Service restarting
//! - Service termination

use crate::slot::{ServiceSlot, ServiceState, get_slot, alloc_slot, free_slot};
use common::{Endpoint, RawMessage};
use common::error::Error;
use common::message::callnr;

/// PM endpoint
const PM_ENDPOINT: Endpoint = Endpoint::new(0x12);
/// VFS endpoint
const VFS_ENDPOINT: Endpoint = Endpoint::new(0x14);
/// VM endpoint
const VM_ENDPOINT: Endpoint = Endpoint::new(0x13);
/// SCHED endpoint
const SCHED_ENDPOINT: Endpoint = Endpoint::new(0x15);

/// Maximum restart attempts before giving up
const MAX_RESTART_ATTEMPTS: u32 = 10;

/// Maximum backoff time (ticks)
const MAX_BACKOFF: u64 = 60000;

/// Initial backoff time (ticks)
const INITIAL_BACKOFF: u64 = 100;

/// Create a new service.
///
/// This involves:
/// 1. Allocating a slot
/// 2. Forking a new process via PM
/// 3. Executing the service binary via PM
/// 4. Setting up scheduling
///
/// Returns the new slot index on success.
pub fn create_service(label: &[u8], is_system: bool) -> Result<usize, i32> {
    // Allocate slot
    let slot = match alloc_slot() {
        Some(s) => s,
        None => return Err(Error::NoMem.errno()),
    };

    // Set label
    slot.set_label(label);
    slot.is_system = is_system;
    slot.endpoint = Endpoint::new(0); // Will be set after fork

    let slot_idx = slot.slot;
    common::info!("rs: creating service {:?} (slot {})", label, slot_idx);

    Ok(slot_idx)
}

/// Start a service.
///
/// This involves:
/// 1. Sending fork request to PM
/// 2. Executing the service binary
/// 3. Waiting for RS_UP message from the service
pub fn start_service(slot_idx: usize) -> Result<(), i32> {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(Error::NoEnt.errno()),
    };

    // Mark as starting
    slot.state = ServiceState::Starting;

    common::info!(
        "rs: starting service {:?} from {:?}",
        slot.get_label(),
        core::str::from_utf8(&slot.cmd_path).unwrap_or("<invalid>")
    );

    // In a real implementation, this would:
    // 1. Send PM_SRV_FORK to PM
    // 2. Send PM_EXEC to PM with the service binary
    // 3. Wait for the service to send RS_UP

    Ok(())
}

/// Stop a service gracefully.
///
/// Sends SIGTERM to the service and waits for it to exit.
pub fn stop_service(slot_idx: usize, timeout_ms: u32) -> Result<(), i32> {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(Error::NoEnt.errno()),
    };

    if !slot.is_active() {
        return Err(Error::NoEnt.errno());
    }

    common::info!(
        "rs: stopping service {:?} (timeout {}ms)",
        slot.get_label(),
        timeout_ms
    );

    slot.state = ServiceState::Stopping;

    // In a real implementation:
    // 1. Send SIGTERM to the service
    // 2. Wait for the service to exit or timeout
    // 3. If timeout, send SIGKILL

    Ok(())
}

/// Restart a service.
///
/// Stops the service and starts it again.
pub fn restart_service(slot_idx: usize) -> Result<(), i32> {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(Error::NoEnt.errno()),
    };

    common::info!(
        "rs: restarting service {:?} (attempt {})",
        slot.get_label(),
        slot.restarts + 1
    );

    // Stop first
    stop_service(slot_idx, 5000)?;

    // Increment restart count
    slot.restarts += 1;

    // Calculate backoff
    let backoff = calculate_backoff(slot.restarts);
    if backoff > 0 {
        common::info!("rs: backoff {}ms before restart", backoff);
        // In real implementation, sleep for backoff time
    }

    // Start again
    start_service(slot_idx)
}

/// Terminate a service immediately.
///
/// Sends SIGKILL and frees the slot.
pub fn terminate_service(slot_idx: usize) -> Result<(), i32> {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(Error::NoEnt.errno()),
    };

    common::info!("rs: terminating service {:?}", slot.get_label());

    // In real implementation:
    // 1. Send SIGKILL to the service
    // 2. Send VM_EXIT to VM
    // 3. Free the slot

    slot.state = ServiceState::Idle;
    free_slot(slot_idx);

    Ok(())
}

/// Handle service exit.
///
/// Called when a service exits unexpectedly.
pub fn service_exited(slot_idx: usize, exit_code: i32) {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return,
    };

    slot.exit_status = exit_code;

    common::warn!(
        "rs: service {:?} exited with code {} (restarts: {})",
        slot.get_label(),
        exit_code,
        slot.restarts
    );

    // Check if we should restart
    if slot.restarts < MAX_RESTART_ATTEMPTS {
        slot.state = ServiceState::Restarting;

        if let Err(e) = restart_service(slot_idx) {
            common::error!("rs: failed to restart service: {}", e);
            slot.state = ServiceState::Idle;
        }
    } else {
        common::error!(
            "rs: service {:?} exceeded max restart attempts",
            slot.get_label()
        );
        slot.state = ServiceState::Idle;
        free_slot(slot_idx);
    }
}

/// Calculate backoff time based on restart count.
///
/// Uses exponential backoff with a maximum.
fn calculate_backoff(restarts: u32) -> u64 {
    let backoff = INITIAL_BACKOFF * (2_u64.wrapping_pow(restarts.min(10)));
    backoff.min(MAX_BACKOFF)
}

/// Send a message to a service.
pub fn send_to_service(slot_idx: usize, msg: &mut RawMessage) -> Result<(), i32> {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(Error::NoEnt.errno()),
    };

    if slot.endpoint.raw() == 0 {
        return Err(Error::NoEnt.errno());
    }

    // In real implementation, use libsys::ipc::sendrec
    common::info!(
        "rs: sending message {} to service {:?}",
        msg.m_type(),
        slot.get_label()
    );

    Ok(())
}

/// Wait for a service to come up.
pub fn wait_for_service(slot_idx: usize, timeout_ms: u32) -> Result<(), i32> {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return Err(Error::NoEnt.errno()),
    };

    common::info!(
        "rs: waiting for service {:?} (timeout {}ms)",
        slot.get_label(),
        timeout_ms
    );

    // In real implementation:
    // 1. Set a timer for timeout_ms
    // 2. Wait for RS_UP message
    // 3. If timeout, return error

    Ok(())
}

/// Check if a service is healthy.
pub fn is_service_healthy(slot_idx: usize) -> bool {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return false,
    };

    // Check if endpoint is set and state is Running
    slot.endpoint.raw() != 0 && slot.state == ServiceState::Running
}
