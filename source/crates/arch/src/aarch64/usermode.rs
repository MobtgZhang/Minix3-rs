#![allow(missing_docs)]

//! Ring 3 entry/exit paths for AArch64.
//!
//! * `aarch64_vector_table` – the EL1 exception vector table installed in
//!   `VBAR_EL1`. Before this table existed every SVC, IRQ and abort fell
//!   through to the (U)EFI firmware handler, which simply spun: the timer
//!   never ticked and the scheduler starved inside `wfi`.
//!   - Synchronous (0x200/0x400): `svc` → [`super::syscall::svc_entry`];
//!     data/instruction aborts → `page_fault_entry`; anything else →
//!     `aarch64_sync_panic`.
//!   - IRQ (0x280/0x480): save volatile state, then
//!     [`aarch64_irq_dispatch`] acknowledges the GIC line, re-arms the
//!     one-shot CNTP alarm and runs the tick/preemption hook.
//!   - FIQ: silently ignored (`eret` straight back).
//!   - SError / unexpected vectors: report the syndrome and hang.
//! * `trap_resume` – shared return path for syscalls, fork and exec.
//! * `page_fault_entry` – data/instruction abort; saves volatile regs,
//!   calls `page_fault_dispatch`, returns via `eret` (fix-up re-executes
//!   the faulting instruction).
//!
//! Context-switch discipline: the IRQ stub saves x0-x18, x30 and
//! ELR_EL1/SPSR_EL1/SP_EL0. `timer_irq_hook` may switch processes, and a
//! switch runs `svc_entry`/`trap_resume`, which clobber those system
//! registers; they must be intact when this frame eventually resumes.

use super::syscall::svc_entry;

extern "C" {
    fn page_fault_dispatch(cr2: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, cs: u64) -> u64;
}

// Defined by the `global_asm!` vector table below.
extern "C" {
    static aarch64_vector_table: u8;
}

/// Base address of the EL1 exception vector table (for `VBAR_EL1`).
pub fn vector_table() -> u64 {
    unsafe { &aarch64_vector_table as *const u8 as u64 }
}

