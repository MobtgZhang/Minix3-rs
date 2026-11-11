//! RISC-V PLIC (Platform-Level Interrupt Controller) driver.
//!
//! Implements the PLIC specification as used on QEMU's `virt` board:
//! - PLIC base address: 0x0C00_0000
//! - Context 0 = Machine-mode external interrupts (HART 0)
//! - IRQ 1..23 are pre-allocated to UART0, RTC, VirtIO, etc.

#![allow(dead_code)]

use core::arch::asm;

use crate::interrupt::InterruptController;

/// Base address of the PLIC.
const PLIC_BASE: usize = 0x0C00_0000;

/// Number of interrupt sources supported (max 1023 on standard PLIC).
const PLIC_SOURCES: usize = 1023;

// PLIC register layout (per the RISC-V PLIC specification)
// ---------------------------------------------------------
// Priority register for source n: PLIC_BASE + 0x0000 + n * 4
const PLIC_PRIORITY_START: usize = 0x0000;

// Pending bits: PLIC_BASE + 0x1000 (one bit per source, 32-bit word array)
const PLIC_PENDING: usize = 0x1000;

// Enable bits per HART: PLIC_BASE + 0x2000 + (hart_id * 0x100) + (source / 32) * 4
const PLIC_ENABLE_HART0: usize = 0x2000;

// HART threshold: PLIC_BASE + 0x201000 + (hart_id * 0x2000)
const PLIC_THRESHOLD_HART0: usize = 0x201000;

// Claim/complete: PLIC_BASE + 0x201004 + (hart_id * 0x2000)
const PLIC_CLAIM_HART0: usize = 0x201004;

#[inline(always)]
unsafe fn plic_read(addr: usize) -> u32 {
    let v: u32;
    asm!("addi t5, {a}, 0; lwu {v}, 0(t5)", v = out(reg) v, a = in(reg) addr, options(nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn plic_write(addr: usize, val: u32) {
    asm!("addi t5, {a}, 0; sw {v}, 0(t5)", v = in(reg) val, a = in(reg) addr, options(nostack, preserves_flags));
}

pub struct Plic;

impl InterruptController for Plic {
    fn init() {
        unsafe {
            // Disable all interrupt sources by setting priority to 0 for all.
            // In practice we just set the ones we care about; the rest are
            // already 0 on reset, but let's be explicit.
            for i in 1..64 {
                plic_write(PLIC_BASE + PLIC_PRIORITY_START + i * 4, 0);
            }

            // Set a non-zero priority for the interrupts we care about.
            // IRQ 1 = UART0 on QEMU virt.
            plic_write(PLIC_BASE + PLIC_PRIORITY_START + 1 * 4, 5);

            // Enable IRQ 1 for HART 0.
            // Each enable register covers 32 sources. Source 1 is in word 0, bit 1.
            plic_write(PLIC_BASE + PLIC_ENABLE_HART0, 1u32 << 1);

            // Set threshold to 0 (accept all priorities >= 1).
            plic_write(PLIC_BASE + PLIC_THRESHOLD_HART0, 0);

            common::info!("plic: riscv64 initialised @ {:#x}", PLIC_BASE);
        }
    }

    fn enable(irq: u32) {
        if irq == 0 || irq > PLIC_SOURCES as u32 {
            return;
        }
        unsafe {
            let word = ((irq - 1) / 32) as usize;
            let bit  = (irq - 1) % 32;
            let cur = plic_read(PLIC_BASE + PLIC_ENABLE_HART0 + word * 4);
            plic_write(PLIC_BASE + PLIC_ENABLE_HART0 + word * 4, cur | (1u32 << bit));
        }
    }

    fn disable(irq: u32) {
        if irq == 0 || irq > PLIC_SOURCES as u32 {
            return;
        }
        unsafe {
            let word = ((irq - 1) / 32) as usize;
            let bit  = (irq - 1) % 32;
            let cur = plic_read(PLIC_BASE + PLIC_ENABLE_HART0 + word * 4);
            plic_write(PLIC_BASE + PLIC_ENABLE_HART0 + word * 4, cur & !(1u32 << bit));
        }
    }

    fn ack(_irq: u32) {
        // Claim the interrupt: reading the claim register returns the highest-priority
        // pending interrupt for this hart and marks it as in-service.
        unsafe {
            let _claimed = plic_read(PLIC_BASE + PLIC_CLAIM_HART0);
        }
    }

    fn eoi(irq: u32) {
        // Complete: writing the IRQ number back to the claim/complete register
        // signals that the handler is done.
        unsafe {
            plic_write(PLIC_BASE + PLIC_CLAIM_HART0, irq);
        }
    }

    fn next_pending() -> Option<u32> {
        unsafe {
            let irq = plic_read(PLIC_BASE + PLIC_CLAIM_HART0);
            if irq == 0 {
                None
            } else {
                Some(irq)
            }
        }
    }
}

pub fn init() {
    <Plic as InterruptController>::init()
}
