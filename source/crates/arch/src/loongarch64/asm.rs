//! LoongArch64 inline-assembly primitives.


use core::arch::asm;

use crate::context::Context;

// PRMD (0x4) bit 2 = IE (interrupt enable).  LoongArch `csrxchg` atomically
// exchanges a GPR with a CSR; use it to enable/disable interrupts.
#[inline(always)]
pub unsafe fn enable_irqs() {
    asm!("csrwr {m}, 0x4", m = in(reg) 0x4u32, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn disable_irqs() {
    asm!("csrwr {m}, 0x4", m = in(reg) 0x0u32, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn save_and_disable_irqs() -> bool {
    let prev: u32;
    asm!("csrrd {v}, 0x4", v = out(reg) prev, options(nostack, preserves_flags));
    asm!("csrwr {m}, 0x4", m = in(reg) 0x0u32, options(nostack, preserves_flags));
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

// LoongArch uses DMW direct-map windows; there is no traditional page-table
// TLB to flush.  A `nop` keeps the symbol present for the generic API.
#[inline(always)]
pub unsafe fn flush_tlb() {
    asm!("nop", options(nostack, preserves_flags));
}

/// Write the DMW0/DMW1 direct-map window registers (assumed CSR numbers).
#[inline(always)]
pub unsafe fn write_dmw0(val: u64) {
    asm!("csrwr {v}, {csr}", csr = const 0x18, v = in(reg) val, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn write_dmw1(val: u64) {
    asm!("csrwr {v}, {csr}", csr = const 0x19, v = in(reg) val, options(nostack, preserves_flags));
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
