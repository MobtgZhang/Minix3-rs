//! Userland-side syscall wrappers for i386.


use core::arch::asm;

const NOOP_NR: u32 = 0;
const EXIT_NR: u32 = 1;
const GETINFO_NR: u32 = 5;

#[inline(always)]
pub fn noop() -> i32 {
    let ret: i32;
    unsafe {
        asm!(
            "mov eax, {nr}",
            "int 0x80",
            nr = const NOOP_NR,
            lateout("eax") ret,
            options(nostack, preserves_flags)
        );
    }
    ret
}

#[inline(always)]
pub fn exit(status: i32) -> ! {
    unsafe {
        asm!(
            "mov eax, {nr}",
            "mov ebx, {st:e}",
            "int 0x80",
            nr = const EXIT_NR,
            st = in(reg) status as u32,
            options(noreturn)
        );
    }
}

#[inline(always)]
pub fn getticks() -> u64 {
    let lo: u32;
    unsafe {
        asm!(
            "mov eax, {nr}",
            "mov ebx, 1",
            "int 0x80",
            nr = const GETINFO_NR,
            lateout("eax") lo,
            options(nostack, preserves_flags)
        );
    }
    lo as u64
}

/// Uniform syscall entry: call number in eax, args[0] in ebx, args[1..5] in ecx, edx, esi, edi, ebp.
#[inline(always)]
pub unsafe fn syscall(call_nr: u32, args: *const u64) -> i32 {
    let ret: i32;
    asm!(
        "mov eax, {nr:e}",
        "mov ebx, {a:e}",
        "mov ecx, dword ptr [{a} + 8]",
        "mov edx, dword ptr [{a} + 16]",
        "mov esi, dword ptr [{a} + 24]",
        "mov edi, dword ptr [{a} + 32]",
        "mov ebp, dword ptr [{a} + 40]",
        "int 0x80",
        nr = in(reg) call_nr,
        a = in(reg) args,
        lateout("eax") ret,
        options(nostack, preserves_flags)
    );
    ret
}