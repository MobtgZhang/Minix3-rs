#![allow(missing_docs)]

//! Ring 3 entry/exit paths for AArch64.
//!
//! * `svc_entry`        – SVC #0 traps into EL1 (see [`super::syscall`]);
//!   saves args, calls `syscall_dispatch`, returns via `eret`.
//! * `svc_trampoline`   – first entry into a fresh user image: build the
//!   user entry frame on the process kernel stack, then `eret` to EL0.
//! * `page_fault_entry` – data abort; saves volatile regs, calls
//!   `page_fault_dispatch`, returns via `eret`.
//! * `irq0_entry`/`irq1_entry` – timer/keyboard; same volatile-save
//!   discipline as x86 so they may interrupt ring 3 safely.

// Re-export svc_entry so `arch::usermode::svc_entry` works like x86.
pub use super::syscall::svc_entry;

extern "C" {
    fn page_fault_dispatch(cr2: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, cs: u64) -> u64;
    fn keyboard_irq_hook(frame: *const u64);
}

/// svc_trampoline — first entry into a fresh user image.
///
/// Entered from `context_switch` with SP pointing at a 5-qword user entry
/// frame on the process kernel stack:
///   [sp+0]  elr   (user PC)
///   [sp+8]  spsr  (0x400 = EL0t)
///   [sp+16] usp   (user SP / SP_EL0)
///   [sp+24] argc  → x0
///   [sp+32] argv  → x1
///
/// We restore ELR_EL1/SPSR_EL1/SP_EL0 from the frame, zero scratch regs,
/// pass argc/argv in x0/x1, then `eret` to EL0.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn svc_trampoline() {
    core::arch::asm!(
        // Load the user entry frame.
        "ldr x0, [sp, #0]",    // elr
        "ldr x1, [sp, #8]",    // spsr
        "ldr x2, [sp, #16]",   // usp
        "ldr x3, [sp, #24]",   // argc
        "ldr x4, [sp, #32]",   // argv
        // Install user state.
        "msr elr_el1, x0",
        "msr spsr_el1, x1",
        "msr sp_el0, x2",
        // x0 = argc, x1 = argv — the user _start convention. They were
        // loaded into x3/x4 above (x0/x1 held elr/spsr); move them back.
        "mov x0, x3",
        "mov x1, x4",
        "mov x3, xzr",
        "mov x4, xzr",
        // Zero the remaining scratch/caller-saved regs.
        "mov x2, xzr",
        "mov x5, xzr",
        "mov x6, xzr",
        "mov x7, xzr",
        "mov x8, xzr",
        "mov x9, xzr",
        "mov x10, xzr",
        "mov x11, xzr",
        "mov x12, xzr",
        "mov x13, xzr",
        "mov x14, xzr",
        "mov x15, xzr",
        "mov x16, xzr",
        "mov x17, xzr",
        "mov x18, xzr",
        // Return to user mode at EL0.
        "eret",
        options(noreturn)
    );
}

/// page_fault_entry — data abort handler.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn page_fault_entry() {
    core::arch::asm!(
        // Save volatile registers x0-x18.
        "stp x0, x1, [sp, #-16]!",
        "stp x2, x3, [sp, #-16]!",
        "stp x4, x5, [sp, #-16]!",
        "stp x6, x7, [sp, #-16]!",
        "stp x8, x9, [sp, #-16]!",
        "stp x10, x11, [sp, #-16]!",
        "stp x12, x13, [sp, #-16]!",
        "stp x14, x15, [sp, #-16]!",
        "stp x16, x17, [sp, #-16]!",
        "str x18, [sp, #-16]!",
        // FAR_EL1 = faulting address, ESR_EL1 = exception syndrome.
        "mrs x0, far_el1",
        "mrs x1, esr_el1",
        "mov x2, sp",           // pointer to saved regs
        "bl {pfd}",
        // Restore volatile registers.
        "ldr x18, [sp], #16",
        "ldp x16, x17, [sp], #16",
        "ldp x14, x15, [sp], #16",
        "ldp x12, x13, [sp], #16",
        "ldp x10, x11, [sp], #16",
        "ldp x8, x9, [sp], #16",
        "ldp x6, x7, [sp], #16",
        "ldp x4, x5, [sp], #16",
        "ldp x2, x3, [sp], #16",
        "ldp x0, x1, [sp], #16",
        // ELR_EL1 already advanced by hardware for synchronous exceptions;
        // eret re-executes the faulting instruction after fix-up.
        "eret",
        pfd = sym page_fault_dispatch,
        options(noreturn)
    );
}

/// irq0_entry — timer interrupt (IRQ0, vector 32).
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn irq0_entry() {
    core::arch::asm!(
        "stp x0, x1, [sp, #-16]!",
        "stp x2, x3, [sp, #-16]!",
        "stp x4, x5, [sp, #-16]!",
        "stp x6, x7, [sp, #-16]!",
        "stp x8, x9, [sp, #-16]!",
        "stp x10, x11, [sp, #-16]!",
        "stp x12, x13, [sp, #-16]!",
        "stp x14, x15, [sp, #-16]!",
        "stp x16, x17, [sp, #-16]!",
        "str x18, [sp, #-16]!",
        "mov x0, sp",
        "bl {hook}",
        "ldr x18, [sp], #16",
        "ldp x16, x17, [sp], #16",
        "ldp x14, x15, [sp], #16",
        "ldp x12, x13, [sp], #16",
        "ldp x10, x11, [sp], #16",
        "ldp x8, x9, [sp], #16",
        "ldp x6, x7, [sp], #16",
        "ldp x4, x5, [sp], #16",
        "ldp x2, x3, [sp], #16",
        "ldp x0, x1, [sp], #16",
        "eret",
        hook = sym timer_irq_hook,
        options(noreturn)
    );
}

/// irq1_entry — keyboard interrupt (IRQ1, vector 33).
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn irq1_entry() {
    core::arch::asm!(
        "stp x0, x1, [sp, #-16]!",
        "stp x2, x3, [sp, #-16]!",
        "stp x4, x5, [sp, #-16]!",
        "stp x6, x7, [sp, #-16]!",
        "stp x8, x9, [sp, #-16]!",
        "stp x10, x11, [sp, #-16]!",
        "stp x12, x13, [sp, #-16]!",
        "stp x14, x15, [sp, #-16]!",
        "stp x16, x17, [sp, #-16]!",
        "str x18, [sp, #-16]!",
        "mov x0, sp",
        "bl {hook}",
        "ldr x18, [sp], #16",
        "ldp x16, x17, [sp], #16",
        "ldp x14, x15, [sp], #16",
        "ldp x12, x13, [sp], #16",
        "ldp x10, x11, [sp], #16",
        "ldp x8, x9, [sp], #16",
        "ldp x6, x7, [sp], #16",
        "ldp x4, x5, [sp], #16",
        "ldp x2, x3, [sp], #16",
        "ldp x0, x1, [sp], #16",
        "eret",
        hook = sym keyboard_irq_hook,
        options(noreturn)
    );
}
