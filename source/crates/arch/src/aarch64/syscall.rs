//! AArch64 EL0 system call entry and user context restoration.

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(super) struct TrapFrame {
    regs: [u64; 31],
    pc: u64,
    sp: u64,
    pstate: u64,
    fpcr: u64,
    fpsr: u64,
    simd: [u128; 32],
}

impl TrapFrame {
    pub(super) fn user(pc: u64, sp: u64, argc: u64, argv: u64) -> Self {
        let mut regs = [0; 31];
        regs[0] = argc;
        regs[1] = argv;
        Self { regs, pc, sp, pstate: 0x400, fpcr: 0, fpsr: 0, simd: [0; 32] }
    }

    pub(super) unsafe fn push(self, top: usize) -> u64 {
        let dst = (top - core::mem::size_of::<Self>()) as *mut Self;
        unsafe { dst.write(self) };
        dst as u64
    }
}

pub unsafe fn fork_frame(top: usize, frame: *const u64) -> u64 {
    let mut child = unsafe { frame.cast::<TrapFrame>().read() };
    child.regs[0] = 0;
    unsafe { child.push(top) }
}

extern "C" {
    fn portable_user_syscall(number: u64, args: *const u64, frame: *const u64) -> i64;
    pub(super) fn svc_entry();
    pub(super) fn trap_resume();
}

core::arch::global_asm!(
    r#"
    .text
    .p2align 2
    .globl svc_entry
    .type svc_entry, %function
svc_entry:
    sub sp, sp, #{size}
    .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    str x\reg, [sp, #8*\reg]
    .endr
    mrs x9, elr_el1
    str x9, [sp, #{pc}]
    mrs x9, sp_el0
    str x9, [sp, #{usp}]
    mrs x9, spsr_el1
    str x9, [sp, #{pstate}]
    mrs x9, fpcr
    str x9, [sp, #{fpcr}]
    mrs x9, fpsr
    str x9, [sp, #{fpsr}]
    .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    str q\reg, [sp, #{simd}+16*\reg]
    .endr
    mov x0, x8
    mov x1, sp
    mov x2, sp
    msr daifclr, #2
    bl {dispatch}
    msr daifset, #0xf
    str x0, [sp]
    .size svc_entry, . - svc_entry

    .globl trap_resume
    .type trap_resume, %function
trap_resume:
    msr daifset, #0xf
    ldr x9, [sp, #{pc}]
    msr elr_el1, x9
    ldr x9, [sp, #{usp}]
    msr sp_el0, x9
    ldr x9, [sp, #{pstate}]
    msr spsr_el1, x9
    ldr x9, [sp, #{fpcr}]
    msr fpcr, x9
    ldr x9, [sp, #{fpsr}]
    msr fpsr, x9
    .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ldr q\reg, [sp, #{simd}+16*\reg]
    .endr
    .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    ldr x\reg, [sp, #8*\reg]
    .endr
    add sp, sp, #{size}
    eret
    .size trap_resume, . - trap_resume
    "#,
    dispatch = sym portable_user_syscall,
    size = const core::mem::size_of::<TrapFrame>(),
    pc = const core::mem::offset_of!(TrapFrame, pc),
    usp = const core::mem::offset_of!(TrapFrame, sp),
    pstate = const core::mem::offset_of!(TrapFrame, pstate),
    fpcr = const core::mem::offset_of!(TrapFrame, fpcr),
    fpsr = const core::mem::offset_of!(TrapFrame, fpsr),
    simd = const core::mem::offset_of!(TrapFrame, simd),
);

/// Install the SVC #0 vector. The vector table itself is set up by the
/// trap/init code; this entry point is referenced through the `svc` handler
/// symbol.
pub unsafe fn init() {
    common::info!("syscall: aarch64 svc entry installed");
}
