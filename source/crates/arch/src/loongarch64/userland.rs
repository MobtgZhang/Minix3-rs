//! Userland-side syscall wrappers for LoongArch64.


use core::arch::asm;

const NOOP_NR: u32 = 0;
const EXIT_NR: u32 = 1;
const GETINFO_NR: u32 = 5;

#[inline(always)]
pub fn noop() -> i32 {
    let ret: i32;
    unsafe {
        asm!(
            "li.d $a7, {nr}",
            "syscall 0",
            nr = const NOOP_NR,
            lateout("$a0") ret,
            options(nostack, preserves_flags)
        );
    }
    ret
}

#[inline(always)]
pub fn exit(status: i32) -> ! {
    unsafe {
        asm!(
            "li.d $a7, {nr}",
            "move $a0, {st}",
            "syscall 0",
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
            "li.d $a7, {nr}",
            "li.d $a0, 1",
            "syscall 0",
            nr = const GETINFO_NR,
            lateout("$a0") v,
            options(nostack, preserves_flags)
        );
    }
    v
}

/// Uniform syscall entry: call number in $a7, args[0] in $a0, args[1..5] in $a1..$a5.
#[inline(always)]
pub unsafe fn syscall(call_nr: u32, args: *const u64) -> i32 {
    let ret: i32;
    asm!(
        "move $a7, {nr}",
        "move $a0, {a}",
        "ld.d $a1, $a0, 8",
        "ld.d $a2, $a0, 16",
        "ld.d $a3, $a0, 24",
        "ld.d $a4, $a0, 32",
        "ld.d $a5, $a0, 40",
        "syscall 0",
        nr = in(reg) call_nr as u64,
        a = in(reg) args as u64,
        lateout("$a0") ret,
        options(nostack, preserves_flags)
    );
    ret
}
