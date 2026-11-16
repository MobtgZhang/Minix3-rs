#![allow(missing_docs)]

//! Ring 3 entry/exit paths for RISC-V (rv64).
//!
//! * `ecall_entry`        – ecall traps into S-mode (see [`super::syscall`]);
//!   saves args, calls `syscall_dispatch`, returns via `sret`.
//! * `ecall_trampoline`   – first entry into a fresh user image: build the
//!   user entry frame on the process kernel stack, then `sret` to U-mode.
//! * `page_fault_entry`   – page-fault / exception handler; saves volatile
//!   regs, calls `page_fault_dispatch`, returns via `sret`.
//! * `irq_entry`          – timer/external interrupt; same volatile-save
//!   discipline so it may interrupt ring 3 safely.

// Re-export ecall_entry so `arch::usermode::ecall_entry` works like x86.
pub use super::syscall::ecall_entry;

extern "C" {
    fn page_fault_dispatch(cr2: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, cs: u64) -> u64;
    #[allow(dead_code)]
    fn keyboard_irq_hook(frame: *const u64);
}

/// ecall_trampoline — first entry into a fresh user image.
///
/// Entered from `context_switch` with SP pointing at a 9-qword user entry
/// frame on the process kernel stack:
///   [sp+0]  sepc  (user PC)
///   [sp+8]  sstatus
///   [sp+16] usp   (user stack pointer)
///   [sp+24] a0    (= 0 for fork, = argc for exec)
///   [sp+32] a1    (= argv_base for exec)
///   [sp+40..72] a2..a5
///
/// We restore sepc/sstatus/sp from the frame, set a0..a5, then `sret` to
/// U-mode at `sepc`.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn ecall_trampoline() {
    core::arch::asm!(
        // Load the user entry frame.
        "ld t0, 0(sp)",     // sepc
        "ld t1, 8(sp)",     // sstatus
        "ld t2, 16(sp)",    // usp (user sp)
        "ld t3, 24(sp)",    // a0
        "ld t4, 32(sp)",    // a1
        "ld t5, 40(sp)",    // a2
        "ld t6, 48(sp)",    // a3
        // a4, a5 not in frame (only a0..a3 used for now)
        // Install user state.
        "csrw sepc, t0",
        "csrw sstatus, t1",
        "mv sp, t2",        // switch to user stack before sret
        "mv a0, t3",
        "mv a1, t4",
        "mv a2, t5",
        "mv a3, t6",
        "mv a4, zero",
        "mv a5, zero",
        // Return to user mode.
        "sret",
        options(noreturn)
    );
}

/// page_fault_entry — exception handler for page faults and other traps.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn page_fault_entry() {
    core::arch::asm!(
        // Save caller-saved regs: t0-t6, a0-a7 (14 regs = 112 bytes).
        "addi sp, sp, -112",
        "sd t0, 0(sp)",
        "sd t1, 8(sp)",
        "sd t2, 16(sp)",
        "sd t3, 24(sp)",
        "sd t4, 32(sp)",
        "sd t5, 40(sp)",
        "sd t6, 48(sp)",
        "sd a0, 56(sp)",
        "sd a1, 64(sp)",
        "sd a2, 72(sp)",
        "sd a3, 80(sp)",
        "sd a4, 88(sp)",
        "sd a5, 96(sp)",
        "sd a6, 104(sp)",
        "sd a7, 112(sp)",
        // stval = faulting address, scause = trap cause.
        "csrr t0, stval",
        "csrr t1, scause",
        "mv a0, t0",        // cr2
        "mv a1, t1",        // err/cause
        "mv a2, sp",        // pointer to saved regs
        "call {pfd}",
        // Restore caller-saved regs (a0 already holds return value).
        "ld t1, 8(sp)",
        "ld t2, 16(sp)",
        "ld t3, 24(sp)",
        "ld t4, 32(sp)",
        "ld t5, 40(sp)",
        "ld t6, 48(sp)",
        "ld a1, 64(sp)",
        "ld a2, 72(sp)",
        "ld a3, 80(sp)",
        "ld a4, 88(sp)",
        "ld a5, 96(sp)",
        "ld a6, 104(sp)",
        "ld a7, 112(sp)",
        "addi sp, sp, 112",
        // sepc already advanced by 4 in ecall_entry; sret re-executes
        // the faulting instruction after fix-up.
        "sret",
        pfd = sym page_fault_dispatch,
        options(noreturn)
    );
}

/// irq_entry — timer/external interrupt.
///
/// Entered from `trap_entry` with `sp` already switched to the kernel
/// stack. Delegates to `timer_irq_hook`; the PLIC claim/complete for
/// external interrupts is handled there once the irq subsystem is wired up.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn irq_entry() {
    core::arch::asm!(
        // Save caller-saved regs: t0-t6, a0-a7.
        "addi sp, sp, -112",
        "sd t0, 0(sp)",
        "sd t1, 8(sp)",
        "sd t2, 16(sp)",
        "sd t3, 24(sp)",
        "sd t4, 32(sp)",
        "sd t5, 40(sp)",
        "sd t6, 48(sp)",
        "sd a0, 56(sp)",
        "sd a1, 64(sp)",
        "sd a2, 72(sp)",
        "sd a3, 80(sp)",
        "sd a4, 88(sp)",
        "sd a5, 96(sp)",
        "sd a6, 104(sp)",
        "sd a7, 112(sp)",
        "mv a0, sp",
        "call {hook}",
        // Restore caller-saved regs (a0 may have been modified by hook).
        "ld t1, 8(sp)",
        "ld t2, 16(sp)",
        "ld t3, 24(sp)",
        "ld t4, 32(sp)",
        "ld t5, 40(sp)",
        "ld t6, 48(sp)",
        "ld a1, 64(sp)",
        "ld a2, 72(sp)",
        "ld a3, 80(sp)",
        "ld a4, 88(sp)",
        "ld a5, 96(sp)",
        "ld a6, 104(sp)",
        "ld a7, 112(sp)",
        "addi sp, sp, 112",
        "sret",
        hook = sym timer_irq_hook,
        options(noreturn)
    );
}

/// trap_entry — single supervisor-mode trap vector.
///
/// Entered on every synchronous exception and interrupt delegated to
/// S-mode (see `riscv64::init`, which programs `stvec`, `medeleg`,
/// `mideleg` and `sie`). Switches `sp` to the kernel stack via `sscratch`
/// (which holds the current kernel sp), then dispatches on `scause`:
///   bit 63 set                  -> irq_entry   (interrupt)
///   scause == 8 (env call from U-mode) -> ecall_entry
///   everything else             -> page_fault_entry
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn trap_entry() {
    core::arch::asm!(
        // Switch to the kernel stack: sscratch holds this hart's kernel sp.
        "csrrw sp, sscratch, sp",
        // Classify the trap from scause.
        "csrr t0, scause",
        "srli t1, t0, 63",
        "andi t1, t1, 1",
        "bnez t1, 1f",                    // bit 63 set: interrupt
        "li t1, 8",
        "beq t0, t1, 2f",                 // scause == 8: ecall from U-mode
        "j page_fault_entry",             // synchronous exception
        "1: j irq_entry",
        "2: j ecall_entry",
        options(noreturn)
    );
}
