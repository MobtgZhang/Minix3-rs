//! AArch64 GICv2 driver.
//!
//! Implements the ARM Generic Interrupt Controller v2 (GIC-400) using
//! memory-mapped I/O at a configurable base address. Default is 0x8000000
//! (GIC Distributor) and 0x8010000 (GIC CPU Interface).

#![allow(dead_code)]

use core::arch::asm;

use crate::interrupt::InterruptController;

/// Base address of the GIC Distributor (GICD).
const GICD_BASE: usize = 0x0800_0000;
/// Base address of the GIC CPU Interface (GICC).
const GICC_BASE: usize = 0x0801_0000;

// GICD registers (relative to GICD_BASE)
const GICD_CTLR: usize = 0x000;
const GICD_TYPER: usize = 0x004;
const GICD_ISENABLER: usize = 0x100;
const GICD_ICENABLER: usize = 0x180;
const GICD_IPRIORITYR: usize = 0x400;

// GICC registers (relative to GICC_BASE)
const GICC_CTLR: usize = 0x000;
const GICC_PMR: usize = 0x004;
const GICC_IAR: usize = 0x00C;
const GICC_EOIR: usize = 0x010;

#[inline(always)]
unsafe fn gic_read(addr: usize) -> u32 {
    let v: u32;
    asm!("ldr {v:w}, [{a}]", v = out(reg) v, a = in(reg) addr, options(nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn gic_write(addr: usize, val: u32) {
    asm!("str {v:w}, [{a}]", v = in(reg) val, a = in(reg) addr, options(nostack, preserves_flags));
}

pub struct GicV2;

impl InterruptController for GicV2 {
    fn init() {
        unsafe {
            // Disable the distributor during setup.
            gic_write(GICD_BASE + GICD_CTLR, 0);

            // Read number of ITLines to confirm the GIC is present.
            let typer = gic_read(GICD_BASE + GICD_TYPER);
            let itlines = (typer & 0x1F) as usize;
            common::info!("gicv2: GICD TYPER = {:#x}, ITLines = {}", typer, itlines);

            // Set priority 0xA0 for SPIs 0..31 (irq numbers 32..63).
            // GICD_IPRIORITYR is a array of 8-bit priority values, one per IRQ.
            // SPIs start at 32.
            for irq in 0..32 {
                let reg_offset = GICD_IPRIORITYR + ((32 + irq) / 4) * 4;
                let shift = ((32 + irq) % 4) * 8;
                let mask = 0xFFu32 << shift;
                let cur = gic_read(GICD_BASE + reg_offset);
                gic_write(GICD_BASE + reg_offset, (cur & !mask) | ((0xA0u32 as u32) << shift));
            }

            // Enable all SPIs 0..31 via GICD_ISENABLER (set bits to enable).
            // Each set-register is 32 bits wide; writing 1 enables the corresponding IRQ.
            gic_write(GICD_BASE + GICD_ISENABLER + 0, 0xFFFF_FFFFu32 as u32);

            // Enable the distributor.
            // Bit 0 = EnableGrp0 (secure), Bit 1 = EnableGrp1 (non-secure).
            gic_write(GICD_BASE + GICD_CTLR, 0x03);

            // Enable the CPU interface: enable group 0 and 1, set priority mask to 0xFF.
            gic_write(GICC_BASE + GICC_CTLR, 0x01);
            gic_write(GICC_BASE + GICC_PMR, 0xFF);

            common::info!("gicv2: initialised (dist @ {:#x}, cpu @ {:#x})", GICD_BASE, GICC_BASE);
        }
    }

    fn enable(irq: u32) {
        // SPI range on GICv2: 32..1019.
        if irq < 32 {
            return;
        }
        let reg_offset = GICD_ISENABLER + ((irq / 32) as usize) * 4;
        let bit = irq % 32;
        unsafe {
            gic_write(GICD_BASE + reg_offset, 1u32 << bit);
        }
    }

    fn disable(irq: u32) {
        if irq < 32 {
            return;
        }
        let reg_offset = GICD_ICENABLER + ((irq / 32) as usize) * 4;
        let bit = irq % 32;
        unsafe {
            // Writing 1 to ICENABLER disables the IRQ.
            gic_write(GICD_BASE + reg_offset, 1u32 << bit);
        }
    }

    fn ack(_irq: u32) {
        // Reading GICC_IAR acknowledges the interrupt and returns the IRQ number.
        unsafe {
            let _ = gic_read(GICC_BASE + GICC_IAR);
        }
    }

    fn eoi(irq: u32) {
        // Writing the IRQ number to GICC_EOIR signals end-of-interrupt.
        unsafe {
            gic_write(GICC_BASE + GICC_EOIR, irq);
        }
    }

    fn next_pending() -> Option<u32> {
        unsafe {
            let iar = gic_read(GICC_BASE + GICC_IAR);
            // The hardware returns 1023 (0x3FF) when no interrupt is pending.
            let irq = iar & 0x3FF;
            if irq < 1020 {
                Some(irq)
            } else {
                None
            }
        }
    }
}

pub fn init() {
    <GicV2 as InterruptController>::init()
}

// --- Raw GICC/GICD accessors for the exception-vector IRQ path. ---

/// Acknowledge the current interrupt: reads GICC_IAR and returns the IRQ
/// number (0..1019); 1023 means spurious (nothing pending).
#[inline(always)]
pub unsafe fn irq_ack() -> u32 {
    gic_read(GICC_BASE + GICC_IAR) & 0x3FF
}

/// Signal end-of-interrupt for `irq` (must follow a matching `irq_ack`).
#[inline(always)]
pub unsafe fn irq_eoi(irq: u32) {
    gic_write(GICC_BASE + GICC_EOIR, irq);
}

/// Disable one interrupt line in the distributor (IRQ storm protection).
#[inline(always)]
pub unsafe fn irq_disable_line(irq: u32) {
    let reg_offset = GICD_ICENABLER + ((irq / 32) as usize) * 4;
    gic_write(GICD_BASE + reg_offset, 1u32 << (irq % 32));
}
