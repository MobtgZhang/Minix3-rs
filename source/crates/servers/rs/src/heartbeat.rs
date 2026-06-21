//! RS Heartbeat monitoring.
//!
//! This module implements heartbeat monitoring for services,
//! matching the C implementation in request.c.

use crate::slot::{ServiceSlot, ServiceState, get_slot, RS_MAX_SLOTS};
use common::Endpoint;

/// Maximum backoff time in ticks
pub const MAX_BACKOFF: u64 = 60000;

/// Initial backoff time in ticks
pub const INITIAL_BACKOFF: u64 = 100;

/// Default heartbeat period in milliseconds
pub const DEFAULT_HEARTBEAT_PERIOD: u32 = 1000;

/// Default alive timeout multiplier
pub const DEFAULT_ALIVE_MULTIPLIER: u32 = 3;

/// Maximum number of timed out services to track
const MAX_TIMEOUTS: usize = 8;

/// Process heartbeat information
#[derive(Debug, Clone, Copy)]
pub struct HeartbeatInfo {
    /// Last heartbeat timestamp
    pub last_ticks: u64,
    /// Expected next heartbeat timestamp
    pub next_ticks: u64,
    /// Heartbeat period in ms
    pub period_ms: u32,
    /// Alive timeout in ms
    pub timeout_ms: u32,
    /// Check timestamp
    pub check_ticks: u64,
    /// Current backoff value
    pub backoff: u32,
    /// Number of missed heartbeats
    pub missed: u32,
}

impl HeartbeatInfo {
    pub const fn new(period_ms: u32) -> Self {
        Self {
            last_ticks: 0,
            next_ticks: 0,
            period_ms,
            timeout_ms: period_ms * DEFAULT_ALIVE_MULTIPLIER,
            check_ticks: 0,
            backoff: 0,
            missed: 0,
        }
    }

    pub fn is_alive(&self, current_ticks: u64) -> bool {
        current_ticks <= self.next_ticks + (self.timeout_ms as u64)
    }

    pub fn update(&mut self, current_ticks: u64) {
        self.last_ticks = current_ticks;
        self.next_ticks = current_ticks + (self.period_ms as u64);
        self.missed = 0;
    }

    pub fn check_timeout(&mut self, current_ticks: u64) -> bool {
        if current_ticks > self.next_ticks + (self.timeout_ms as u64) {
            self.missed += 1;
            self.backoff = calculate_backoff(self.missed);
            true
        } else {
            false
        }
    }
}

/// Calculate backoff time based on missed heartbeats.
pub fn calculate_backoff(missed: u32) -> u32 {
    let exp = if missed > 10 { 10 } else { missed };
    let mut backoff = INITIAL_BACKOFF as u32;
    for _ in 0..exp {
        backoff = backoff.saturating_mul(2);
    }
    backoff.min(MAX_BACKOFF as u32)
}

/// Process heartbeat from a service.
///
/// Updates the heartbeat timestamp and checks if the service is alive.
pub fn handle_heartbeat(slot_idx: usize, current_ticks: u64) -> bool {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return false,
    };

    if slot.state != ServiceState::Running {
        return false;
    }

    // Update heartbeat info
    slot.heartbeat_ticks = current_ticks;

    common::info!(
        "rs: heartbeat from {:?} at tick {}",
        slot.get_label(),
        current_ticks
    );

    true
}

/// Check if a service is alive based on heartbeat.
pub fn is_alive(slot: &ServiceSlot, current_ticks: u64) -> bool {
    if slot.state != ServiceState::Running {
        return false;
    }

    if slot.period_ms == 0 {
        // No heartbeat expected
        return true;
    }

    let elapsed = current_ticks.saturating_sub(slot.heartbeat_ticks);
    let timeout = (slot.period_ms * DEFAULT_ALIVE_MULTIPLIER) as u64;

    elapsed <= timeout
}

/// Periodically check all services for heartbeat timeout.
///
/// This function should be called periodically (e.g., every second).
/// Returns the number of timed out services found.
pub fn check_heartbeats(current_ticks: u64) -> usize {
    let mut count = 0;

    unsafe {
        for i in 0..RS_MAX_SLOTS {
            let slot = &mut crate::slot::SERVICE_SLOTS[i];
            if slot.in_use && slot.state == ServiceState::Running {
                if !is_alive(slot, current_ticks) {
                    common::warn!(
                        "rs: heartbeat timeout for {:?} (last: {}, current: {})",
                        slot.get_label(),
                        slot.heartbeat_ticks,
                        current_ticks
                    );
                    count += 1;
                    slot.restarts += 1;

                    if slot.restarts > 10 {
                        common::error!(
                            "rs: service {:?} exceeded max restarts",
                            slot.get_label()
                        );
                        slot.state = crate::slot::ServiceState::Idle;
                    } else {
                        slot.state = crate::slot::ServiceState::Restarting;
                    }
                }
            }
        }
    }

    count
}

/// Handle service crash due to heartbeat timeout.
pub fn handle_crash(slot_idx: usize) {
    if let Some(slot) = get_slot(slot_idx) {
        common::error!(
            "rs: service {:?} crashed (heartbeat timeout), restarts: {}",
            slot.get_label(),
            slot.restarts
        );

        slot.state = ServiceState::Restarting;
    }
}

/// Send heartbeat to a service.
///
/// Called to check if a service is still responsive.
pub fn ping_service(slot_idx: usize) -> bool {
    let slot = match get_slot(slot_idx) {
        Some(s) => s,
        None => return false,
    };

    if slot.endpoint.raw() == 0 {
        return false;
    }

    common::info!("rs: ping service {:?}", slot.get_label());

    // In real implementation, would send a message to the service
    true
}

/// Get the expected heartbeat period for a service.
pub fn get_heartbeat_period(slot: &ServiceSlot) -> u32 {
    if slot.period_ms > 0 {
        slot.period_ms
    } else {
        DEFAULT_HEARTBEAT_PERIOD
    }
}

/// Set heartbeat period for a service.
pub fn set_heartbeat_period(slot: &mut ServiceSlot, period_ms: u32) {
    slot.period_ms = period_ms;
}

/// Disable heartbeat monitoring for a service.
pub fn disable_heartbeat(slot: &mut ServiceSlot) {
    slot.period_ms = 0;
    slot.alive_ticks = 0;
    slot.check_ticks = 0;
}