macro_rules! save_fp_state {
    () => {
        r#"
        sub sp, sp, #528
        mrs x9, fpcr
        mrs x10, fpsr
        stp x9, x10, [sp]
        .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        str q\reg, [sp, #16+16*\reg]
        .endr
        "#
    };
}

macro_rules! restore_fp_state {
    () => {
        r#"
        ldp x9, x10, [sp]
        msr fpcr, x9
        msr fpsr, x10
        .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        ldr q\reg, [sp, #16+16*\reg]
        .endr
        add sp, sp, #528
        "#
    };
}

core::arch::global_asm!(
    // AArch64 EL1 exception vector table: 16 vectors x 0x80 bytes each,
    // 2048-byte aligned (VBAR_EL1 bits [10:0] are RES0). Each vector
    // begins with a branch; the rest of the 0x80-byte slot is unused.
    // NOTE: AArch64 requires each of the 16 vector slots to be exactly
    // 0x80 bytes (VBAR_EL1[10:0] RES0). Without padding the slots pack
    // back-to-back and the CPU reads garbage code from VBAR+0x80*k for
    // every exception class above slot 0 — e.g. an EL0 SVC lands inside
    // unrelated functions, silently looping the CPU forever.
    ".balign 2048",
    ".global aarch64_vector_table",
    "aarch64_vector_table:",
    // 0x000: Synchronous, current EL, SP_EL0 — cannot occur at EL1.
    "b 20f",
    ".balign 128",
    // 0x080: IRQ, current EL, SP_EL0 — cannot occur at EL1.
    "b 23f",
    ".balign 128",
    // 0x100: FIQ, current EL, SP_EL0 — cannot occur at EL1.
    "b 22f",
    ".balign 128",
    // 0x180: SError, current EL, SP_EL0.
    "b 20f",
    ".balign 128",
    // 0x200: Synchronous, current EL (kernel on SP_EL1).
    "b 21f",
    ".balign 128",
    // 0x280: IRQ, current EL (kernel).
    "b 23f",
    ".balign 128",
    // 0x300: FIQ, current EL.
    "b 22f",
    ".balign 128",
    // 0x380: SError, current EL.
    "b 20f",
    ".balign 128",
    // 0x400: Synchronous, lower EL A64 — user SVCs and user aborts.
    "b 21f",
    ".balign 128",
    // 0x480: IRQ, lower EL A64 — user preemption.
    "b 29f",
    ".balign 128",
    // 0x500: FIQ, lower EL A64.
    "b 22f",
    ".balign 128",
    // 0x580: SError, lower EL A64.
    "b 20f",
    ".balign 128",
    // 0x600..0x780: lower EL AArch32 — unsupported.
    "b 20f",
    ".balign 128",
    "b 23f",
    ".balign 128",
    "b 22f",
    ".balign 128",
    "b 20f",
    ".balign 128",

    // --- 20: unhandled synchronous exception / SError: report and hang ---
    "20:",
    "   msr daifset, #0xf",       // direct vector-table entries arrive with
                                  // the caller's mask state; report+hang
                                  // must never be interruptible
    "   mrs x0, esr_el1",
    "   mrs x1, far_el1",
    "   mrs x2, elr_el1",
    "   b {syncpanic}",

    // --- 22: FIQ — silently ignore (eret straight back) ---
    "22:",
    "   eret",

    // --- 21: synchronous classifier (shared by EL0 and EL1 origins) ---
    // Only x16/x17 are touched, and they are pushed first so that both
    // exit paths restore the interrupted values. (The push itself is
    // safe even on a corrupt SP: it lands inside the identity-mapped
    // RAM range, so it cannot fault before the sanity check below.)
    "21:",
    // Mask interrupts for the entire save/classify sequence below. An
    // IRQ hitting here would preempt with x30 still holding the
    // interrupted context's (often user-mode) value; the switch-back
    // `ret` would then resume INSIDE this stub at that user address —
    // executing user code at EL1 with mixed register state. The
    // dispatch bodies (svc_entry, page_fault_entry) unmask once their
    // frames are fully built.
    "   msr daifset, #0xf",
    "   stp x16, x17, [sp, #-16]!",
    "   mov x16, sp",
    "   lsr x17, x16, #32",
    "   cbnz x17, 28f",            // SP outside low 4 GiB: broken
    "   lsr x17, x16, #30",
    "   cbz x17, 28f",             // SP below 0x40000000: broken
    // Kernel stacks live at or above the end of EMERG_STACK: the 4 KiB
    // emergency stack itself is the first `.bss` object (the reporters
    // switch to its top explicitly), the boot/idle stacks and the kernel
    // heap (which holds every process kernel stack) sit far above it in
    // `.bss`. An SP below EMERG_STACK's end but inside the identity map
    // is inside the kernel image — pushes there would smash code and
    // constants (and let a tick dispatch on the emergency stack), so
    // route to the emergency reporter instead.
    "   adrp x17, EMERG_STACK",
    "   add x17, x17, :lo12:EMERG_STACK",
    "   add x17, x17, #0x1000",
    "   cmp x16, x17",
    "   b.lo 28f",
    "   mrs x16, esr_el1",
    "   lsr x17, x16, #26",        // EC = ESR[31:26]
    "   cmp x17, #0x15",           // SVC from AArch64
    "   b.eq 24f",
    "   cmp x17, #0x24",           // data abort, lower EL (user)
    "   b.eq 25f",
    "   cmp x17, #0x25",           // data abort, current EL (kernel)
    "   b.eq 25f",
    "   cmp x17, #0x20",           // instruction abort, lower EL
    "   b.eq 25f",
    "   cmp x17, #0x21",           // instruction abort, current EL
    "   b.eq 25f",
    "   cmp x17, #0x22",           // PC alignment fault
    "   b.eq 25f",
    "   ldp x16, x17, [sp], #16",
    "   b 20b",                    // unknown: report and hang
    "24:",                         // SVC: restore and enter svc_entry
    "   msr daifset, #0xf",       // kernel work runs masked; svc_entry
                                  // unmasks when its frame is complete
    "   ldp x16, x17, [sp], #16",
    "   b {svc}",
    "25:",                         // data/instruction abort
    "   msr daifset, #0xf",
    "   ldp x16, x17, [sp], #16",
    "   b {pfe}",

    // --- 28: broken-SP emergency: report the syndrome on a private ---
    // --- stack and hang (the process kernel stack is unusable).    ---
    "28:",
    "   ldp x16, x17, [sp], #16",  // undo the classifier push
    "   mov x3, sp",               // the broken SP itself
    "   adrp x4, EMERG_STACK",
    "   add x4, x4, :lo12:EMERG_STACK",
    "   add x4, x4, #4096",
    "   mov sp, x4",
    "   mrs x0, esr_el1",
    "   mrs x1, far_el1",
    "   mrs x2, elr_el1",
    "   bl {kabort}",

    // --- 23: IRQ from CURRENT EL (kernel origin; 0x280/0x080/0x680) ---
    "23:",
    // Mask until the frame is fully built (same x30-resume hazard as
    // the classifier above).
    "   msr daifset, #0xf",
    "   stp x0, x1, [sp, #-16]!",
    "   stp x2, x3, [sp, #-16]!",
    "   stp x4, x5, [sp, #-16]!",
    "   stp x6, x7, [sp, #-16]!",
    "   stp x8, x9, [sp, #-16]!",
    "   stp x10, x11, [sp, #-16]!",
    "   stp x12, x13, [sp, #-16]!",
    "   stp x14, x15, [sp, #-16]!",
    "   stp x16, x17, [sp, #-16]!",
    "   str x18, [sp, #-16]!",
    "   str x30, [sp, #-16]!",
    // Sanity-check SP (x0/x1 already saved): kernel stacks live in the
    // identity-mapped RAM range [0x40000000, 0x80000000).
    "   mov x0, sp",
    "   lsr x1, x0, #32",
    "   cbnz x1, 26f",
    "   lsr x1, x0, #30",
    "   cbz x1, 26f",
    // Kernel stacks must live at or above the end of EMERG_STACK (the
    // first `.bss` object, 4 KiB). Anything lower is inside the kernel
    // image (text/rodata/emergency stack) — report it instead of
    // silently corrupting code with stack pushes or dispatching a tick
    // on the emergency stack.
    "   adrp x1, EMERG_STACK",
    "   add x1, x1, :lo12:EMERG_STACK",
    "   add x1, x1, #0x1000",
    "   cmp x0, x1",
    "   b.lo 26f",
    // The dispatch below may context-switch away (timer preemption), and
    // a switch can run trap_resume, which clobbers these three
    // system registers; they must be intact when this frame finally
    // resumes and erets.
    "   mrs x0, elr_el1",
    "   mrs x1, spsr_el1",
    "   mrs x2, sp_el0",
    "   stp x0, x1, [sp, #-16]!",
    // 16-byte slot for sp_el0: a single-qword push here would leave SP
    // misaligned by 8 for the whole dispatch below, and the q-register
    // stores in the font rasterizer (GPU console log sink) alignment-
    // fault on that. [sp+8] is padding.
    "   str x2, [sp, #-16]!",
    "   mov x0, sp",               // frame pointer for the hook
    save_fp_state!(),
    "   mov x1, #0",               // fake cs: 0 = kernel origin. The old
                                   // SPSR.M[2] test was inverted: EL0t
                                   // has M=0b0000 (bit2=0) and EL1h has
                                   // M=0b0101 (bit2=1), so user ticks
                                   // classified as kernel (never
                                   // preempted) while kernel ticks
                                   // classified as user (preempted on
                                   // every tick, cascading through the
                                   // scheduler mid-dispatch).
    // The dispatch is entered MASKED. The GIC line that fired has not
    // been acknowledged yet (irq_ack runs inside the dispatch), and on
    // AArch64 an unacknowledged level interrupt re-fires at the very next
    // instruction boundary once unmasked: the same line would be retaken
    // AT the `bl` below, before the dispatch ever runs, and this stub
    // would nest on its own 0xd0-byte frame until the EMERG floor —
    // exactly the stranded-frame ladder that shattered the heap.
    // aarch64_irq_dispatch unmasks right after irq_ack, so blocking paths
    // (sys_read console wait, schedule inside the hook) still keep the
    // tick alive, and a nested tick re-enters HERE with cs=0 — it never
    // preempts, so nesting is bounded and the frames above stay
    // consistent.
    "   bl {irqdisp}",
    // Mask before re-installing the interrupted exception state: an IRQ
    // in the `msr elr_el1` -> `eret` window below overwrites ELR/SPSR
    // with the interrupted (kernel) PC — the write-back value would be
    // consumed by nothing and the eret would jump into this stub's own
    // tail (eret-to-self). See svc_entry for the full story.
    "   msr daifset, #0xf",
    restore_fp_state!(),
    "   ldr x2, [sp], #16",
    "   ldp x0, x1, [sp], #16",
    // Re-install the interrupted exception state. The dispatch above may
    // have context-switched away and back, and every switch runs
    // trap_resume, which rewrites ELR_EL1/SPSR_EL1/SP_EL0
    // with SOME OTHER slot's user state. Without this write-back the eret
    // below would resume the interrupted context at another slot's PC —
    // or with another slot's SP_EL0 — silently corrupting the interrupted
    // task (the panic-hook writes ran with a stale fd and a huge length
    // exactly this way).
    "   msr sp_el0, x2",
    "   msr elr_el1, x0",
    "   msr spsr_el1, x1",
    "   ldr x30, [sp], #16",
    "   ldr x18, [sp], #16",
    "   ldp x16, x17, [sp], #16",
    "   ldp x14, x15, [sp], #16",
    "   ldp x12, x13, [sp], #16",
    "   ldp x10, x11, [sp], #16",
    "   ldp x8, x9, [sp], #16",
    "   ldp x6, x7, [sp], #16",
    "   ldp x4, x5, [sp], #16",
    "   ldp x2, x3, [sp], #16",
    "   ldp x0, x1, [sp], #16",
    "   eret",

    // --- 29: IRQ from LOWER EL A64 (user origin; 0x480 — the timer
    // preempting user mode). Identical frame discipline to 23, but the
    // hook is told cs=3 so it preempts user code. Masked until the
    // frame is fully built AND through the dispatch entry: the line is
    // only acknowledged inside the dispatch, so unmasking here would
    // re-take the same line at the `bl` (see stub 23). The dispatch
    // unmasks after irq_ack; a nested tick then re-enters 23 (kernel
    // origin, cs=0) and never preempts.
    "29:",
    "   msr daifset, #0xf",
    "   stp x0, x1, [sp, #-16]!",
    "   stp x2, x3, [sp, #-16]!",
    "   stp x4, x5, [sp, #-16]!",
    "   stp x6, x7, [sp, #-16]!",
    "   stp x8, x9, [sp, #-16]!",
    "   stp x10, x11, [sp, #-16]!",
    "   stp x12, x13, [sp, #-16]!",
    "   stp x14, x15, [sp, #-16]!",
    "   stp x16, x17, [sp, #-16]!",
    "   str x18, [sp, #-16]!",
    "   str x30, [sp, #-16]!",
    "   mov x0, sp",
    "   lsr x1, x0, #32",
    "   cbnz x1, 26f",
    "   lsr x1, x0, #30",
    "   cbz x1, 26f",
    // Same EMERG_STACK-end floor as the kernel-origin IRQ stub: SP below
    // it means the interrupted context's SP_EL1 points inside the
    // kernel image; report instead of corrupting text.
    "   adrp x1, EMERG_STACK",
    "   add x1, x1, :lo12:EMERG_STACK",
    "   add x1, x1, #0x1000",
    "   cmp x0, x1",
    "   b.lo 26f",
    "   mrs x0, elr_el1",
    "   mrs x1, spsr_el1",
    "   mrs x2, sp_el0",
    "   stp x0, x1, [sp, #-16]!",
    "   str x2, [sp, #-16]!",
    "   mov x0, sp",               // frame pointer for the hook
    save_fp_state!(),
    "   mov x1, #3",               // fake cs: 3 = user origin
    "   bl {irqdisp}",
    // Mask before re-installing the interrupted exception state (same
    // IRQ-in-the-eret-window hazard as stub 23; see svc_entry).
    "   msr daifset, #0xf",
    restore_fp_state!(),
    "   ldr x2, [sp], #16",
    "   ldp x0, x1, [sp], #16",
    // Re-install the interrupted exception state (see the write-back in
    // stub 23 for why this is mandatory across preemption).
    "   msr sp_el0, x2",
    "   msr elr_el1, x0",
    "   msr spsr_el1, x1",
    "   ldr x30, [sp], #16",
    "   ldr x18, [sp], #16",
    "   ldp x16, x17, [sp], #16",
    "   ldp x14, x15, [sp], #16",
    "   ldp x12, x13, [sp], #16",
    "   ldp x10, x11, [sp], #16",
    "   ldp x8, x9, [sp], #16",
    "   ldp x6, x7, [sp], #16",
    "   ldp x4, x5, [sp], #16",
    "   ldp x2, x3, [sp], #16",
    "   ldp x0, x1, [sp], #16",
    "   eret",

    // --- 26: IRQ emergency (SP was broken): the 11 pushes above went
    // into the last RAM page, so unwind arithmetically and report on the
    // emergency stack. The 11 pushed pairs are passed to the reporter so
    // the interrupted context's registers can be dumped.
    "26:",
    "   add x3, sp, #176",        // exception-entry SP (11 x 16 bytes)
    "   mov x5, sp",              // frame base: 11 pairs, lowest = [x30,x18]
    "   mov x6, #22",             // qwords in the frame
    "   adrp x4, EMERG_STACK",
    "   add x4, x4, :lo12:EMERG_STACK",
    "   add x4, x4, #4096",
    "   mov sp, x4",
    "   mrs x0, esr_el1",
    "   mrs x1, far_el1",
    "   mrs x2, elr_el1",
    "   bl {kabort}",
    syncpanic = sym aarch64_sync_panic,
    svc = sym svc_entry,
    pfe = sym page_fault_entry,
    irqdisp = sym aarch64_irq_dispatch,
    kabort = sym aarch64_kernel_abort,
);

/// page_fault_entry — data/instruction abort handler.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn page_fault_entry() {
    core::arch::asm!(
        // Save volatile registers x0-x18 plus LR (the call below clobbers
        // x30, and the compiler assumes inline asm preserves it) FIRST —
        // the state reads below reuse x9/x10 as scratch, and saving the
        // state FIRST saved sp_el0/spsr_el1 INTO the x9/x10 slots: every
        // handled fault resumed with user x9 = SP_EL0 and x10 = SPSR_EL1
        // (a memcpy loop bound living in x9 turned into the user stack
        // pointer and the copy ran ~49 MB before dying on an unmapped
        // page).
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
        "str x30, [sp, #-16]!",
        // Now x9/x10 are dead: save the interrupted exception state.
        // These three slots land BELOW the register area (pushed last,
        // lowest addresses): [sp+0]=sp_el0, [sp+16]=elr, [sp+24]=spsr
        // once the frame is complete. The dispatch
        // below may context-switch away (blocking fix-ups, console-waiter
        // preemption), and other slots' trap_resume can rewire
        // ELR_EL1/SPSR_EL1/SP_EL0 — without this saved copy the eret at
        // the end would resume the faulted task at ANOTHER task's user
        // PC with another task's SP_EL0.
        "mrs x9, elr_el1",
        "mrs x10, spsr_el1",
        "stp x9, x10, [sp, #-16]!",
        "mrs x9, sp_el0",
        "str x9, [sp, #-16]!",
        // FAR_EL1 = faulting address, ESR_EL1 = exception syndrome.
        "mrs x0, far_el1",
        "mrs x1, esr_el1",
        save_fp_state!(),
        // Unmask for the dispatch: entered masked (the classifier masks
        // at vector entry), and blocking paths inside the dispatcher
        // need the tick alive. Nested ticks re-enter the kernel-origin
        // IRQ stub (cs=0) and never preempt.
        "msr daifclr, #0xf",
        "bl {pfd}",
        // Mask interrupts for the state restore below: `eret` takes
        // ELR/SPSR from registers and an exception entry overwrites both
        // with the interrupted kernel PC. An IRQ landing between the
        // `msr elr_el1` and the `eret` made the eret jump back into this
        // epilogue (or worse) with kernel PSTATE — the faulting user PC
        // was already consumed. See the matching mask in svc_entry.
        "msr daifset, #0xf",
        restore_fp_state!(),
        // Re-install the interrupted exception state BEFORE popping the
        // user registers. The state slots sit BELOW the register area
        // (pushed last): [sp+0]=sp_el0, [sp+16]=elr, [sp+24]=spsr. The
        // offsets must match the entry push order exactly — loading them
        // from the pre-reorder offsets ([sp+192]/[sp+176]) read the
        // saved USER x0/x1 (which entry overwrote with FAR/ESR), so every
        // handled fault resumed with ELR=user-x0 (=FAR: the user PC
        // became the faulting address) and SPSR=user-x1 (=ESR). Doing it
        // after the pops would instead use the freshly restored user
        // x9/x10 as scratch — the faulting task resumed with user x9
        // replaced by its own PC (a memcpy destination pointer turned
        // into the address of the memcpy loop itself, which then wrote
        // banner bytes into .text until a permission abort killed it).
        "ldp x9, x10, [sp, #16]",   // elr/spsr slots
        "msr elr_el1, x9",
        "msr spsr_el1, x10",
        "ldr x9, [sp]",             // sp_el0 slot
        "msr sp_el0, x9",
        // Discard the two state slots (they sit BELOW the register
        // area, so they unwind FIRST — the pops below must mirror the
        // entry push order exactly, or every user register comes back
        // shifted two slots: x30 resumed holding SP_EL0, x18 holding
        // ELR, and the memcpy loop ran on with garbage pointers until
        // it wrote near-NULL and got killed).
        "ldr x9, [sp], #16",
        "ldp x9, x10, [sp], #16",
        // Restore volatile registers.
        "ldr x30, [sp], #16",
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
        // Resume the faulting instruction of THIS task (the dispatch
        // above may have context-switched away and back; the re-install
        // above already rewired ELR/SPSR/SP_EL0 to this frame's saved
        // user state).
        "eret",
        pfd = sym page_fault_dispatch,
        options(noreturn)
    );
}

use core::sync::atomic::{AtomicU32, Ordering};

/// IRQ classification, called from the vector table's IRQ slots with the
/// saved frame pointer and a fake `cs` (3 = interrupted EL0, 0 = EL1).
///
/// Acknowledges the GIC line; for the CNTP timer (PPI 30) re-arms the
/// one-shot alarm and runs the tick/preemption hook. Any other line is
/// EOIed and — if it keeps firing unhandled — disabled, so an interrupt
/// storm cannot starve the scheduler forever.
#[no_mangle]
pub unsafe extern "C" fn aarch64_irq_dispatch(frame: *const u64, cs: u64) -> u64 {
    let irq = unsafe { super::gicv2::irq_ack() };
    if irq >= 1020 {
        // Spurious interrupt (IAR = 1023): nothing acknowledged.
        return 0;
    }
    // The line is now acknowledged (the IAR read deasserted it), so it
    // can no longer re-fire on this CPU. The dispatch — and the timer
    // hook in particular — runs with IRQs masked, exactly as the stub
    // entered it: AArch64 exceptions mask DAIF on entry and the stub's
    // eret restores the interrupted PSTATE afterwards. The hook takes
    // kernel locks (KB_QUEUE, the proc table) and calls schedule();
    // running it unmasked would let a nested tick re-take those locks
    // and self-deadlock the only running CPU, and a global "skip nested
    // ticks" guard cannot work either: a tick whose hook preempted a
    // task that then blocks forever (e.g. the forking parent entering
    // wait4) strands the guard at 1 and permanently silences every
    // later tick. With masked hooks nesting is impossible; pending
    // interrupts simply stay asserted until the stub's eret unmasks.
    if irq == 30 {
        // CNTP: the alarm is one-shot, so arm the next tick before the
        // hook can preempt or switch away for an unbounded time.
        super::timer::rearm();
        unsafe { super::gicv2::irq_eoi(irq) };
        unsafe { timer_irq_hook(frame, cs) };
        return 0;
    }
    unsafe { super::gicv2::irq_eoi(irq) };
    unknown_irq_hit(irq);
    0
}

static LAST_UNKNOWN_IRQ: AtomicU32 = AtomicU32::new(u32::MAX);
static UNKNOWN_HITS: AtomicU32 = AtomicU32::new(0);

fn unknown_irq_hit(irq: u32) {
    if LAST_UNKNOWN_IRQ.load(Ordering::Relaxed) == irq {
        if UNKNOWN_HITS.fetch_add(1, Ordering::Relaxed) >= 100 {
            unsafe { super::gicv2::irq_disable_line(irq) };
            UNKNOWN_HITS.store(0, Ordering::Relaxed);
            common::warn!("aarch64: disabled repeatedly-unhandled IRQ {}", irq);
        }
    } else {
        LAST_UNKNOWN_IRQ.store(irq, Ordering::Relaxed);
        UNKNOWN_HITS.store(1, Ordering::Relaxed);
    }
}

/// Raw single-byte serial writer for the panic path: no locks, no console
/// state, no core::fmt.
fn raw_putc(b: u8) {
    unsafe { super::serial::putc(b) }
}

fn raw_str(s: &str) {
    for b in s.as_bytes() {
        raw_putc(*b);
    }
}

/// Hand-rolled hex (no `core::fmt`): the fmt machinery has been observed
/// to fault while formatting a panic message, which turns one exception
/// into two before anything reaches the UART.
fn raw_hex(v: u64) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    raw_str("0x");
    let mut buf = [0u8; 16];
    for (i, ch) in buf.iter_mut().rev().enumerate() {
        *ch = HEX[((v >> (i * 4)) & 0xF) as usize];
    }
    let s = core::str::from_utf8(&buf).unwrap_or("????????????????");
    raw_str(s);
}

