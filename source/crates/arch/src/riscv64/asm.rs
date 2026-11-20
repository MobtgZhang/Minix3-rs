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
    // through next's saved return address.  We cannot use `offset(reg)`
    // memory operands in inline asm on RISC-V, so materialise the context
    // pointers into scratch registers first.
    //
    // The pointers are staged into t5 (next) and t6 (prev) — the only
    // registers the save/restore sequences never touch.  Letting the
    // compiler allocate {p}/{n} freely is unsound: it once picked a1 for
    // {n}, so `ld a1,160(a1)` replaced the base pointer with the incoming
    // task's saved a1 (0) before a2..a7 were fetched — a guaranteed load
    // fault.  The explicit clobbers keep the compiler from assigning the
    // inputs to any register consumed by the sequences.
    asm!(
        // --- save outgoing (prev): store every context field directly
        // into *prev (t6). The old sequence stashed the registers in a
        // 240-byte scratch area below sp that was never copied back, and
        // wrote prev.sp = that scratch base — so a preempted task resumed
        // with ra/sp pointing into stack data and its callee-saved
        // registers lost. Field offsets MUST mirror RiscvContext
        // (ra@0, sp@8, gp@16, tp@24, t0-t2@32..48, s0-s11@56..144,
        // a0-a7@152..208) and the restore side below.
        "sd gp, 16(t6)",
        "sd tp, 24(t6)",
        "sd t0, 32(t6)",
        "sd t1, 40(t6)",
        "sd t2, 48(t6)",
        "sd s0, 56(t6)",
        "sd s1, 64(t6)",
        "sd s2, 72(t6)",
        "sd s3, 80(t6)",
        "sd s4, 88(t6)",
        "sd s5, 96(t6)",
        "sd s6, 104(t6)",
        "sd s7, 112(t6)",
        "sd s8, 120(t6)",
        "sd s9, 128(t6)",
        "sd s10, 136(t6)",
        "sd s11, 144(t6)",
        "sd a0, 152(t6)",
        "sd a1, 160(t6)",
        "sd a2, 168(t6)",
        "sd a3, 176(t6)",
        "sd a4, 184(t6)",
        "sd a5, 192(t6)",
        "sd a6, 200(t6)",
        "sd a7, 208(t6)",
        // prev.ra = ra (offset 0): the resumed task `ret`s here.
        "sd ra, 0(t6)",
        // prev.sp = current sp (offset 8): the caller's frame — no stack
        // adjustment is made, so this is exactly the sp the resumed task
        // must continue with.
        "sd sp, 8(t6)",
        // --- restore incoming (next) ---
        "ld ra, 0(t5)",
        "ld sp, 8(t5)",
        "ld gp, 16(t5)",
        "ld tp, 24(t5)",
        "ld t0, 32(t5)",
        "ld t1, 40(t5)",
        "ld t2, 48(t5)",
        "ld s0, 56(t5)",
        "ld s1, 64(t5)",
        "ld s2, 72(t5)",
        "ld s3, 80(t5)",
        "ld s4, 88(t5)",
        "ld s5, 96(t5)",
        "ld s6, 104(t5)",
        "ld s7, 112(t5)",
        "ld s8, 120(t5)",
        "ld s9, 128(t5)",
        "ld s10, 136(t5)",
        "ld s11, 144(t5)",
        "ld a0, 152(t5)",
        "ld a1, 160(t5)",
        "ld a2, 168(t5)",
        "ld a3, 176(t5)",
        "ld a4, 184(t5)",
        "ld a5, 192(t5)",
        "ld a6, 200(t5)",
        "ld a7, 208(t5)",
        "ret",
        // Explicit register binding: t5/t6 are the only registers the
        // sequences above never overwrite.  Free allocation ({n} once
        // landed in a1) made `ld a1,160(a1)` replace the base pointer with
        // the incoming task's saved a1 before a2..a7 were fetched — a
        // guaranteed load fault.  `noreturn` means no state after the asm
        // block matters, so the clobbered registers need no declaration.
        in("t6") prev,
        in("t5") next,
        options(noreturn)
    );
}
