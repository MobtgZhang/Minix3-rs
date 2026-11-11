//! AArch64 generic timer driver.
//!
//! Uses the ARM Generic Timer (CNTPCT_EL0 / CNTVCT_EL0) for the wall-clock
//! timestamp and TPIDR_EL0 as a per-CPU time base (cycle counter).
//! CNTP_TVAL_EL0 is used for interval timer interrupts (alarm).

#![allow(dead_code)]

use core::arch::asm;

use super::asm as arch_asm;
use crate::timer as arch_timer;

/// Frequency of the system counter (CNTFRQ_EL0), cached after first read.
static mut CNTFRQ_HZ: u64 = 0;

/// Initialise the generic timer. Reads and caches the counter frequency.
pub unsafe fn init() {
    let freq = arch_asm::read_cntfrq() as u64;
    CNTFRQ_HZ = freq;
    common::info!("timer: aarch64 generic timer @ {} Hz", freq);
}

/// Read the physical counter value (CNTPCT_EL0).
#[inline(always)]
pub fn now() -> u64 {
    unsafe {
        let val: u64;
        asm!("mrs {v}, cntpct_el0", v = out(reg) val, options(nomem, nostack, preserves_flags));
        val
    }
}

/// Read the virtual counter value (CNTVCT_EL0).
#[inline(always)]
pub fn now_virt() -> u64 {
    let val: u64;
    unsafe { asm!("mrs {v}, cntvct_el0", v = out(reg) val, options(nomem, nostack, preserves_flags)); }
    val
}

/// Returns the counter frequency in Hz.
pub fn frequency() -> u64 {
    unsafe { CNTFRQ_HZ }
}

/// Set the CNTP_TVAL_EL0 timer to fire after `ticks` ticks.
#[inline(always)]
pub fn set_alarm(ticks: u32) {
    unsafe {
        asm!("msr cntp_tval_el0, {v:w}", v = in(reg) ticks, options(nomem, nostack, preserves_flags));
    }
}

/// Enable CNTP timer interrupts (set the enable bit in CNTP_CTL_EL0).
#[inline(always)]
pub fn enable_timer_irq() {
    // CNTP_CTL_EL0: bit 0 = enable
    unsafe {
        asm!("msr cntp_ctl_el0, {v}", v = in(reg) 1u64, options(nostack, preserves_flags));
    }
}

/// Disable CNTP timer interrupts.
#[inline(always)]
pub fn disable_timer_irq() {
    unsafe {
        asm!("msr cntp_ctl_el0, {v}", v = in(reg) 0u64, options(nostack, preserves_flags));
    }
}

/// Write TPIDR_EL0 (per-CPU register, often used as a time base).
#[inline(always)]
pub fn set_tpidr_el0(val: u64) {
    unsafe { asm!("msr tpidr_el0, {v}", v = in(reg) val, options(nostack, preserves_flags)); }
}

/// Read TPIDR_EL0.
#[inline(always)]
pub fn get_tpidr_el0() -> u64 {
    let val: u64;
    unsafe { asm!("mrs {v}, tpidr_el0", v = out(reg) val, options(nomem, nostack, preserves_flags)); }
    val
}

/// Called from the timer interrupt handler.
pub fn on_tick() {
    arch_timer::tick();
}
