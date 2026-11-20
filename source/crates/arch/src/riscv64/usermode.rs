#![allow(missing_docs)]

//! Ring 3 entry/exit paths for RISC-V (rv64).
//!
//! * `trap_entry`        – the single stvec vector: swaps to the kernel
//!   stack, saves all integer registers into an aligned trap frame,
//!   calls `trap_dispatch`, then restores
//!   and `sret`s. Full save is mandatory: interrupts and syscalls are
//!   transparent to user code, and the ulib syscall stub declares no
//!   clobbers — the kernel must behave like Linux and preserve every
//!   register except a0 (the return value).
//! * `trap_dispatch`     – Rust classifier/handler (ecall / interrupt /
//!   synchronous exception) reading scause and sstatus from the frame.
//! * `trap_resume_entry` – return to user mode after a trap, fork or exec.
//!
//! sscratch holds the kernel stack top in U-mode and zero in S-mode, so a
//! nested kernel trap extends the current stack instead of overwriting it.

extern "C" {
    fn page_fault_dispatch(cr2: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, cs: u64) -> u64;
    fn portable_user_syscall(number: u64, args: *const u64, frame: *const u64) -> i64;
    fn illegal_exception_dispatch(pc: u64, cause: u64, from_user: bool) -> u64;
}

/// Size of the fixed trap frame: slots for x1..x31 at offset 8*i (x0 is the
/// constant zero register and is never saved), plus extra slots for sepc,
/// sstatus and scause. The interrupted sp lives in x2's slot (offset 16).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct TrapFrame {
    regs: [u64; 32],
    sepc: u64,
    sstatus: u64,
    scause: u64,
    fcsr: u64,
    fp: [u64; 32],
}

impl TrapFrame {
    unsafe fn push(self, top: usize) -> u64 {
        let dst = (top - core::mem::size_of::<Self>()) as *mut Self;
        unsafe { dst.write(self) };
        dst as u64
    }
}

pub(super) unsafe fn user_frame(top: usize, entry: u64, stack: u64, argc: u64, argv: u64) -> u64 {
    let mut regs = [0; 32];
    regs[2] = stack;
    regs[tf::A0] = argc;
    regs[tf::A1] = argv;
    let frame = TrapFrame {
        regs, sepc: entry, sstatus: (1 << 18) | (3 << 13) | (1 << 5), scause: 0,
        fcsr: 0, fp: [0; 32],
    };
    unsafe { frame.push(top) }
}

pub unsafe fn fork_frame(top: usize, frame: *const u64) -> u64 {
    let mut child = unsafe { frame.cast::<TrapFrame>().read() };
    child.regs[tf::A0] = 0;
    unsafe { child.push(top) }
}

/// Trap-frame slot indices (byte offset = slot * 8).
mod tf {
    /// x10 — syscall return / preserved user a0.
    pub const A0: usize = 10;
    pub const A1: usize = 11;
    /// x17 — ecall number (a7).
    pub const A7: usize = 17;
    /// sepc (slots 0..32 hold x1..x31).
    pub const SEPC: usize = 32;
    /// sstatus as of trap entry (SPP = interrupted privilege).
    pub const SSTATUS: usize = 33;
    /// scause as of trap entry.
    pub const SCAUSE: usize = core::mem::offset_of!(super::TrapFrame, scause) / 8;
}

/// trap_dispatch — Rust trap classifier/handler.
///
/// Called from `trap_entry` with a0 = frame base. Returns the value that
/// becomes the interrupted context's a0: the syscall return for ecall, or
/// the preserved user a0 for everything else.
#[no_mangle]
pub unsafe extern "C" fn trap_dispatch(frame: *mut u64) -> u64 {
    let scause = *frame.add(tf::SCAUSE);
    let sstatus = *frame.add(tf::SSTATUS);
    let is_interrupt = (scause >> 63) != 0;
    let cause = scause & !(1u64 << 63);
    // sstatus.SPP (bit 8): 1 = interrupted in S-mode, 0 = U-mode.
    let from_user = (sstatus & (1 << 8)) == 0;

    if is_interrupt {
        // Supervisor timer interrupt = cause 5 (bit 63 was set). The SBI
        // alarm is one-shot: re-arm FIRST so the tick stream survives even
        // if the hook below switches tasks.
        if cause == 5 {
            super::timer::rearm();
        }
        // Encode the interrupted privilege the way the x86 hook expects
        // (RPL 3 = user, 0 = kernel).
        let cs: u64 = if from_user { 3 } else { 0 };
        timer_irq_hook(frame, cs);
        *frame.add(tf::A0) // preserve user a0
    } else if cause == 8 && from_user {
        // ecall from U-mode: a7 = call number, a0..a5 at slots 10..15
        // (the kernel's syscall_dispatch reads args[i] = frame[10 + i]).
        let nr = *frame.add(tf::A7);
        // Advance sepc past the `ecall` — a forked child inherits this PC.
        *frame.add(tf::SEPC) += 4;
        portable_user_syscall(nr, frame.add(tf::A0), frame) as u64
    } else if cause == 0xc || cause == 0xd || cause == 0xf {
        // Page faults: the shared dispatcher resolves (COW, demand-zero)
        // or kills the offending slot.
        let stval: u64;
        core::arch::asm!(
            "csrr {v}, stval",
            v = out(reg) stval,
            options(nomem, nostack, preserves_flags)
        );
        page_fault_dispatch(stval, cause);
        *frame.add(tf::A0)
    } else {
        // Any other synchronous exception (illegal instruction,
        // misaligned/access faults, breakpoints...): retrying the
        // faulting instruction would loop forever, so the dispatcher
        // kills the process (user mode) or panics (kernel mode).
        let sepc: u64;
        core::arch::asm!(
            "csrr {v}, sepc",
            v = out(reg) sepc,
            options(nomem, nostack, preserves_flags)
        );
        illegal_exception_dispatch(sepc, cause, from_user);
        // Diverges (kill_current loops the scheduler; kernel mode panics).
        unreachable!()
    }
}

