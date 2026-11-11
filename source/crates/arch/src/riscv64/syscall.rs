//! RISC-V `ecall` entry point.
//!
//! RISC-V kernel ABI (registers):
//!   a7 (x17) = syscall number
//!   a0..a5   = arguments (up to 6)
//!   a0       = return value
//!
//! `ecall` traps into supervisor mode; `sepc` points at the `ecall`
//! instruction, so this entry advances `sepc` by 4 before `sret` to avoid
//! re-executing it. Dispatch goes to the common kernel dispatcher
//! `syscall_dispatch(call_nr, args) -> i32`.

extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn ecall_entry() {
    core::arch::asm!(
        // Swap user sp with kernel sp: sp = kernel sp, sscratch = user sp.
        "csrrw t0, sscratch, sp",
        "mv sp, t0",
        // Save the six argument registers plus sepc/sstatus/usp on the stack.
        // Layout: [sp+0]=a0 ... [sp+40]=a5, [sp+48]=sepc, [sp+56]=sstatus,
        //         [sp+64]=usp (user sp).
        "addi sp, sp, -72",
        "sd a0, 0(sp)",
        "sd a1, 8(sp)",
        "sd a2, 16(sp)",
        "sd a3, 24(sp)",
        "sd a4, 32(sp)",
        "sd a5, 40(sp)",
        // Advance sepc past `ecall` and save it for fork() to use.
        "csrr t0, sepc",
        "addi t0, t0, 4",
        "sd t0, 48(sp)",
        "csrr t0, sstatus",
        "sd t0, 56(sp)",
        // Save user sp (now in sscratch).
        "csrr t0, sscratch",
        "sd t0, 64(sp)",
        // ECALL ABI: a7 = call number, a0..a5 = arguments.
        "mv a0, a7",
        "mv a1, sp",
        "call {d}",
        // Return value is in a0. Restore sepc/sstatus/usp, then sret.
        "ld t0, 48(sp)",
        "csrw sepc, t0",
        "ld t1, 56(sp)",
        "csrw sstatus, t1",
        "ld t2, 64(sp)",      // user sp
        "addi sp, sp, 72",    // restore kernel sp (discard saved area)
        // Swap back: sp = user sp, sscratch = kernel sp.
        "csrrw t3, sscratch, sp",
        "mv sp, t3",
        "sret",
        d = sym syscall_dispatch,
        options(noreturn)
    );
}

/// Install the ecall vector (stvec). The vector itself is programmed by the
/// trap/init code elsewhere; this entry point is referenced through the
/// `ecall` handler symbol.
pub unsafe fn init() {
    common::info!("syscall: riscv64 ecall entry installed");
}
