//! LoongArch64 inline-assembly primitives.


use core::arch::asm;

use crate::context::Context;

// Interrupt enable is CRMD.IE (CSR 0x0, bit 2).  A raw `csrwr` would
// rewrite the whole register (clobbering PLV and PG/DA), so use `csrxchg`
// which exchanges only the masked bits.  The instruction form is
// `csrxchg rd, rj, csr`: rd carries the new value (and receives the old
// CSR), rj carries the mask.  Both operands must be neither $r0 nor $r1,
// and LLVM may otherwise allocate the constant 0 to the hardwired-zero
// register — so both are pinned to fixed temporaries.
#[inline(always)]
pub unsafe fn enable_irqs() {
    asm!("csrxchg $t0, $t1, 0x0",
         in("$t0") 0x4u64, lateout("$t0") _,
         in("$t1") 0x4u64,
         options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn disable_irqs() {
    asm!("csrxchg $t0, $t1, 0x0",
         in("$t0") 0x0u64, lateout("$t0") _,
         in("$t1") 0x4u64,
         options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn save_and_disable_irqs() -> bool {
    let prev: u64;
    asm!("csrxchg $t0, $t1, 0x0",
         inlateout("$t0") 0u64 => prev,
         in("$t1") 0x4u64,
         options(nostack, preserves_flags));
    (prev & 0x4) != 0
}

#[inline(always)]
pub fn idle() { unsafe { asm!("idle 0", options(nomem, nostack, preserves_flags)) } }

#[inline(always)]
pub unsafe fn read_tcfg() -> u64 {
    // TCFG (0x41): bit0 EN, bit1 PERIODIC, bits[47:2] init value.
    let v: u64;
    asm!("csrrd {v}, 0x41", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn write_tcfg(v: u64) {
    // csrwr writes rd into the CSR *and* rewrites rd with the old CSR
    // value — the register must be declared clobbered, and pinned away
    // from $r0 (csrwr through the zero register degenerates into a read).
    asm!("csrwr $t0, 0x41",
         in("$t0") v,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// Clear the timer interrupt: TICLR (0x44) bit 0.
#[inline(always)]
pub unsafe fn clear_timer_irq() {
    let one = 0x1u64;
    asm!("csrwr $t0, 0x44",
         in("$t0") one,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// Timer down-counter value: TVAL (0x42).
#[inline(always)]
pub unsafe fn read_tval() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x42", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub fn cpufreq() -> u32 { 2_000_000_000 / 2 }

#[inline(always)]
pub unsafe fn write_era(v: u64) {
    asm!("csrwr $t0, 0x6",
         in("$t0") v,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn read_era() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x6", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn write_eentry(addr: u64) {
    asm!("csrwr $t0, 0xc",
         in("$t0") addr,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

// LoongArch uses DMW direct-map windows; there is no traditional page-table
// TLB to flush for kernel mappings.  A `nop` keeps the symbol present for the
// generic API.
#[inline(always)]
pub unsafe fn flush_tlb() {
    asm!("nop", options(nostack, preserves_flags));
}

/// Invalidate the entire TLB (`invtlb` op 0 = clear all entries).
/// The kernel keeps running through the DMW windows, so this is safe at any
// PLV0 point.
#[inline(always)]
pub unsafe fn invtlb_all() {
    asm!("invtlb 0, $r0, $r0", options(nostack, preserves_flags));
}

/// Write the DMW0/DMW1 direct-map window registers (CSR 0x180 / 0x181).
///
/// DMW field layout (LoongArch spec / QEMU cpu-csr.h):
///   bits[3:0]  PLV0..PLV3 access-enable bits
///   bits[5:4]  MAT (0 = SUC, 1 = CC, 2 = WUC)
///   bits[59:0] must leave VSEG at bits[63:60]
#[inline(always)]
pub unsafe fn write_dmw0(val: u64) {
    asm!("csrwr $t0, 0x180",
         in("$t0") val,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn write_dmw1(val: u64) {
    asm!("csrwr $t0, 0x181",
         in("$t0") val,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// Read DMW0/DMW1 (diagnostics).
#[inline(always)]
pub unsafe fn read_dmw0() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x180", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn read_dmw1() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x181", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// PRMD (0x1): PPLV bits[1:0], PIE bit 2.
#[inline(always)]
pub unsafe fn read_prmd() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x1", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// ESTAT (0x5): IS bits[14:0], ECODE bits[21:16], ESUBCODE bits[30:22].
#[inline(always)]
pub unsafe fn read_estat() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x5", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// BADV (0x7): faulting virtual address.
#[inline(always)]
pub unsafe fn read_badv() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x7", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// PGDL (0x19): page-table root for VA[47]=0 (lower half).
#[inline(always)]
pub unsafe fn write_pgdl(pa: u64) {
    asm!("csrwr $t0, 0x19",
         in("$t0") pa,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// PGDH (0x1a): page-table root for VA[47]=1 (upper half).
#[inline(always)]
pub unsafe fn write_pgdh(pa: u64) {
    asm!("csrwr $t0, 0x1a",
         in("$t0") pa,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn read_pgdl() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x19", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// Read PGDH (CSR 0x1a).
#[inline(always)]
pub unsafe fn read_pgdh() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x1a", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// ASID (0x18): writing a new ASID value flushes the whole TLB (QEMU).
#[inline(always)]
pub unsafe fn write_asid(v: u64) {
    asm!("csrwr $t0, 0x18",
         in("$t0") v,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// PWCL (0x1c): PTBASE/PTWIDTH, DIR1, DIR2 walk geometry.
#[inline(always)]
pub unsafe fn write_pwcl(v: u64) {
    asm!("csrwr $t0, 0x1c",
         in("$t0") v,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// PWCH (0x1d): DIR3 walk geometry + HPTW_EN (bit 24).
#[inline(always)]
pub unsafe fn write_pwch(v: u64) {
    asm!("csrwr $t0, 0x1d",
         in("$t0") v,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn read_pwch() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x1d", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// ECFG (0x4): LIE bits[14:0], VS bits[18:16]. Read-modify-write only.
#[inline(always)]
pub unsafe fn read_ecfg() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x4", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn write_ecfg(v: u64) {
    asm!("csrwr $t0, 0x4",
         in("$t0") v,
         lateout("$t0") _,
         options(nostack, preserves_flags));
}

/// CRMD (0x0) read.
#[inline(always)]
pub unsafe fn read_crmd() -> u64 {
    let v: u64;
    asm!("csrrd {v}, 0x0", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// Full register-state context switch.
///
/// Field offsets MUST mirror `LoongArchContext` (ra@0, sp@8, gp@16,
/// tp@24, t0-t8@32..96, s0-s8@104..168, a0-a7@176..232, era@240,
/// prmd@248, esp@256, lr@264) and the restore side below. The outgoing
/// state is saved into *prev; the incoming state is loaded from *next;
/// control resumes at next's saved $ra (`jr $ra`).
///
/// The pointers are staged into $t6 (prev) and $t5 (next) — the two
/// registers whose context slots are reloaded LAST, so the base pointers
/// survive the whole sequence (the same discipline as the RISC-V port,
/// where letting the compiler allocate the pointer registers freely once
/// made `ld a1,160(a1)` replace the base pointer with the incoming
/// task's saved a1). LoongArch has no `gp` register; the gp slot is
/// stored as zero and never restored.
#[inline(never)]
pub unsafe fn switch_context(prev: *mut Context, next: *const Context) {
    asm!(
        // --- save outgoing (prev) into *prev ($t6) ---
        "st.d $ra, $t6, 0",
        "st.d $sp, $t6, 8",
        "st.d $zero, $t6, 16",
        "st.d $tp, $t6, 24",
        "st.d $t0, $t6, 32",
        "st.d $t1, $t6, 40",
        "st.d $t2, $t6, 48",
        "st.d $t3, $t6, 56",
        "st.d $t4, $t6, 64",
        "st.d $t7, $t6, 88",
        "st.d $t8, $t6, 96",
        "st.d $s0, $t6, 104",
        "st.d $s1, $t6, 112",
        "st.d $s2, $t6, 120",
        "st.d $s3, $t6, 128",
        "st.d $s4, $t6, 136",
        "st.d $s5, $t6, 144",
        "st.d $s6, $t6, 152",
        "st.d $s7, $t6, 160",
        "st.d $s8, $t6, 168",
        "st.d $a0, $t6, 176",
        "st.d $a1, $t6, 184",
        "st.d $a2, $t6, 192",
        "st.d $a3, $t6, 200",
        "st.d $a4, $t6, 208",
        "st.d $a5, $t6, 216",
        "st.d $a6, $t6, 224",
        "st.d $a7, $t6, 232",
        // t5/t6 slots: store the staged pointers themselves (scratch
        // values, never relied upon by the resumed task).
        "st.d $t5, $t6, 72",
        "st.d $t6, $t6, 80",
        // lr mirrors ra for generic (AArch64-style) readers.
        "st.d $ra, $t6, 264",
        // --- restore incoming (next) from *next ($t5) ---
        "ld.d $ra, $t5, 0",
        "ld.d $sp, $t5, 8",
        "ld.d $tp, $t5, 24",
        "ld.d $t0, $t5, 32",
        "ld.d $t1, $t5, 40",
        "ld.d $t2, $t5, 48",
        "ld.d $t3, $t5, 56",
        "ld.d $t4, $t5, 64",
        "ld.d $t7, $t5, 88",
        "ld.d $t8, $t5, 96",
        "ld.d $s0, $t5, 104",
        "ld.d $s1, $t5, 112",
        "ld.d $s2, $t5, 120",
        "ld.d $s3, $t5, 128",
        "ld.d $s4, $t5, 136",
        "ld.d $s5, $t5, 144",
        "ld.d $s6, $t5, 152",
        "ld.d $s7, $t5, 160",
        "ld.d $s8, $t5, 168",
        "ld.d $a0, $t5, 176",
        "ld.d $a1, $t5, 184",
        "ld.d $a2, $t5, 192",
        "ld.d $a3, $t5, 200",
        "ld.d $a4, $t5, 208",
        "ld.d $a5, $t5, 216",
        "ld.d $a6, $t5, 224",
        "ld.d $a7, $t5, 232",
        // t6 first, then t5: after t5 is reloaded the base pointer is
        // gone, so these two must be the final loads.
        "ld.d $t6, $t5, 80",
        "ld.d $t5, $t5, 72",
        "jr $ra",
        in("$t6") prev,
        in("$t5") next,
        options(noreturn)
    );
}
