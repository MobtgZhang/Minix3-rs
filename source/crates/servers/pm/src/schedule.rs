//! Scheduler integration for PM server.
//!
//! This module provides the interface between PM and the SCHED server.
//! It handles:
//! - Initial scheduling setup for new processes
//! - Nice value to priority conversion
//! - Scheduling notifications

use crate::proc::{MProc, ProcFlags, get_mprocs_mut, find_by_endpoint_mut};
use common::message::callnr;

/// Scheduler endpoint
const SCHED_ENDPOINT: u32 = 0x15;

/// Minimum user priority (highest priority)
pub const MIN_USER_Q: u8 = 0;

/// Maximum user priority (lowest priority)
pub const MAX_USER_Q: u8 = 15;

/// Default user priority
pub const USER_Q: u8 = 10;

/// System process priority
pub const SYS_Q: u8 = 0;

/// Default time slice in milliseconds
pub const DEFAULT_USER_TIME_SLICE: u32 = 200;

/// Minimum time slice
pub const MIN_TIME_SLICE: u32 = 50;

/// Maximum time slice
pub const MAX_TIME_SLICE: u32 = 1000;

/// Convert nice value to scheduler priority.
///
/// Nice values range from -20 (highest priority) to 19 (lowest priority).
/// Scheduler uses priorities from 0 (highest) to MAX_USER_Q (lowest).
///
/// # Arguments
/// * `nice` - Nice value (-20 to 19)
///
/// # Returns
/// * Scheduler priority
pub fn nice_to_priority(nice: i32) -> u8 {
    // Clamp nice to valid range
    let nice = nice.clamp(-20, 19);

    // Map nice to priority
    // nice = -20 -> priority = MIN_USER_Q (0)
    // nice = 0   -> priority = USER_Q (10)
    // nice = 19  -> priority = MAX_USER_Q (15)
    let nice_offset = (nice + 20) as f64; // Range: 0 to 39
    let priority_range = (MAX_USER_Q - MIN_USER_Q) as f64; // 15
    let offset = ((nice_offset / 39.0) * priority_range) as u8;

    (USER_Q + offset).min(MAX_USER_Q)
}

/// Get default time slice for a priority.
///
/// Higher priority processes get shorter time slices for responsiveness.
///
/// # Arguments
/// * `priority` - Process priority (0 to MAX_USER_Q)
///
/// # Returns
/// * Time slice in milliseconds
pub fn priority_to_quantum(priority: u8) -> u32 {
    // Priority 0 (highest) = MIN_TIME_SLICE
    // Priority MAX_USER_Q (lowest) = MAX_TIME_SLICE
    let base = MIN_TIME_SLICE as f64;
    let range = (MAX_TIME_SLICE - MIN_TIME_SLICE) as f64;
    let priority_range = MAX_USER_Q as f64;

    let quantum = base + (priority as f64 / priority_range) * range;
    quantum as u32
}

/// Request scheduler to start scheduling a process.
///
/// Creates a SCHEDULING_START message to hand process scheduling control
/// to the scheduler server.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
/// * `parent_ep` - Parent process endpoint
/// * `is_user` - True if this is a user process
/// * `nice` - Nice value for priority calculation
///
/// # Returns
/// * `true` if message was sent successfully
pub fn sched_init(proc_ep: u32, parent_ep: u32, is_user: bool, nice: i32) -> bool {
    let quantum = if is_user {
        let priority = nice_to_priority(nice);
        priority_to_quantum(priority)
    } else {
        // System processes get longer time slices
        DEFAULT_USER_TIME_SLICE * 2
    };

    common::info!(
        "pm: sched_init ep={} parent={} is_user={} nice={} priority={} quantum={}ms",
        proc_ep, parent_ep, is_user, nice,
        if is_user { nice_to_priority(nice) } else { SYS_Q },
        quantum
    );

    // In a real implementation, this would send a message to SCHED
    true
}

/// Request scheduler to stop scheduling a process.
///
/// Called when a process exits or is being terminated.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
///
/// # Returns
/// * `true` if message was sent successfully
pub fn sched_stop(proc_ep: u32) -> bool {
    common::info!("pm: sched_stop ep={}", proc_ep);
    // In a real implementation, this would send a message to SCHED
    true
}

/// Request scheduler to change process nice value.
///
/// Called when a process changes its priority via nice() or setpriority().
///
/// # Arguments
/// * `proc_ep` - Process endpoint
/// * `nice` - New nice value (-20 to 19)
///
/// # Returns
/// * `true` if message was sent successfully
pub fn sched_nice(proc_ep: u32, nice: i32) -> bool {
    let priority = nice_to_priority(nice);
    let quantum = priority_to_quantum(priority);

    common::info!(
        "pm: sched_nice ep={} nice={} -> priority={} quantum={}ms",
        proc_ep, nice, priority, quantum
    );

    // In a real implementation, this would send a message to SCHED
    true
}

/// Notify scheduler that process quantum expired.
///
/// Called when the kernel determines a process has used its time slice.
///
/// # Arguments
/// * `proc_ep` - Process endpoint
///
/// # Returns
/// * `true` if notification was sent
pub fn sched_noquantum(proc_ep: u32) -> bool {
    common::info!("pm: sched_noquantum ep={}", proc_ep);
    // In a real implementation, this would send a message to SCHED
    true
}

/// Handle SCHED reply after a scheduling operation.
///
/// # Arguments
/// * `reply` - The reply message from SCHED
///
/// # Returns
/// * `Ok(())` on success
/// * `Err(error_code)` on failure
pub fn handle_sched_reply(reply: &common::RawMessage) -> Result<(), i32> {
    let result = reply.get_u32(4) as i32;

    if result < 0 {
        common::warn!("pm: SCHED reply error: {}", result);
        return Err(result);
    }

    common::info!("pm: SCHED reply OK");
    Ok(())
}

/// Initialize scheduling for a forked child process.
///
/// Called after fork() to hand the child to the scheduler.
pub fn sched_start_user(child_ep: u32, parent_ep: u32, parent_nice: i32) -> bool {
    sched_init(child_ep, parent_ep, true, parent_nice)
}

/// Initialize scheduling for a system process.
///
/// System processes (like RS-managed services) typically have
/// higher priority and longer time slices.
pub fn sched_start_system(proc_ep: u32) -> bool {
    // System processes use scheduler's default scheduling
    common::info!("pm: sched_start_system ep={}", proc_ep);
    true
}

/// Check if process should be scheduled by PM or SCHED.
///
/// Privileged processes (system servers) are typically scheduled by PM
/// directly, while user processes are scheduled by the SCHED server.
pub fn is_user_process(proc: &MProc) -> bool {
    !proc.mp_flags.contains(ProcFlags::PRIV_PROC)
}
