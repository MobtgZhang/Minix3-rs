//! Ring 3 entry/exit paths.
//!
//! All the hot asm lives here:
//!
//! * `user_syscall_entry`  – IDT 0x80 (DPL 3) gate; switches from the user
//!   stack to the per-process kernel stack (loaded by the CPU from
//!   `TSS.rsp0`), saves the full register file and calls into the kernel's
//!   `user_syscall_dispatch`.
//! * `user_syscall_resume` – the point a forked child "returns" at: pops
//!   the saved registers and `iretq`s back to ring 3.
//! * `user_trampoline`     – first entry into a fresh user image: pops the
//!   `iretq` frame seeded by the kernel and zeroes the user registers.
//! * `page_fault_entry`    – IDT 14 gate with a full volatile-register save,
//!   forwarding (CR2, error code) to the kernel's `page_fault_dispatch`.
//!
//! The kernel-side hooks are plain `extern "C"` symbols resolved at link
//! time (the kernel crate depends on this crate).

// These hooks are resolved at link time and called from the assembly
// stubs above (`call user_syscall_dispatch`, ...). rustc cannot see those
// references, so the declarations are marked allow(dead_code) explicitly.
#[allow(dead_code)]
extern "C" {
    fn user_syscall_dispatch(frame: *const u64);
    fn page_fault_dispatch(cr2: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, cs: u64) -> u64;
    fn keyboard_irq_hook(frame: *const u64);
}

// ---------------------------------------------------------------------------
// Register save frame layouts (qword offsets from the frame pointer)
// ---------------------------------------------------------------------------
//
// int-0x80 frame (pushed by the stub, 15 qwords, push order rax first →
// r15 last, so r15 is at the lowest address):
//   0x00 r15   0x08 r14   0x10 r13   0x18 r12   0x20 rbp   0x28 rbx
//   0x30 r11   0x38 r10   0x40 r09   0x48 r08   0x50 rcx   0x58 rdx
//   0x60 rsi   0x68 rdi   0x70 rax
// followed by the CPU-pushed interrupt frame (5 qwords):
//   0x78 rip   0x80 cs    0x88 rflags  0x90 rsp(user)  0x98 ss
//
// page-fault / timer frame: 9 volatile qwords (r11 r10 r9 r8 rdi rsi rdx
// rcx rax) followed by the CPU frame (page fault: err, rip, cs, rflags,
// rsp, ss — timer: rip, cs, rflags, rsp, ss).

/// `nr` slot of an int-0x80 frame (the saved RAX).
pub const FRAME_NR: usize = 0x70 / 8;
/// `arg1..arg6` slots of an int-0x80 frame.
pub const FRAME_A1: usize = 0x68 / 8; // rdi
pub const FRAME_A2: usize = 0x60 / 8; // rsi
pub const FRAME_A3: usize = 0x58 / 8; // rdx
pub const FRAME_A4: usize = 0x50 / 8; // rcx
pub const FRAME_A5: usize = 0x48 / 8; // r8
pub const FRAME_A6: usize = 0x40 / 8; // r9
/// Saved user RIP / RSP slots (CPU-pushed interrupt frame).
pub const FRAME_RIP: usize = 0x78 / 8;
pub const FRAME_USP: usize = 0x90 / 8;

/// Number of qwords pushed by the int-0x80 stub (register save area).
pub const SYSCALL_FRAME_QWORDS: usize = 15;
/// Number of qwords pushed by the CPU for a ring-3 interrupt (ss,rsp,rf,cs,rip).
pub const CPU_FRAME_QWORDS: usize = 5;
/// Bytes from kstack_top to the frame pointer inside `user_syscall_entry`.
pub const SYSCALL_FRAME_OFFSET: u64 =
    ((SYSCALL_FRAME_QWORDS + CPU_FRAME_QWORDS) * 8) as u64;

