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

/// QEMU's `loongarch` virt board runs the stable counter at 100 MHz (the
/// frequency comes from the device tree; there is no CSR for it — CSR 0x20
/// is CPUID, not a frequency register).
const FALLBACK_FREQ_HZ: u64 = 100_000_000;

static COUNTER_FREQ_HZ: AtomicU64 = AtomicU64::new(FALLBACK_FREQ_HZ);

#[inline(always)]
unsafe fn read_counter() -> u64 {
    // LLVM's LoongArch assembler only accepts the single-operand spellings
    // `rdcntvl.w` / `rdcntvh.w` (implicit counter 0, the QEMU `virt`
    // machine's 100 MHz stable counter): it reads the low and high words
    // of the 64-bit counter into GPRs. High word first so lo can't wrap
    // into a new high word between the two reads.
    let lo: u32;
    let hi: u32;
    unsafe {
        core::arch::asm!("rdcntvh.w {v}", v = out(reg) hi,
                         options(nomem, nostack, preserves_flags));
        core::arch::asm!("rdcntvl.w {v}", v = out(reg) lo,
                         options(nomem, nostack, preserves_flags));
    }
    ((hi as u64) << 32) | lo as u64
}

/// Initialise the timer.
pub unsafe fn init() {
    COUNTER_FREQ_HZ.store(FALLBACK_FREQ_HZ, Ordering::Relaxed);
    common::info!(
        "timer: loongarch64 stable counter 0 at {} Hz",
        FALLBACK_FREQ_HZ
    );
    arm_periodic();
}

/// Tick rate for the scheduler: 100 Hz.
const TICK_HZ: u64 = 100;

/// Arm the CPU's constant timer as a periodic source and unmask the timer
/// interrupt line (ESTAT.IS[11], gated by ECFG.LIE[11]).
///
/// TCFG layout (QEMU `cpu_loongarch_set_timer_config`): bit 0 = EN,
/// bit 1 = PERIODIC, bits [63:2] = initial tick count (counted down at the
/// stable-counter frequency). `cpu_loongarch_timer_cb` re-arms the same
/// interval itself in periodic mode, so one write here is enough. The
/// interrupt is acknowledged with a write of 1 to TICLR (CSR 0x44) in
/// the architecture's common exception dispatcher.
unsafe fn arm_periodic() {
    let ticks = FALLBACK_FREQ_HZ / TICK_HZ; // 1_000_000 @ 100 MHz
    let tcfg = (ticks << 2) | 0b11; // INIT_VAL | PERIODIC | EN
    // Unmask the timer line before arming so the first expiry is visible.
    let ecfg = super::asm::read_ecfg() | (1u64 << 11);
    super::asm::write_ecfg(ecfg);
    core::arch::asm!(
        "csrxchg $t0, $t1, 0x41",
        in("$t0") tcfg,
        in("$t1") 0xFFFF_FFFF_u64, // full write
        lateout("$t0") _,
        options(nostack)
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