// trap_entry — single supervisor-mode trap vector.
//
// Frame layout:
//   offset 8*i   : x_i for i in 1..=31  (x0 is the constant zero)
//   offset 16    : interrupted sp (x2's slot; read from sscratch)
//   offset 80    : x10 — a0 (becomes the syscall return)
//   offset 136   : x17 — a7 (ecall number)
//   offset 256   : sepc
//   offset 264   : sstatus at trap entry
//
// This must be raw assembly placed in its own 4-byte-aligned section: stvec
// reads the handler address with its low two bits as the MODE field, and a
// 2-byte-aligned address (0b10) is a *reserved* MODE value that QEMU
// silently drops — the write never takes effect and traps keep going to
// whatever handler the firmware left behind. `.p2align 2` guarantees
// MODE = 0b00 (direct mode).
//
// Register discipline: the swap and every store before the full save use
// NO general register (sp-relative stores only), so every user register is
// saved before any of them is clobbered. x5 (t0) is the first scratch used
// AFTER its slot is written.
core::arch::global_asm!(
    r#".text
    .p2align 2
    .globl trap_entry
    .type trap_entry, @function
trap_entry:
    csrrw sp, sscratch, sp
    bnez sp, 1f
    csrrw sp, sscratch, sp
    addi sp, sp, -{frame_size}
    sd x5, 40(sp)
    addi x5, sp, {frame_size}
    j 2f
1:
    addi sp, sp, -{frame_size}
    sd x5, 40(sp)
    csrrw x5, sscratch, zero
2:
    sd x5, 16(sp)
    sd zero, 0(sp)
    .irp i, 1,3,4,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sd x\i, \i*8(sp)
    .endr
    csrr x5, sepc
    sd x5, {sepc}(sp)
    csrr x5, sstatus
    sd x5, {sstatus}(sp)
    csrr x5, scause
    sd x5, {scause}(sp)
    frcsr x5
    sd x5, {fcsr}(sp)
    .irp i, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    fsd f\i, {fp}+8*\i(sp)
    .endr
    mv a0, sp
    call trap_dispatch
    sd a0, 80(sp)
    .size trap_entry, . - trap_entry

    .globl trap_resume_entry
    .type trap_resume_entry, @function
trap_resume_entry:
    // Forked-child resume: context_switch restored sp to the child's trap
    // frame base; run the same epilogue to unmarshal it and sret.
    .irp i, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    fld f\i, {fp}+8*\i(sp)
    .endr
    ld x5, {fcsr}(sp)
    fscsr x5
    ld x5, {sepc}(sp)
    csrw sepc, x5
    ld x5, {sstatus}(sp)
    csrw sstatus, x5
    andi x5, x5, 256
    bnez x5, 3f
    addi x5, sp, {frame_size}
    csrw sscratch, x5
3:
    .irp i, 1,3,4,5,6,7,8,9,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ld x\i, \i*8(sp)
    .endr
    ld x10, 80(sp)
    ld x2, 16(sp)
    sret
    .size trap_resume_entry, . - trap_resume_entry
"#,
    frame_size = const core::mem::size_of::<TrapFrame>(),
    sepc = const core::mem::offset_of!(TrapFrame, sepc),
    sstatus = const core::mem::offset_of!(TrapFrame, sstatus),
    scause = const core::mem::offset_of!(TrapFrame, scause),
    fcsr = const core::mem::offset_of!(TrapFrame, fcsr),
    fp = const core::mem::offset_of!(TrapFrame, fp),
);

extern "C" {
    /// 4-byte-aligned supervisor trap entry, defined in the `global_asm!`
    /// block above. Take its address to program `stvec`.
    pub fn trap_entry();

    /// Resume path for a forked child: unmarshals the child's trap frame
    /// (seeded by `usys::syscall_fork`) and `sret`s to U-mode.
    pub fn trap_resume_entry();
}
