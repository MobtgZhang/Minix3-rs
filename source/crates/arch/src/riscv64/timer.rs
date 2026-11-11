//! RISC-V timer driver.
//!
//! Uses the `time` CSR for a wall-clock timestamp and the CLINT (Core-Local
//! Interruptor) at 0x200_0000 for timer interrupts.
//!
//! On QEMU's `virt` board:
//! - `time` CSR increments at a frequency set by the SBI (typically 10 MHz).
//! - `mtimecmp` is written to schedule the next timer interrupt.

#![allow(dead_code)]

use core::arch::asm;

use crate::timer as arch_timer;

// Base address of the CLINT (Core-Local Interruptor).
const CLINT_BASE: usize = 0x200_0000;

// mtimecmp register offset (relative to CLINT_BASE, per hart; on single-hart
// QEMU virt this is just CLINT_BASE + 0x4000).
const CLINT_MTIMECMP: usize = 0x4000;

// mtime register (read-only counter).
const CLINT_MTIME: usize = 0xBFF8;

#[inline(always)]
unsafe fn read_time() -> u64 {
    let v: u64;
    asm!("csrr {v}, time", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn read_mtime() -> u64 {
    let v: u64;
    asm!("addi t5, {a}, 0; lwu {v}, 0(t5)", v = out(reg) v, a = in(reg) CLINT_BASE + CLINT_MTIME, options(nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn write_mtimecmp(val: u64) {
    asm!("addi t5, {a}, 0; sw {v}, 0(t5)", v = in(reg) val as u32, a = in(reg) CLINT_BASE + CLINT_MTIMECMP, options(nostack, preserves_flags));
    // Also write the high 32 bits for 64-bit mtimecmp.
    asm!("addi t5, {a}, 0; sw {v}, 0(t5)", v = in(reg) (val >> 32) as u32, a = in(reg) CLINT_BASE + CLINT_MTIMECMP + 4, options(nostack, preserves_flags));
}

/// Frequency of the `time` CSR in Hz (set by the firmware/SBI).
/// Default value is a conservative 10 MHz; the actual value may differ.
pub const TIME_FREQ_HZ: u64 = 10_000_000;

/// Initialise the timer subsystem.
pub unsafe fn init() {
    // Disable timer interrupt by setting mtimecmp to max (no future interrupt).
    write_mtimecmp(u64::MAX);
    common::info!(
        "timer: riscv64 CLINT @ {:#x}, time freq = {} Hz",
        CLINT_BASE,
        TIME_FREQ_HZ
    );
}

/// Read the current time from the `time` CSR.
#[inline(always)]
pub fn now() -> u64 {
    unsafe { read_time() }
}

/// Set the alarm (mtimecmp) to fire `ticks` ticks in the future.
pub fn set_alarm(ticks_from_now: u64) {
    let now = unsafe { read_mtime() };
    let target = now.saturating_add(ticks_from_now);
    unsafe { write_mtimecmp(target) };
}

/// Set the alarm to fire at an absolute `mtimecmp` value.
pub fn set_alarm_abs(target: u64) {
    unsafe { write_mtimecmp(target) };
}

/// Clear the pending timer interrupt flag by setting mtimecmp to a large value.
pub fn clear_alarm() {
    unsafe { write_mtimecmp(u64::MAX) };
}

/// Called from the timer interrupt handler.
pub fn on_tick() {
    arch_timer::tick();
}
