//! SCHED Alarm module.
//!
//! This module handles alarm timers for scheduling.

/// Alarm structure
#[derive(Debug, Clone, Copy)]
struct Alarm {
    ep: u32,
    expires: u64,
    period: u64,
}

impl Alarm {
    const fn new(ep: u32, expires: u64, period: u64) -> Self {
        Self { ep, expires, period }
    }
}

/// Maximum alarms
const MAX_ALARMS: usize = 64;

pub struct AlarmTable {
    entries: [Option<Alarm>; MAX_ALARMS],
}

impl AlarmTable {
    pub const fn new() -> Self {
        Self { entries: [None; MAX_ALARMS] }
    }

    pub fn set_alarm(&mut self, ep: u32, expires: u64, period: u64) -> bool {
        let slot = self.entries.iter().position(|slot| slot.is_some_and(|alarm| alarm.ep == ep))
            .or_else(|| self.entries.iter().position(Option::is_none));
        if let Some(index) = slot {
            self.entries[index] = Some(Alarm::new(ep, expires, period));
            true
        } else {
            false
        }
    }

    pub fn cancel_alarm(&mut self, ep: u32) {
        if let Some(slot) = self.entries.iter_mut().find(|slot| slot.is_some_and(|alarm| alarm.ep == ep)) {
            *slot = None;
        }
    }

    pub fn check_alarms(&mut self, current_time: u64, mut on_expired: impl FnMut(u32)) {
        for slot in &mut self.entries {
            let Some(alarm) = *slot else { continue };
            if alarm.expires > current_time {
                continue;
            }
            *slot = if alarm.period == 0 {
                None
            } else {
                current_time.checked_add(alarm.period)
                    .map(|expires| Alarm::new(alarm.ep, expires, alarm.period))
            };
            on_expired(alarm.ep);
        }
    }
}
