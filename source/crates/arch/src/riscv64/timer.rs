//! RISC-V timer driver.
//!
//! Uses the `time` CSR for a wall-clock timestamp and schedules timer
//! interrupts through the SBI `set_timer` call (legacy extension 0x00).
//!
//! On QEMU's `virt` board:
//! - `time` CSR increments at a frequency set by the SBI (typically 10 MHz).
//! - The firmware's PMP denies S-mode direct access to the CLINT
//!   (0x0200_0000), so `mtimecmp` must *not* be written directly — the
//!   OpenSBI `sbi_set_timer` ecall (executing in M-mode, above the PMP)
//!   programs it on the calling hart's behalf.

#![allow(dead_code)]

use core::arch::asm;

use crate::timer as arch_timer;
use super::sbi;

#[inline(always)]
unsafe fn read_time() -> u64 {
    let v: u64;
    asm!("csrr {v}, time", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// Frequency of the `time` CSR in Hz (set by the firmware/SBI).
/// Default value is a conservative 10 MHz; the actual value may differ.
pub const TIME_FREQ_HZ: u64 = 10_000_000;

/// Initialise the timer subsystem.
pub fn init() {
    // Arm the first tick: a direct mtimecmp store would trap on the PMP,
    // so the alarm always goes through the SBI set_timer call. Without an
    // initial alarm no timer interrupt ever fires and the idle task's
    // `wfi` sleeps forever.
    let now = unsafe { read_time() };
    unsafe { sbi::set_timer(now + TIME_FREQ_HZ / 100) };
    common::info!(
        "timer: riscv64 via SBI set_timer, time freq = {} Hz",
        TIME_FREQ_HZ
    );
}

/// Read the current time from the `time` CSR.
#[inline(always)]
pub fn now() -> u64 {
    unsafe { read_time() }
}

/// Set the alarm to fire `ticks` ticks in the future.
pub fn set_alarm(ticks_from_now: u64) {
    let target = unsafe { read_time() }.saturating_add(ticks_from_now);
    unsafe { sbi::set_timer(target) };
}

/// Set the alarm to fire at an absolute `time` value.
pub fn set_alarm_abs(target: u64) {
    unsafe { sbi::set_timer(target) };
}

/// Clear the pending timer interrupt flag by pushing the alarm far away.
pub fn clear_alarm() {
    unsafe { sbi::set_timer(u64::MAX) };
}

/// Re-arm the timer interrupt one tick (10 ms) into the future. Called from
/// the interrupt path when scause identifies a supervisor timer interrupt —
/// the alarm is one-shot, so every tick must schedule the next one.
pub fn rearm() {
    let now = unsafe { read_time() };
    unsafe { sbi::set_timer(now + TIME_FREQ_HZ / 100) };
}

/// Called from the timer interrupt handler.
pub fn on_tick() {
    arch_timer::tick();
}
