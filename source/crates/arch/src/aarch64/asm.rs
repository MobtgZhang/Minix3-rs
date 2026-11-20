//! AArch64 inline-assembly primitives. Concentrating every `asm!`
//! invocation for this ISA here keeps the rest of the codebase clean.


use core::arch::asm;

use crate::context::Context;

/// Enable IRQs at EL1 by clearing the `I` bit of `DAIF`.
#[inline(always)]
pub unsafe fn enable_irqs() {
    asm!("msr daifclr, #0xF", options(nomem, nostack, preserves_flags));
}

/// Disable IRQs at EL1 by setting the `I` bit of `DAIF`.
#[inline(always)]
pub unsafe fn disable_irqs() {
    asm!("msr daifset, #0xF", options(nomem, nostack, preserves_flags));
}

/// Save the current `I` bit of `DAIF` and disable IRQs.
/// Returns `true` if IRQs were enabled before.
#[inline(always)]
pub unsafe fn save_and_disable_irqs() -> bool {
    let daif: u64;
    asm!(
        "mrs {v}, daif",
        "msr daifset, #0xF",
        v = out(reg) daif,
        options(nomem, nostack, preserves_flags)
    );
    (daif & 0x80) == 0
}

/// `WFI` – wait for interrupt. Used by the idle loop.
#[inline(always)]
pub fn wfi() { unsafe { asm!("wfi", options(nomem, nostack, preserves_flags)) } }

/// `ISB` – instruction synchronization barrier.
#[inline(always)]
pub fn isb() { unsafe { asm!("isb", options(nostack, preserves_flags)) } }

/// Read `CNTPCT_EL0` – physical counter value.
#[inline(always)]
pub unsafe fn read_cntpct() -> u64 {
    let v: u64;
    asm!("mrs {v}, cntpct_el0", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// Read `CNTFRQ_EL0` – frequency of the system counter (Hz).
#[inline(always)]
pub unsafe fn read_cntfrq() -> u32 {
    let v: u64;
    asm!("mrs {v}, cntfrq_el0", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v as u32
}

/// Write `VBAR_EL1` – vector base address for EL1.
#[inline(always)]
pub unsafe fn write_vbar(addr: u64) {
    asm!("msr vbar_el1, {v}", v = in(reg) addr, options(nomem, nostack, preserves_flags));
}

/// Read `ELR_EL1` – exception link register.
#[inline(always)]
pub unsafe fn read_elr() -> u64 {
    let v: u64;
    asm!("mrs {v}, elr_el1", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// Write `ELR_EL1`.
#[inline(always)]
pub unsafe fn write_elr(v: u64) {
    asm!("msr elr_el1, {v}", v = in(reg) v, options(nomem, nostack, preserves_flags));
}

/// Read `SP_EL0`.
#[inline(always)]
pub unsafe fn read_sp() -> u64 {
    let v: u64;
    asm!("mrs {v}, sp_el0", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// Write `SP_EL0`.
#[inline(always)]
pub unsafe fn write_sp(v: u64) {
    asm!("msr sp_el0, {v}", v = in(reg) v, options(nomem, nostack, preserves_flags));
}

/// `TLBI VMALLE1IS` – invalidate entire TLB at EL1.
#[inline(always)]
pub unsafe fn flush_tlb() {
    asm!("tlbi vmalle1is", options(nomem, nostack, preserves_flags));
    isb();
}

/// Switch CPU contexts.
///
/// Preserve the kernel call ABI across the switch. Exception entry saves
/// the full FP/SIMD state independently for asynchronous traps.
#[inline(never)]
pub unsafe fn switch_context(prev: *mut Context, next: *const Context) {
    // The offset layout below matches `Aarch64Context`:
    //   gpr[0..29]  -> 0x00..0xE8
    //   lr (x30)    -> 0xF0
    //   elr         -> 0xF8
    //   spsr        -> 0x100
    //   sp          -> 0x108
    //   fp          -> 0x110
    //   pc          -> 0x118
    //
    // x8 and x9 are used as stable pointer registers and are not part of the
    // callee-saved set restored here. `ret` resumes through the saved link
    // register (x30), set by `set_kernel_context` / `seed_user_context`.
    asm!(
        // Save the outgoing callee-saved registers and stack pointer.
        "mov x10, sp",
        "stp x19, x20, [{p}, #0x98]",
        "stp x21, x22, [{p}, #0xA8]",
        "stp x23, x24, [{p}, #0xB8]",
        "stp x25, x26, [{p}, #0xC8]",
        "stp x27, x28, [{p}, #0xD8]",
        "stp x29, x30, [{p}, #0xE8]",
        "str x10,     [{p}, #0x108]",
        "stp d8,  d9,  [{p}, #{simd}]",
        "stp d10, d11, [{p}, #{simd}+16]",
        "stp d12, d13, [{p}, #{simd}+32]",
        "stp d14, d15, [{p}, #{simd}+48]",
        "mrs x10, fpcr",
        "str x10, [{p}, #{fpcr}]",
        // Restore the incoming callee-saved registers and stack pointer.
        "ldr x10, [{n}, #{fpcr}]",
        "msr fpcr, x10",
        "ldp d8,  d9,  [{n}, #{simd}]",
        "ldp d10, d11, [{n}, #{simd}+16]",
        "ldp d12, d13, [{n}, #{simd}+32]",
        "ldp d14, d15, [{n}, #{simd}+48]",
        "ldr x10,     [{n}, #0x108]",
        "ldp x19, x20, [{n}, #0x98]",
        "ldp x21, x22, [{n}, #0xA8]",
        "ldp x23, x24, [{n}, #0xB8]",
        "ldp x25, x26, [{n}, #0xC8]",
        "ldp x27, x28, [{n}, #0xD8]",
        "ldp x29, x30, [{n}, #0xE8]",
        "mov sp, x10",
        "ret",
        p = in(reg) prev,
        n = in(reg) next,
        simd = const core::mem::offset_of!(Context, simd),
        fpcr = const core::mem::offset_of!(Context, fpcr),
        options(noreturn)
    );
}
