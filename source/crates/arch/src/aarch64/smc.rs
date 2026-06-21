//! AArch64 SMC wrapper.


pub unsafe fn smc_call(x0: u64, x1: u64, x2: u64, x3: u64) -> (u64, u64, u64, u64) {
    let (r0, r1, r2, r3): (u64, u64, u64, u64);
    core::arch::asm!(
        "smc #0",
        inout("x0") x0 => r0,
        inout("x1") x1 => r1,
        inout("x2") x2 => r2,
        inout("x3") x3 => r3,
        options(nostack, preserves_flags)
    );
    (r0, r1, r2, r3)
}
