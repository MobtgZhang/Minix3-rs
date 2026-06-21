//! Interrupt and trap handling glue.
//!
//! Provides interrupt handling for both UP and SMP systems.
//! In SMP mode, this includes IPI (Inter-Processor Interrupt) handling
//! for scheduler preemption and TLB shootdowns.

#![no_std]

static mut TICK_COUNTER: u64 = 0;

/// Returns the number of timer ticks since boot (used by `clock_gettime`).
pub fn tick_count() -> u64 {
    unsafe { TICK_COUNTER }
}

pub fn init() {
    // Architecture-specific IDT/GIC/PLIC setup happens in `arch::*::init`.
    
    // In SMP mode, register IPI handlers
    #[cfg(feature = "smp")]
    {
        common::info!("intr: initializing SMP IPI handlers...");
        // IPI handlers are registered in the IDT by arch code
        // The actual handlers are in smp.rs
    }
    
    common::info!("intr: trap dispatch online");
}

/// Called by the timer interrupt handler. Drives the round-robin
/// scheduler and tracks uptime.
pub fn timer_tick() {
    unsafe { TICK_COUNTER += 1 };
    crate::proc::schedule();
}

/// Keyboard interrupt (IRQ 1) – forwarded to the input driver.
pub fn keyboard_irq() {
    // The input server is bound to the KBD_IRQ via `sys_irqctl`. When it
    // arrives, we forward a notification through the IPC layer.
    let input_ep = common::consts::INPUT_ENDPOINT as u32;
    let _ = crate::ipc::notify(input_ep);
}

/// Disk interrupt (IRQ 14/15) – forwarded to the ATA driver.
pub fn disk_irq() {
    let ata_ep = common::consts::ATA_ENDPOINT as u32;
    let _ = crate::ipc::notify(ata_ep);
}

/// Post a signal to `slot`. The signal is OR'd into pending_signals.
pub fn post_signal(slot: usize, signum: u32) {
    let mut table = crate::proc::procs_lock();
    if let Some(p) = &mut table[slot] {
        p.pending_signals |= 1u32 << signum;
    }
}

/// Take a snapshot of the current process's pending signals.
pub fn take_pending(slot: usize) -> u32 {
    let mut table = crate::proc::procs_lock();
    if let Some(p) = &mut table[slot] {
        let pending = p.pending_signals;
        p.pending_signals = 0;
        pending
    } else {
        0
    }
}

/// Handle SMP scheduler IPI
#[cfg(feature = "smp")]
pub fn smp_sched_ipi() {
    // Check if we need to preempt
    if crate::smp::check_sched_ipi() {
        // Trigger scheduler preemption
        // This will be handled on next timer tick or immediately
        common::debug!("intr: SMP sched IPI received, triggering reschedule");
    }
}

/// Handle SMP TLB shootdown IPI
#[cfg(feature = "smp")]
pub fn smp_tlb_ipi() {
    crate::smp::smp_tlb_handler();
}

/// Handle SMP halt IPI
#[cfg(feature = "smp")]
pub fn smp_halt_ipi() {
    crate::smp::smp_halt_handler();
}

/// Increment IRQ nesting level for current CPU
#[cfg(feature = "smp")]
pub fn irq_enter() {
    crate::smp::percpu::irq_enter();
}

/// Decrement IRQ nesting level for current CPU
#[cfg(feature = "smp")]
pub fn irq_exit() {
    crate::smp::percpu::irq_exit();
}

/// Check if currently in interrupt context
#[cfg(feature = "smp")]
pub fn in_interrupt() -> bool {
    crate::smp::percpu::in_interrupt()
}

#[cfg(not(feature = "smp"))]
pub fn irq_enter() {}

#[cfg(not(feature = "smp"))]
pub fn irq_exit() {}

#[cfg(not(feature = "smp"))]
pub fn in_interrupt() -> bool {
    false
}