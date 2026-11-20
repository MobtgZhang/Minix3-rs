//! LoongArch exception entry, dispatch and return.

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct TrapFrame {
    regs: [u64; 32],
    era: u64,
    prmd: u64,
    fp: [u64; 32],
    fcsr: u64,
    fcc: [u8; 8],
}

impl TrapFrame {
    pub fn user(entry: u64, stack: u64, argc: u64, argv: u64) -> Self {
        let mut regs = [0; 32];
        regs[3] = stack;
        regs[4] = argc;
        regs[5] = argv;
        Self { regs, era: entry, prmd: 7, fp: [0; 32], fcsr: 0, fcc: [0; 8] }
    }

}

pub unsafe fn fork_frame(top: usize, frame: *const u64) -> u64 {
    let mut child = unsafe { frame.cast::<TrapFrame>().read() };
    child.regs[4] = 0;
    let dst = (top - core::mem::size_of::<TrapFrame>()) as *mut TrapFrame;
    unsafe { dst.write(child) };
    dst as u64
}

extern "C" {
    pub fn trap_entry();
    pub fn trap_resume();
    fn portable_user_syscall(number: u64, args: *const u64, frame: *const u64) -> i64;
    fn page_fault_dispatch(addr: u64, err: u64) -> u64;
    fn timer_irq_hook(frame: *const u64, privilege: u64) -> u64;
    fn illegal_exception_dispatch(pc: u64, cause: u64, from_user: bool) -> u64;
}

unsafe extern "C" fn dispatch(frame: *mut TrapFrame) {
    let estat: u64;
    unsafe {
        core::arch::asm!("csrrd {value}, 0x5", value = out(reg) estat, options(nomem, nostack));
    }
    let privilege = unsafe { (*frame).prmd & 3 };
    let cause = (estat >> 16) & 0x3f;
    match cause {
        0 if estat & (1 << 11) != 0 => unsafe {
            core::arch::asm!("csrwr {value}, 0x44", value = inout(reg) 1u64 => _, options(nostack));
            timer_irq_hook(frame.cast(), privilege);
        },
        1..=7 => {
            let addr: u64;
            unsafe {
                core::arch::asm!("csrrd {value}, 0x7", value = out(reg) addr, options(nomem, nostack));
                let flags = (cause >= 4) as u64
                    | (((cause == 2 || cause == 4) as u64) << 1)
                    | (((privilege == 3) as u64) << 2);
                page_fault_dispatch(addr, flags);
            }
        }
        11 if privilege == 3 => unsafe {
            (*frame).era += 4;
            let result = portable_user_syscall((*frame).regs[11], (*frame).regs.as_ptr().add(4), frame.cast());
            (*frame).regs[4] = result as u64;
        },
        _ => unsafe {
            illegal_exception_dispatch((*frame).era, cause, privilege == 3);
        },
    }
}

core::arch::global_asm!(
    r#"
    .text
    .p2align 6
    .globl trap_entry
    .type trap_entry, @function
trap_entry:
    csrwr $t0, 0x31
    csrrd $t0, 0x1
    andi $t0, $t0, 3
    beqz $t0, 1f
    move $t0, $sp
    csrrd $sp, 0x30
    b 2f
1:
    move $t0, $sp
2:
    addi.d $sp, $sp, -{frame_size}
    st.d $t0, $sp, 24
    csrrd $t0, 0x31
    .irp reg,1,2,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    st.d $r\reg, $sp, 8*\reg
    .endr
    st.d $zero, $sp, 0
    csrrd $t0, 0x6
    st.d $t0, $sp, {era}
    csrrd $t0, 0x1
    st.d $t0, $sp, {prmd}
    .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    fst.d $f\reg, $sp, {fp}+8*\reg
    .endr
    movfcsr2gr $t0, $fcsr0
    st.d $t0, $sp, {fcsr}
    .irp reg,0,1,2,3,4,5,6,7
    movcf2gr $t0, $fcc\reg
    st.b $t0, $sp, {fcc}+\reg
    .endr
    move $a0, $sp
    bl {dispatch}

    .globl trap_resume
    .type trap_resume, @function
trap_resume:
    .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    fld.d $f\reg, $sp, {fp}+8*\reg
    .endr
    ld.d $t0, $sp, {fcsr}
    movgr2fcsr $fcsr0, $t0
    .irp reg,0,1,2,3,4,5,6,7
    ld.bu $t0, $sp, {fcc}+\reg
    movgr2cf $fcc\reg, $t0
    .endr
    ld.d $t0, $sp, {era}
    csrwr $t0, 0x6
    ld.d $t0, $sp, {prmd}
    csrwr $t0, 0x1
    .irp reg,1,2,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ld.d $r\reg, $sp, 8*\reg
    .endr
    ld.d $sp, $sp, 24
    ertn
    "#,
    frame_size = const core::mem::size_of::<TrapFrame>(),
    era = const core::mem::offset_of!(TrapFrame, era),
    prmd = const core::mem::offset_of!(TrapFrame, prmd),
    fp = const core::mem::offset_of!(TrapFrame, fp),
    fcsr = const core::mem::offset_of!(TrapFrame, fcsr),
    fcc = const core::mem::offset_of!(TrapFrame, fcc),
    dispatch = sym dispatch,
);
