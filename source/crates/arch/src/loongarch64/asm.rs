//! LoongArch64 inline-assembly primitives.


use core::arch::asm;

use crate::context::Context;

#[inline(always)]
pub unsafe fn enable_irqs() {
    asm!("csrxchg r0, {csr}, {m}", csr = const 0x4, m = in(reg) 0x4u32, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn disable_irqs() {
    asm!("csrxchg {m}, {csr}, r0", csr = const 0x4, m = in(reg) 0x4u32, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn save_and_disable_irqs() -> bool {
    let prev: u32;
    asm!(
        "csrxchg {v}, {csr}, {m}",
        v = out(reg) prev,
        csr = const 0x4,
        m = in(reg) 0x4u32,
        options(nostack, preserves_flags)
    );
    (prev & 0x4) == 0
}

#[inline(always)]
pub fn idle() { unsafe { asm!("idle 0", options(nomem, nostack, preserves_flags)) } }

#[inline(always)]
pub unsafe fn read_tcfg() -> u64 {
    let v: u32;
    asm!("csrrd {v}, 0x1", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v as u64
}

#[inline(always)]
pub fn cpufreq() -> u32 { 2_000_000_000 / 2 }

#[inline(always)]
pub unsafe fn write_ecfg(v: u32) {
    asm!("csrwr {v}, 0x4", v = in(reg) v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn write_era(v: u64) {
    asm!("csrwr {v}, 0x6", v = in(reg) v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn read_era() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x6", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn write_eentry(addr: u64) {
    asm!("csrwr {v}, 0xc", v = in(reg) addr, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn flush_tlb() {
    asm!("invtlb 0, r0, r0", options(nostack, preserves_flags));
}

#[inline(never)]
pub unsafe fn switch_context(prev: *mut Context, next: *const Context) {
    asm!(
        "addi.d $sp, $sp, -8",
        "st.d $ra, $sp, 0",
        "st.d $sp, $sp, 8",
        "st.d $fp, $sp, 16",
        "st.d $tp, $sp, 24",
        "st.d $a0, {p}, 0",
        "st.d $a1, {p}, 8",
        "st.d $sp, {p}, 16",
        "st.d $ra, {p}, 24",
        "ld.d $a0, {n}, 0",
        "ld.d $a1, {n}, 8",
        "ld.d $sp, {n}, 16",
        "ld.d $ra, {n}, 24",
        "addi.d $sp, $sp, 8",
        "jr $ra",
        p = in(reg) prev,
        n = in(reg) next,
        options(noreturn)
    );
}
