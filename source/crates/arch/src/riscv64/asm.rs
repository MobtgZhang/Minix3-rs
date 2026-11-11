//! RISC-V (rv64) inline-assembly primitives.


use core::arch::asm;

use crate::context::Context;

#[inline(always)]
pub unsafe fn enable_irqs() {
    asm!("csrs sstatus, {m}", m = in(reg) 1u64 << 1, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn disable_irqs() {
    asm!("csrc sstatus, {m}", m = in(reg) 1u64 << 1, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn save_and_disable_irqs() -> bool {
    let prev: u64;
    asm!(
        "csrrc {v}, sstatus, {m}",
        v = out(reg) prev,
        m = in(reg) 1u64 << 1,
        options(nostack, preserves_flags)
    );
    (prev & (1 << 1)) != 0
}

#[inline(always)]
pub fn wfi() { unsafe { asm!("wfi", options(nomem, nostack, preserves_flags)) } }
#[inline(always)]
pub fn fence() { unsafe { asm!("fence iorw, iorw", options(nostack, preserves_flags)) } }

#[inline(always)]
pub unsafe fn read_time() -> u64 {
    let v: u64;
    asm!("csrr {v}, time", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn write_stvec(addr: u64) {
    asm!("csrw stvec, {v}", v = in(reg) addr, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn write_sscratch(v: u64) {
    asm!("csrw sscratch, {v}", v = in(reg) v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn read_sepc() -> u64 {
    let v: u64;
    asm!("csrr {v}, sepc", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn write_sepc(v: u64) {
    asm!("csrw sepc, {v}", v = in(reg) v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn flush_tlb() {
    asm!("sfence.vma", options(nostack, preserves_flags));
}

#[inline(never)]
pub unsafe fn switch_context(prev: *mut Context, next: *const Context) {
    // Save the outgoing context into *prev, restore *next, then tail-call
    // through next's saved return address.  We cannot use `offset(reg)` memory
    // operands in inline asm on RISC-V, so materialise the context pointers
    // into scratch registers first.
    asm!(
        // --- save outgoing (prev) ---
        "addi sp, sp, -240",
        "sd ra, 0(sp)",
        "sd sp, 8(sp)",
        "sd gp, 16(sp)",
        "sd tp, 24(sp)",
        "sd t0, 32(sp)",
        "sd t1, 40(sp)",
        "sd t2, 48(sp)",
        "sd s0, 56(sp)",
        "sd s1, 64(sp)",
        "sd s2, 72(sp)",
        "sd s3, 80(sp)",
        "sd s4, 88(sp)",
        "sd s5, 96(sp)",
        "sd s6, 104(sp)",
        "sd s7, 112(sp)",
        "sd s8, 120(sp)",
        "sd s9, 128(sp)",
        "sd s10, 136(sp)",
        "sd s11, 144(sp)",
        "sd a0, 152(sp)",
        "sd a1, 160(sp)",
        "sd a2, 168(sp)",
        "sd a3, 176(sp)",
        "sd a4, 184(sp)",
        "sd a5, 192(sp)",
        "sd a6, 200(sp)",
        "sd a7, 208(sp)",
        // prev_sp = sp (after all stores)
        "addi t3, sp, 0",
        "addi t4, {p}, 0",
        "sd t3, 0(t4)",
        // prev_ra = ra
        "sd ra, 8(t4)",
        // --- restore incoming (next) ---
        "ld ra, 0({n})",
        "ld sp, 8({n})",
        "ld gp, 16({n})",
        "ld tp, 24({n})",
        "ld t0, 32({n})",
        "ld t1, 40({n})",
        "ld t2, 48({n})",
        "ld s0, 56({n})",
        "ld s1, 64({n})",
        "ld s2, 72({n})",
        "ld s3, 80({n})",
        "ld s4, 88({n})",
        "ld s5, 96({n})",
        "ld s6, 104({n})",
        "ld s7, 112({n})",
        "ld s8, 120({n})",
        "ld s9, 128({n})",
        "ld s10, 136({n})",
        "ld s11, 144({n})",
        "ld a0, 152({n})",
        "ld a1, 160({n})",
        "ld a2, 168({n})",
        "ld a3, 176({n})",
        "ld a4, 184({n})",
        "ld a5, 192({n})",
        "ld a6, 200({n})",
        "ld a7, 208({n})",
        "ret",
        p = in(reg) prev,
        n = in(reg) next,
        options(noreturn)
    );
}
