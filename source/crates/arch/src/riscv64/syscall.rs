//! RISC-V `ecall` dispatch.
//!
//! RISC-V kernel ABI (registers):
//!   a7 (x17) = syscall number
//!   a0..a5   = arguments (up to 6)
//!   a0       = return value
//!
//! The ecall path lives in the unified trap handler (`usermode.rs`):
//! `trap_entry` saves the full register set, `trap_dispatch` classifies the
//! trap and — for an ecall from U-mode — calls
//! `syscall_dispatch(call_nr, args)` with the argument slice taken straight
//! from the saved x10..x15 slots. `sepc` is advanced by 4 there so the
//! interrupted instruction is not re-executed on return.

/// Kept for ABI parity with the other architectures; the trap vector itself
/// is programmed by `riscv64::init` (stvec = trap_entry).
pub unsafe fn init() {
    common::info!("syscall: riscv64 ecall handled via unified trap path");
}
