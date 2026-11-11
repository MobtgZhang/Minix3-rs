//! LoongArch64 Stable Counter timer.
//!
//! Reads LoongArch stable counter 0 via `rdcnt.d` (64-bit) / `rdcntvl.w`
//! (32-bit low word). The counter frequency comes from the constant-timer
//! frequency CSR (address 0x20), which QEMU reports as 100 MHz on the
//! `loongarch` virt board.
//!
//! # Hardware assumptions (not verified on real silicon)
//!
//! * `rdcnt.d rd, cntid` with `cntid = 0` reads the 64-bit stable counter.
//!   If the assembler requires the counter id in a register rather than an
//!   immediate, change the `const 0` operand to a register operand holding 0.
//! * CSR 0x20 is the constant-timer frequency CSR; it returns the counter
//!   frequency in Hz (100 MHz on QEMU virt). If it reads 0, fall back to a
//!   100 MHz constant.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::timer as arch_timer;

/// Stable counter id: the always-running stable counter.
const CNT_ID: usize = 0;
/// Constant-timer frequency CSR address (LoongArch64, assumed).
const CTFREQ_CSR: usize = 0x20;
/// Fallback frequency if the frequency CSR reads 0 (QEMU virt: 100 MHz).
const FALLBACK_FREQ_HZ: u64 = 100_000_000;

static COUNTER_FREQ_HZ: AtomicU64 = AtomicU64::new(0);

#[inline(always)]
unsafe fn read_freq_csr() -> u64 {
    let v: u64;
    // Safety: reading a CSR is safe.
    unsafe {
        core::arch::asm!("csrrd {v}, {csr}", csr = const CTFREQ_CSR, v = out(reg) v,
                         options(nomem, nostack, preserves_flags));
    }
    v
}

#[inline(always)]
unsafe fn read_counter() -> u64 {
    let v: u64;
    // Safety: reading the stable counter is safe.
    unsafe {
        core::arch::asm!("rdcnt.d {v}, {cnt}", cnt = const CNT_ID, v = out(reg) v,
                         options(nomem, nostack, preserves_flags));
    }
    v
}

/// Initialise the timer: probe the counter frequency CSR.
pub unsafe fn init() {
    let mut freq = read_freq_csr();
    if freq == 0 {
        freq = FALLBACK_FREQ_HZ;
    }
    COUNTER_FREQ_HZ.store(freq, Ordering::Relaxed);
    common::info!(
        "timer: loongarch64 stable counter 0 at {} Hz",
        freq
    );
}

/// Read the stable counter (ticks since an arbitrary, implementation-defined
/// zero point; on QEMU it starts at 0).
pub fn now() -> u64 {
    unsafe { read_counter() }
}

/// Counter frequency in Hz.
pub fn freq() -> u64 {
    COUNTER_FREQ_HZ.load(Ordering::Relaxed)
}

/// Approximate uptime in microseconds since the counter started counting
/// (assumes the counter starts at 0, which holds on QEMU virt).
pub fn uptime_us() -> u64 {
    let ticks = now();
    let freq = freq();
    if freq == 0 {
        return 0;
    }
    ticks * 1_000_000 / freq
}

/// Called from the timer interrupt handler: advance the software tick
/// counter used by [`crate::timer`].
pub fn on_tick() {
    arch_timer::tick();
}
