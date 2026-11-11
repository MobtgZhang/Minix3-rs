//! AArch64 `svc` (supervisor call) entry point.
//!
//! AArch64 kernel ABI (registers):
//!   x8  = syscall number
//!   x0..x5 = arguments (up to 6)
//!   x0  = return value
//!
//! `svc #0` traps into EL1; `elr_el1` points at the `svc` instruction, so
//! this entry advances `elr_el1` by 4 before `eret` to avoid re-executing
//! it. Dispatch goes to the common kernel dispatcher
//! `syscall_dispatch(call_nr, args) -> i32`.
//!
//! The stack frame on entry is:
//!   [sp+0]  = x0   [sp+8]  = x1   [sp+16] = x2
//!   [sp+24] = x3   [sp+32] = x4   [sp+40] = x5
//!   [sp+48] = ELR_EL1 (return addr past `svc #0`)
//!   [sp+56] = SP_EL0  (user stack pointer)
//! so that `args[0..5]` are the syscall args and `args[6..7]` are
//! `elr`/`usp` for fork().

extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn svc_entry() {
    core::arch::asm!(
        // Save x0..x5 on the stack in argument order (stack grows down,
        // so store x4,x5 first, then x2,x3, then x0,x1 so that
        // [sp+0]=x0 .. [sp+40]=x5).
        "stp x4, x5, [sp, #-16]!",
        "stp x2, x3, [sp, #-16]!",
        "stp x0, x1, [sp, #-16]!",
        // Save ELR_EL1 and SP_EL0 after the args for fork() to use.
        "mrs x9, elr_el1",
        "str x9, [sp, #48]",
        "mrs x9, sp_el0",
        "str x9, [sp, #56]",
        // SVC ABI: x8 = call number, x0..x5 = arguments (x1 = args pointer).
        "mov x0, x8",
        "mov x1, sp",
        "bl {d}",
        // Return value is in x0. Restore x1..x5 from the frame, keep x0.
        "mov x9, x0",                // save return value
        "ldr x1, [sp, #8]",
        "ldr x2, [sp, #16]",
        "ldr x3, [sp, #24]",
        "ldr x4, [sp, #32]",
        "ldr x5, [sp, #40]",
        "add sp, sp, #64",           // discard x0..x5, elr, usp
        "mov x0, x9",                // x0 = return value
        // Advance ELR_EL1 past `svc #0` so `eret` does not re-execute it.
        "mrs x9, elr_el1",
        "add x9, x9, #4",
        "msr elr_el1, x9",
        "eret",
        d = sym syscall_dispatch,
        options(noreturn)
    );
}

/// Install the SVC #0 vector. The vector table itself is set up by the
/// trap/init code; this entry point is referenced through the `svc` handler
/// symbol.
pub unsafe fn init() {
    common::info!("syscall: aarch64 svc entry installed");
}
