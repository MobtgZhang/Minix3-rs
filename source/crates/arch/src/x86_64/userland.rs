//! Userland-side syscall wrappers for x86_64. The kernel-side entry
//! is in [`super::syscall`]; this file is what `libsys` links against.


use core::arch::asm;

const NOOP_NR: u32 = 0;
const EXIT_NR: u32 = 1;
const GETINFO_NR: u32 = 5;

/// Uniform syscall entry. The first argument is the kernel call number;
/// the second argument points to an array of `u64` arguments laid out in
/// the Minix convention `(dest_ep, msg_ptr, src_ep, ...)`.
#[inline(always)]
pub unsafe fn syscall(call_nr: u32, args: *const u64) -> i32 {
    let ret: i32;
    asm!(
        "mov rax, {nr}",
        "mov rdi, {a}",
        "syscall",
        nr = in(reg) call_nr as u64,
        a = in(reg) args as u64,
        lateout("rax") ret,
        options(nostack, preserves_flags)
    );
    ret
}

/// Invoked by userland processes. Triggers a SYSCALL instruction with
/// RAX=0; the kernel sees it via `super::syscall::syscall_entry`.
#[inline(always)]
pub fn noop() -> i32 {
    let args: [u64; 6] = [0; 6];
    unsafe { syscall(NOOP_NR, args.as_ptr()) }
}

#[inline(always)]
pub fn exit(status: i32) -> ! {
    let args = [status as u64, 0, 0, 0, 0, 0];
    unsafe {
        asm!(
            "mov rax, {nr}",
            "mov rdi, {a}",
            "syscall",
            nr = const EXIT_NR,
            a = in(reg) args.as_ptr() as u64,
            options(noreturn)
        );
    }
}

#[inline(always)]
pub fn getticks() -> u64 {
    let args = [GETINFO_NR as u64, 1, 0, 0, 0, 0];
    let lo: u64;
    let hi: u64;
    unsafe {
        asm!(
            "mov rax, {nr}",
            "mov rdi, {a}",
            "syscall",
            nr = const GETINFO_NR,
            a = in(reg) args.as_ptr() as u64,
            lateout("rax") lo,
            lateout("rdx") hi,
            options(nostack, preserves_flags)
        );
    }
    (hi << 32) | lo
}
