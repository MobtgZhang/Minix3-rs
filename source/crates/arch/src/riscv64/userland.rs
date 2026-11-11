//! Userland-side syscall wrappers for RISC-V (rv64).


use core::arch::asm;

const NOOP_NR: u32 = 0;
const EXIT_NR: u32 = 1;
const GETINFO_NR: u32 = 5;

#[inline(always)]
pub fn noop() -> i32 {
    let ret: i32;
    unsafe {
        asm!(
            "li a7, {nr}",
            "ecall",
            nr = const NOOP_NR,
            lateout("a0") ret,
            options(nostack, preserves_flags)
        );
    }
    ret
}

#[inline(always)]
pub fn exit(status: i32) -> ! {
    unsafe {
        asm!(
            "li a7, {nr}",
            "mv a0, {st}",
            "ecall",
            nr = const EXIT_NR,
            st = in(reg) status as u64,
            options(noreturn)
        );
    }
}

#[inline(always)]
pub fn getticks() -> u64 {
    let v: u64;
    unsafe {
        asm!(
            "li a7, {nr}",
            "li a0, 1",
            "ecall",
            nr = const GETINFO_NR,
            lateout("a0") v,
            options(nostack, preserves_flags)
        );
    }
    v
}

/// Uniform syscall entry: call number in a7, args[0] in a0, args[1..5] in a1..a5.
#[inline(always)]
pub unsafe fn syscall(call_nr: u32, args: *const u64) -> i32 {
    let ret: i32;
    asm!(
        "mv a7, {nr}",
        "mv a0, {a}",
        "ld a1, 8({a})",
        "ld a2, 16({a})",
        "ld a3, 24({a})",
        "ld a4, 32({a})",
        "ld a5, 40({a})",
        "ecall",
        nr = in(reg) call_nr as u64,
        a = in(reg) args as u64,
        lateout("a0") ret,
        options(nostack, preserves_flags)
    );
    ret
}
