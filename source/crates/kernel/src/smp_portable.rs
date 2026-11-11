//! Portable SMP fallback for non-x86 architectures.
//!
//! The x86 implementation in `smp.rs` is built around APIC/real-mode AP
//! trampolines. ARM GIC, RISC-V PLIC and LoongArch IPI bring-up are not yet
//! implemented, so these architectures run in single-CPU mode and expose the
//! same small API surface the scheduler and IRQ glue need.

pub const MAX_CPUS: usize = 64;
pub const BSP_CPU_ID: u32 = 0;

pub fn init() {
    common::info!("smp: portable single-CPU mode (AP bring-up not implemented)");
}

pub fn enumerate_cpus() -> usize {
    1
}

pub fn get_cpu_count() -> usize {
    1
}

pub fn current_cpu() -> u32 {
    BSP_CPU_ID
}

pub fn cpu_is_online(cpu: u32) -> bool {
    cpu == BSP_CPU_ID
}

pub fn init_with_aps(_pgdir: u64, _kernel_entry: u64) {}

pub fn send_sched_ipi(_cpu: u32) {}

pub fn check_sched_ipi() -> bool {
    false
}

pub fn smp_tlb_handler() {}

pub fn smp_halt_handler() {}

pub mod percpu {
    pub fn irq_enter() {}
    pub fn irq_exit() {}
    pub fn in_interrupt() -> bool {
        false
    }
}
