//! Userland-side syscall wrappers for AArch64.


use core::arch::asm;

const NOOP_NR: u32 = 0;
const EXIT_NR: u32 = 1;
const GETINFO_NR: u32 = 5;

#[inline(always)]
pub fn noop() -> i32 {
    let ret: i32;
    unsafe {
        asm!(
            "mov x8, {nr}",
            "svc #0",
            nr = const NOOP_NR,
            lateout("x0") ret,
            options(nostack, preserves_flags)
        );
    }
    ret
}

#[inline(always)]
pub fn exit(status: i32) -> ! {
    unsafe {
        asm!(
            "mov x8, {nr}",
            "mov x0, {st}",
            "svc #0",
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
            "mov x8, {nr}",
            "mov x0, 1",
            "svc #0",
            nr = const GETINFO_NR,
            lateout("x0") v,
            options(nostack, preserves_flags)
        );
    }
    v
}

/// Uniform syscall entry. Args in x0..x5, call number in x8.
#[inline(always)]
pub unsafe fn syscall(call_nr: u32, args: *const u64) -> i32 {
    let ret: i32;
    asm!(
        "mov x8, {nr}",
        "mov x0, {a}",
        "ldr x1, [{a}, #8]",
        "ldr x2, [{a}, #16]",
        "ldr x3, [{a}, #24]",
        "ldr x4, [{a}, #32]",
        "ldr x5, [{a}, #40]",
        "svc #0",
        nr = in(reg) call_nr as u64,
        a = in(reg) args as u64,
        lateout("x0") ret,
        options(nostack, preserves_flags)
    );
    ret
}
