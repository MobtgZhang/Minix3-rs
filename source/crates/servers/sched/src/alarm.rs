//! SCHED Alarm module.
//!
//! This module handles alarm timers for scheduling.

/// Alarm structure
#[derive(Debug, Clone, Copy)]
pub struct Alarm {
    pub ep: u32,
    pub expires: u64,
    pub period: u64,
}

impl Alarm {
    pub const fn new(ep: u32, expires: u64, period: u64) -> Self {
        Self { ep, expires, period }
    }
}

/// Maximum alarms
const MAX_ALARMS: usize = 64;

static mut ALARMS: [Option<Alarm>; MAX_ALARMS] = [None; MAX_ALARMS];

/// Set alarm timer.
pub fn set_alarm(ep: u32, expires: u64, period: u64) -> bool {
    unsafe {
        for alarm in ALARMS.iter_mut() {
            if alarm.is_none() {
                *alarm = Some(Alarm::new(ep, expires, period));
                return true;
            }
        }
    }
    false
}

/// Cancel alarm.
pub fn cancel_alarm(ep: u32) {
    unsafe {
        for alarm in ALARMS.iter_mut() {
            if let Some(ref a) = alarm {
                if a.ep == ep {
                    *alarm = None;
                    return;
                }
            }
        }
    }
}

/// Check expired alarms.
pub fn check_alarms(current_time: u64) -> [u32; MAX_ALARMS] {
    let mut expired = [0u32; MAX_ALARMS];
    let mut count = 0;
    unsafe {
        for (i, alarm) in ALARMS.iter_mut().enumerate() {
            if let Some(ref a) = alarm {
                if a.expires <= current_time && count < MAX_ALARMS {
                    expired[count] = a.ep;
                    count += 1;
                    // Reschedule periodic alarms
                    if a.period > 0 {
                        *alarm = Some(Alarm::new(a.ep, current_time + a.period, a.period));
                    } else {
                        *alarm = None;
                    }
                }
            }
        }
    }
    expired
}

/// Initialize scheduling timers.
pub fn init_scheduling() {
    // Set up balance timer
    set_alarm(0, 5000, 5000);
}
