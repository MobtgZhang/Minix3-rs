//! Monotonic timer abstractions.

#![no_std]

use core::sync::atomic::{AtomicU64, Ordering};

/// Monotonically increasing timer ticks since boot.
static TICKS: AtomicU64 = AtomicU64::new(0);

/// Read the current tick count.
pub fn now() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Advance the tick counter (called from the per-architecture interrupt
/// handler).
pub fn tick() {
    let _ = TICKS.fetch_add(1, Ordering::Relaxed);
}

/// Convert `ticks` to microseconds given the configured tick rate.
pub const fn ticks_to_us(ticks: u64, hz: u64) -> u64 {
    (ticks * 1_000_000) / hz
}

/// Convert microseconds to ticks.
pub const fn us_to_ticks(us: u64, hz: u64) -> u64 {
    (us * hz) / 1_000_000
}
