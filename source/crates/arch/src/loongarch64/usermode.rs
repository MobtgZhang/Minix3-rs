#![allow(missing_docs)]

//! Ring 3 entry/exit paths for LoongArch64.
//!
//! * `syscall_entry`   – `syscall` traps into S-mode (see [`super::syscall`]);
//!   saves args, calls `syscall_dispatch`, returns via `ertn`.
//! * `syscall_trampoline` – first entry into a fresh user image: build the
//!   user entry frame on the process kernel stack, then `ertn` to U-mode.
//! * `page_fault_entry` – exception handler; saves volatile regs, calls
//!   `page_fault_dispatch`, returns via `ertn`.
//! * `irq_entry` – interrupt handler; same volatile-save discipline.

// Re-export syscall_entry so `arch::usermode::syscall_entry` works like x86.
pub use super::syscall::syscall_entry;

extern "C" {
    fn page_fault_dispatch(cr2: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, cs: u64) -> u64;
    #[allow(dead_code)]
    fn keyboard_irq_hook(frame: *const u64);
}

/// syscall_trampoline — first entry into a fresh user image.
///
/// Entered from `context_switch` with SP pointing at a 9-qword user entry
/// frame on the process kernel stack:
///   [sp+0]  era   (user PC)
///   [sp+8]  prmd  (processor mode)
///   [sp+16] usp   (user stack pointer)
///   [sp+24] a0    (= 0 for fork, = argc for exec)
///   [sp+32] a1    (= argv_base for exec)
///   [sp+40..72] a2..a5
///
/// We restore era/prmd/sp from the frame, set a0..a5, then `ertn` to U-mode
/// at `era`.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn syscall_trampoline() {
    core::arch::asm!(
        // Load the user entry frame.
        "ld.d $t0, $sp, 0",     // era
        "ld.d $t1, $sp, 8",     // prmd
        "ld.d $t2, $sp, 16",    // usp (user sp)
        "ld.d $t3, $sp, 24",    // a0
        "ld.d $t4, $sp, 32",    // a1
        "ld.d $t5, $sp, 40",    // a2
        "ld.d $t6, $sp, 48",    // a3
        // Install user state.
        "csrwr $t0, 0x6",       // $era = t0 (user PC)
        "csrwr $t1, 0x4",       // $prmd = t1 (user mode)
        "move $sp, $t2",      // switch to user stack
        "move $a0, $t3",
        "move $a1, $t4",
        "move $a2, $t5",
        "move $a3, $t6",
        "ori $a4, $zero, 0",
        "ori $a5, $zero, 0",
        // Return to user mode.
        "ertn",
        options(noreturn)
    );
}

/// page_fault_entry — exception handler.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn page_fault_entry() {
    core::arch::asm!(
        // Save caller-saved regs: t0-t7, a0-a7 (16 regs = 128 bytes).
        "addi.d $sp, $sp, -128",
        "st.d $t0, $sp, 0",
        "st.d $t1, $sp, 8",
        "st.d $t2, $sp, 16",
        "st.d $t3, $sp, 24",
        "st.d $t4, $sp, 32",
        "st.d $t5, $sp, 40",
        "st.d $t6, $sp, 48",
        "st.d $t7, $sp, 56",
        "st.d $a0, $sp, 64",
        "st.d $a1, $sp, 72",
        "st.d $a2, $sp, 80",
        "st.d $a3, $sp, 88",
        "st.d $a4, $sp, 96",
        "st.d $a5, $sp, 104",
        "st.d $a6, $sp, 112",
        "st.d $a7, $sp, 120",
        // Read exception CSRs.
        "csrrd $t0, 0x8",   // $t0 = badvaddr (faulting address)
        "csrrd $t1, 0x9",   // $t1 = ecause (exception cause)
        "move $a0, $t0",
        "move $a1, $t1",
        "move $a2, $sp",
        "bl {pfd}",
        // Restore caller-saved regs (a0 already holds return value).
        "ld.d $t1, $sp, 8",
        "ld.d $t2, $sp, 16",
        "ld.d $t3, $sp, 24",
        "ld.d $t4, $sp, 32",
        "ld.d $t5, $sp, 40",
        "ld.d $t6, $sp, 48",
        "ld.d $t7, $sp, 56",
        "ld.d $a1, $sp, 72",
        "ld.d $a2, $sp, 80",
        "ld.d $a3, $sp, 88",
        "ld.d $a4, $sp, 96",
        "ld.d $a5, $sp, 104",
        "ld.d $a6, $sp, 112",
        "ld.d $a7, $sp, 120",
        "addi.d $sp, $sp, 128",
        "ertn",
        pfd = sym page_fault_dispatch,
        options(noreturn)
    );
}

/// irq_entry — interrupt handler.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn irq_entry() {
    core::arch::asm!(
        // Save caller-saved regs: t0-t7, a0-a7.
        "addi.d $sp, $sp, -128",
        "st.d $t0, $sp, 0",
        "st.d $t1, $sp, 8",
        "st.d $t2, $sp, 16",
        "st.d $t3, $sp, 24",
        "st.d $t4, $sp, 32",
        "st.d $t5, $sp, 40",
        "st.d $t6, $sp, 48",
        "st.d $t7, $sp, 56",
        "st.d $a0, $sp, 64",
        "st.d $a1, $sp, 72",
        "st.d $a2, $sp, 80",
        "st.d $a3, $sp, 88",
        "st.d $a4, $sp, 96",
        "st.d $a5, $sp, 104",
        "st.d $a6, $sp, 112",
        "st.d $a7, $sp, 120",
        "move $a0, $sp",
        "bl {hook}",
        // Restore caller-saved regs.
        "ld.d $t1, $sp, 8",
        "ld.d $t2, $sp, 16",
        "ld.d $t3, $sp, 24",
        "ld.d $t4, $sp, 32",
        "ld.d $t5, $sp, 40",
        "ld.d $t6, $sp, 48",
        "ld.d $t7, $sp, 56",
        "ld.d $a1, $sp, 72",
        "ld.d $a2, $sp, 80",
        "ld.d $a3, $sp, 88",
        "ld.d $a4, $sp, 96",
        "ld.d $a5, $sp, 104",
        "ld.d $a6, $sp, 112",
        "ld.d $a7, $sp, 120",
        "addi.d $sp, $sp, 128",
        "ertn",
        hook = sym timer_irq_hook,
        options(noreturn)
    );
}
