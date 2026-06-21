//! Interrupt controller abstraction.
//!
//! The per-ISA concrete drivers live under `arch/<isa>/interrupt.rs`,
//! but the rest of the kernel only depends on this trait.

#![no_std]

/// Platform-agnostic interrupt controller trait.
///
/// Each architecture supplies an implementation of this trait; the
/// rest of the kernel talks to it without knowing the ISA.
pub trait InterruptController {
    /// Initialise the controller (probe, mask everything, enable).
    fn init();

    /// Enable a hardware IRQ line.
    fn enable(irq: u32);

    /// Disable (mask) a hardware IRQ line.
    fn disable(irq: u32);

    /// Acknowledge a pending interrupt so the controller can fire again.
    fn ack(irq: u32);

    /// Send end-of-interrupt to the controller.
    fn eoi(irq: u32);

    /// Returns the highest-priority pending IRQ, or `None`.
    fn next_pending() -> Option<u32>;
}