core::arch::global_asm!(
    r#".text
// ---------------------------------------------------------------------------
// int 0x80 from ring 3.  The CPU has already switched RSP to TSS.rsp0 (the
// current process's kernel stack) and pushed ss/rsp/rflags/cs/rip.
// ---------------------------------------------------------------------------
    .globl user_syscall_entry
    .type user_syscall_entry, @function
user_syscall_entry:
    push rax
    push rdi
    push rsi
    push rdx
    push rcx
    push r8
    push r9
    push r10
    push r11
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    mov rdi, rsp
    sti                        // handlers may block; the iretq at the
                               // end restores the user's own rflags
    call user_syscall_dispatch
// ---------------------------------------------------------------------------
// Resume point for a forked child: the kernel has synthesized an identical
// frame (with RAX = 0) on the child's kernel stack; the scheduler enters
// here with RSP pointing at the frame.
// ---------------------------------------------------------------------------
    .globl user_syscall_resume
    .type user_syscall_resume, @function
user_syscall_resume:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    pop r11
    pop r10
    pop r9
    pop r8
    pop rcx
    pop rdx
    pop rsi
    pop rdi
    pop rax
    iretq
    .size user_syscall_resume, . - user_syscall_resume
    .size user_syscall_entry, . - user_syscall_entry

// ---------------------------------------------------------------------------
// First entry into a fresh user image.  RSP points at the iret frame seeded
// by `arch::user::seed_user_context` on the process kernel stack:
//   [rsp+0x00] rip   [rsp+0x08] cs=0x1B   [rsp+0x10] rflags
//   [rsp+0x18] rsp   [rsp+0x20] ss=0x23
// ---------------------------------------------------------------------------
    .globl user_trampoline
    .type user_trampoline, @function
user_trampoline:
    # RDI = argc, RSI = argv are preserved from the seeded context.
    # Clear only the scratch registers, not the argument registers.
    xor eax, eax
    xor edx, edx
    xor ecx, ecx
    xor ebx, ebx
    xor ebp, ebp
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    xor r11d, r11d
    xor r12d, r12d
    xor r13d, r13d
    xor r14d, r14d
    xor r15d, r15d
    iretq
    .size user_trampoline, . - user_trampoline

// ---------------------------------------------------------------------------
// Page fault (vector 14).  The CPU pushed err, rip, cs, rflags, rsp, ss.
// ---------------------------------------------------------------------------
    .globl page_fault_entry
    .type page_fault_entry, @function
page_fault_entry:
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    mov rdi, cr2
    mov rsi, [rsp + 72]        // error code (below the 9 saves)
    call page_fault_dispatch
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    add rsp, 8                 // discard the error code
    iretq
    .size page_fault_entry, . - page_fault_entry

// ---------------------------------------------------------------------------
// Timer (IRQ0, vector 32) and keyboard (IRQ1, vector 33) now save the
// volatile registers so they may interrupt ring 3 without corrupting
// user state.  `timer_irq_hook(frame, cs)` may context-switch away and
// later resume inside this frame.
// ---------------------------------------------------------------------------
    .globl irq0_entry
    .type irq0_entry, @function
irq0_entry:
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    // Ack the 8259 master *before* calling the hook: the hook may switch
    // away and not resume this frame for a long time, and an un-acked
    // ISR bit blocks every further IRQ0 (and lower-priority lines).
    mov rsi, [rsp + 80]        // cs (72 + 8): RIP@+72, CS@+80, RFLAGS@+88
    mov al, 0x20
    out 0x20, al               // EOI to the master PIC
    mov rdi, rsp
    call timer_irq_hook
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    iretq
    .size irq0_entry, . - irq0_entry

// ---------------------------------------------------------------------------
// Keyboard (IRQ1, vector 33).  Same volatile-save discipline as irq0.
// ---------------------------------------------------------------------------
    .globl irq1_entry
    .type irq1_entry, @function
irq1_entry:
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    // Ack the master PIC up front (IRQ1 is on the master); the hook may
    // block in a console read and not resume this frame for a while.
    mov al, 0x20
    out 0x20, al               // EOI to the master PIC
    mov rdi, rsp
    call keyboard_irq_hook
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    iretq
    .size irq1_entry, . - irq1_entry
"#,
);

// Entry point symbols exported for the IDT wiring in `idt.rs`.
extern "C" {
    pub fn user_syscall_entry();
    pub fn user_syscall_resume();
    pub fn user_trampoline();
    pub fn page_fault_entry();
    pub fn irq0_entry();
    pub fn irq1_entry();
}

/// Seed a fresh user context: build the iret frame on the process kernel
/// stack and point `ctx` at `user_trampoline`.
///
/// `argc` and `argv_base` are passed in RDI and RSI respectively, so that
/// the user program's `main(argc, argv)` receives them directly.
///
/// # Safety
/// `kstack` must be the (aligned) base of a `KSTACK_SIZE` kernel stack that
/// is not in use; `ctx` the context of the process owning it.
pub unsafe fn seed_user_context(
    ctx: *mut crate::context::Context,
    kstack: *mut u8,
    kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    // Stack grows down: place the iret frame at the very top.
    let top = (kstack as u64 + kstack_size as u64) & !0xF_u64;
    // 5-qword iret frame: rip, cs, rflags, rsp, ss.
    let frame = (top - 5 * 8) as *mut u64;
    unsafe {
        *frame.add(0) = entry;      // user rip
        *frame.add(1) = 0x1B;       // user CS = 0x18 | RPL3 (iret checks RPL)
        *frame.add(2) = 0x202;      // rflags: IF set
        *frame.add(3) = user_sp;    // user rsp
        *frame.add(4) = 0x23;       // user SS = 0x20 | RPL3
        (*ctx).rip = user_trampoline as *const () as u64;
        (*ctx).rsp = frame as u64;
        (*ctx).rflags = 0x202;
        (*ctx).ss = 0x10;
        (*ctx).rdi = argc;          // argc → RDI
        (*ctx).rsi = argv_base;     // argv → RSI
    }
}

/// Program the IA32_STAR MSR correctly:
///   SYSRET CS/SS = 0x18 / 0x20 (bits 48..63 / 32..47)
///   SYSCALL CS/SS = 0x08 / 0x10 (bits 32..47 / 0..15)
///
/// (The previous value `0x0018_0010` programmed the data selector as
/// SYSCALL CS and would have #GP'd every `sysretq`.)
pub unsafe fn init_star() {
    const STAR: u64 =
        (0x0020_u64 << 48) | (0x0018_u64 << 32) | (0x0010_u64 << 16) | 0x0008_u64;
    super::asm::wrmsr(0xC000_0081, STAR);
    // LSTAR/FMASK are irrelevant for the int-0x80 path but keep them sane.
    super::asm::wrmsr(0xC000_0082, user_syscall_entry as *const () as u64);
    super::asm::wrmsr(0xC000_0084, 0x200_u64);
}
