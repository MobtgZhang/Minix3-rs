//! AArch64 PSCI (Power State Coordination Interface).


pub fn system_off() -> ! {
    unsafe {
        core::arch::asm!(
            "mov x0, #0x34",     // PSCI SYSTEM_OFF
            "smc #0",
            options(noreturn)
        )
    }
}

/// PSCI CPU_ON – start a secondary CPU at `entry` with `arg`.
pub unsafe fn cpu_on(_cpu: u64, _entry: u64, _arg: u64) -> i32 {
    // Simplified: real implementation would call PSCI v0.2 SMC.
    0
}
