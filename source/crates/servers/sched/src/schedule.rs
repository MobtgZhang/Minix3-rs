//! SCHED Schedule module.
//!
//! This module provides process scheduling functionality.

use common::Endpoint;

/// Maximum processes
const MAX_PROCS: usize = 64;

/// Scheduling policy
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedPolicy {
    RoundRobin,
    Fair,
    Realtime,
}

/// Process scheduling info
#[derive(Debug, Clone, Copy)]
pub struct SchedProc {
    pub active: bool,
    pub endpoint: Endpoint,
    pub priority: u8,
    pub max_priority: u8,
    pub quantum: u32,
    pub time_slice: u32,
    pub nice: i8,
    pub cpu: u8,
    pub cpu_mask: u32,
    pub parent: Endpoint,
    pub policy: SchedPolicy,
}

impl SchedProc {
    pub const fn empty() -> Self {
        Self {
            active: false,
            endpoint: Endpoint::new(0),
            priority: 20,
            max_priority: 0,
            quantum: 0,
            time_slice: 100,
            nice: 0,
            cpu: 0,
            cpu_mask: 1,
            parent: Endpoint::new(0),
            policy: SchedPolicy::RoundRobin,
        }
    }
}

static mut PROCS: [SchedProc; MAX_PROCS] = [SchedProc::empty(); MAX_PROCS];

/// Find slot by endpoint.
pub fn find_slot(ep: Endpoint) -> Option<usize> {
    unsafe {
        for (i, p) in PROCS.iter().enumerate() {
            if p.active && p.endpoint == ep {
                return Some(i);
            }
        }
    }
    None
}

/// Allocate slot.
pub fn alloc_slot(ep: Endpoint) -> Option<usize> {
    unsafe {
        for (i, p) in PROCS.iter_mut().enumerate() {
            if !p.active {
                *p = SchedProc::empty();
                p.active = true;
                p.endpoint = ep;
                return Some(i);
            }
        }
    }
    None
}

/// Free slot.
pub fn free_slot(ep: Endpoint) {
    if let Some(i) = find_slot(ep) {
        unsafe {
            PROCS[i] = SchedProc::empty();
        }
    }
}

/// Get process info.
pub fn get_proc(ep: Endpoint) -> Option<&'static SchedProc> {
    find_slot(ep).map(|i| unsafe { &PROCS[i] })
}

/// Set priority.
pub fn set_priority(ep: Endpoint, priority: u8) {
    if let Some(i) = find_slot(ep) {
        unsafe {
            PROCS[i].priority = priority;
        }
    }
}

/// Get priority.
pub fn get_priority(ep: Endpoint) -> u8 {
    find_slot(ep).map(|i| unsafe { PROCS[i].priority }).unwrap_or(0)
}

/// Nice to priority conversion.
pub fn nice_to_priority(nice: i8) -> u8 {
    // nice: -20 to 19 -> priority: 0 to USER_Q (39)
    let base = 20;
    let shift = (nice + base) as u8;
    shift.min(39)
}

/// Pick CPU for process (SMP load balancing).
pub fn pick_cpu(cpu_mask: u32) -> u8 {
    // Simple round-robin for now
    0
}

/// Schedule process using sys_schedule.
pub fn schedule_process(ep: Endpoint) -> i32 {
    if let Some(i) = find_slot(ep) {
        let proc = unsafe { &PROCS[i] };
        common::info!(
            "sched: scheduling {:?} priority={} cpu={}",
            ep, proc.priority, proc.cpu
        );
    }
    0
}

/// Count active processes.
pub fn count_procs() -> usize {
    unsafe {
        PROCS.iter().filter(|p| p.active).count()
    }
}