/// Unhandled synchronous exception or SError: print the syndrome and hang
/// with interrupts masked (the exception context is unrecoverable).
#[no_mangle]
pub unsafe extern "C" fn aarch64_sync_panic(esr: u64, far: u64, elr: u64) -> ! {
    // The exception context is unrecoverable: mask everything BEFORE the
    // first print so no tick or device interrupt can preempt the report
    // or dispatch anything on whatever stack we are standing on.
    super::asm::disable_irqs();
    let ec = (esr >> 26) & 0x3F;
    let iss = esr & 0x1FFF_FFFF;
    // Report straight on the UART before anything else: the crash-dump
    // machinery may itself fault, and its output would be lost.
    raw_str("\r\naarch64: unhandled synchronous exception EC=");
    raw_hex(ec);
    raw_str(" ISS=");
    raw_hex(iss);
    raw_str(" FAR=");
    raw_hex(far);
    raw_str(" ELR=");
    raw_hex(elr);
    raw_str("\r\n");
    panic!(
        "aarch64: unhandled synchronous exception EC={:#02x} ISS={:#x} FAR={:#x} ELR={:#x}",
        ec, iss, far, elr
    );
}

/// Private stack for the broken-SP emergency path: when SP_EL1 is corrupt,
/// any push inside the vector table would smash the interrupted context or
/// fault, so the reporters below run on this stack instead. The vector
/// table switches SP to `&EMERG_STACK + 4096` via adrp/:lo12:.
///
/// This must be a *writable* global: an immutable zero-initialised static
/// would be placed in `.rodata`, and a stack overflowing it downward would
/// walk straight through the kernel image. `static mut` keeps it in `.bss`
/// like the boot stack (accessed only through its symbol by the asm).
#[repr(C, align(16))]
pub struct EmergStack(pub [u8; 4096]);
#[no_mangle]
pub static mut EMERG_STACK: EmergStack = EmergStack([0; 4096]);

