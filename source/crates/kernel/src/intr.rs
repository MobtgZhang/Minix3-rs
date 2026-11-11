//! Interrupt and trap handling glue.
//!
//! Provides interrupt handling for both UP and SMP systems.
//! In SMP mode, this includes IPI (Inter-Processor Interrupt) handling
//! for scheduler preemption and TLB shootdowns.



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

/// Keyboard interrupt (IRQ 1).
///
/// The scancode is read here and fed to the kernel console (echo +
/// builtin commands on the visible display). The user-mode input driver
/// (endpoint 0x33, rs boot table) is also notified; once that stack is
/// fully brought up it will own the input path and the kernel console
/// hook can be dropped.
///
/// Note: `common::consts::INPUT_ENDPOINT` uses the high-bit kernel-task
/// numbering scheme and does not match the user driver endpoint.
pub fn keyboard_irq() {
    const INPUT_ENDPOINT: u32 = 0x33;
    if let Some(sc) = crate::kconsole::read_scancode() {
        crate::kconsole::key(sc);
    }
    let _ = crate::ipc::notify(INPUT_ENDPOINT);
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