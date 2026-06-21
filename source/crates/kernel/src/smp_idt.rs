//! SMP IDT (Interrupt Descriptor Table) vectors
//!
//! This module defines the IDT entries for SMP-related interrupts:
//! - Vector 0xE0: Scheduler IPI - request process preemption
//! - Vector 0xE1: TLB shootdown IPI - invalidate TLB entries
//! - Vector 0xE2: Halt IPI - stop the CPU
//!
//! These are called via the arch-specific IDT setup.

/// Scheduler IPI vector number
pub const SMP_SCHED_VECTOR: u8 = 0xE0;

/// TLB shootdown IPI vector number
pub const SMP_TLB_VECTOR: u8 = 0xE1;

/// Halt IPI vector number
pub const SMP_HALT_VECTOR: u8 = 0xE2;

/// Initialize SMP IDT entries
/// 
/// This function is called during SMP initialization to set up
/// the IDT entries for SMP IPI vectors. The actual handler
/// addresses are provided by the smp module.
pub fn init() {
    common::info!("smp_idt: initializing SMP IDT vectors");
    
    // The actual IDT setup is done by arch-specific code
    // This function provides the vector numbers and ensures
    // the handler functions exist
    
    common::info!("smp_idt: SCHED vector = {:#x}", SMP_SCHED_VECTOR);
    common::info!("smp_idt: TLB vector = {:#x}", SMP_TLB_VECTOR);
    common::info!("smp_idt: HALT vector = {:#x}", SMP_HALT_VECTOR);
}

/// SMP scheduler IPI handler entry point
/// 
/// This function is called when a CPU receives a scheduler IPI.
/// It marks the current process as needing preemption.
#[no_mangle]
pub extern "C" fn smp_sched_handler_entry() {
    crate::smp::smp_sched_handler();
}

/// SMP TLB shootdown IPI handler entry point
/// 
/// This function is called when a CPU receives a TLB shootdown IPI.
/// It invalidates the requested TLB entries.
#[no_mangle]
pub extern "C" fn smp_tlb_handler_entry() {
    crate::smp::smp_tlb_handler();
}

/// SMP halt IPI handler entry point
/// 
/// This function is called when a CPU receives a halt IPI.
/// It stops the CPU until the next interrupt.
#[no_mangle]
pub extern "C" fn smp_halt_handler_entry() {
    crate::smp::smp_halt_handler();
}