/// Kernel-mode exception with an out-of-range SP (or any syndrome the
/// classifier refuses to route): print everything and hang. Runs on the
/// emergency stack, since the regular kernel stack pointer is untrustworthy.
#[no_mangle]
pub unsafe extern "C" fn aarch64_kernel_abort(
    esr: u64, far: u64, elr: u64, sp: u64, frame: u64, nq: u64,
) -> ! {
    // The stub frame is deliberately not dumped here: the header above
    // (EC/ESR/FAR/ELR/SP) already names the culprit, and the frame slots
    // are only meaningful with the IRQ stub push order at hand.
    let _ = (frame, nq);
    super::asm::disable_irqs();
    let ec = (esr >> 26) & 0x3F;
    // Report straight on the UART before anything else (see
    // aarch64_sync_panic): the crash-dump machinery may itself fault.
    raw_str("\r\naarch64: kernel exception with broken SP: EC=");
    raw_hex(ec);
    raw_str(" ESR=");
    raw_hex(esr);
    raw_str(" FAR=");
    raw_hex(far);
    raw_str(" ELR=");
    raw_hex(elr);
    raw_str(" SP=");
    raw_hex(sp);
    raw_str("\r\n");
    panic!(
        "aarch64: kernel exception with broken SP: EC={:#02x} ESR={:#x} FAR={:#x} ELR={:#x} SP={:#x}",
        ec, esr, far, elr, sp
    );
}
