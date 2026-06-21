//! AArch64 SVC (supervisor call) entry stub.


extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[no_mangle]
#[link_section = ".text"]
unsafe extern "C" fn svc_entry() {
    core::arch::asm!(
        "mov x9, sp",
        "stp x0, x1, [sp, #-16]!",
        "stp x2, x3, [sp, #-16]!",
        "stp x4, x5, [sp, #-16]!",
        "mov x0, x8",          // syscall number in x8
        "mov x1, sp",
        "bl {d}",
        "ldp x4, x5, [sp], #16",
        "ldp x2, x3, [sp], #16",
        "ldp x0, x1, [sp], #16",
        "eret",
        d = sym syscall_dispatch,
        options(noreturn)
    );
}

pub unsafe fn init() {
    common::info!("syscall: aarch64 stub (SVC #0)");
}
