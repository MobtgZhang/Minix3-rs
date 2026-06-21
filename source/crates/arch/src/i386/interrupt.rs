//! i386 8259 PIC interrupt controller.
//!
//! The i386 uses the standard PC/AT dual-8259 setup:
//! - Master PIC at I/O ports 0x20 (command) / 0x21 (data)
//! - Slave PIC at I/O ports 0xA0 (command) / 0xA1 (data)
//!
//! The PIC is already remapped by `idt.rs` to vectors 0x20..0x2F.

#![allow(dead_code)]

use core::arch::asm;

use crate::interrupt::InterruptController;

const PIC_MASTER_DATA: u16 = 0x21;
const PIC_SLAVE_DATA: u16 = 0xA1;

// OCW2: End-of-interrupt command (non-specific EOI).
const PIC_OCW2_EOI: u8 = 0x20;

/// Placeholder keyboard interrupt handler. Full keyboard support is provided
/// by the input server over IPC.
pub fn keyboard_irq() {}

/// Send an end-of-interrupt acknowledgement to the PIC(s).
unsafe fn send_eoi(irq: u32) {
    if irq >= 8 {
        asm!("out 0xA0, al", in("al") PIC_OCW2_EOI, options(nostack, preserves_flags));
    }
    asm!("out 0x20, al", in("al") PIC_OCW2_EOI, options(nostack, preserves_flags));
}

pub struct I386Pic;

impl InterruptController for I386Pic {
    fn init() {
        // The PIC is already initialised in 8086/PC mode by idt.rs::pic_init().
        // Here we just unmask the timer (IRQ 0) and keyboard (IRQ 1).
        unsafe {
            // Unmask IRQ 0 and IRQ 1 on master PIC (0 = enabled, 1 = masked).
            // Bits: [0]=IRQ0, [1]=IRQ1, [2]=IRQ2(cascade), [3..7]=IRQ3..7.
            // Mask all except 0,1,2: 0b11111000 = 0xF8.
            asm!(
                "in al, 0x21",
                "and al, 0xF8", // unmask IRQ 0, 1, 2
                "out 0x21, al",
                options(nostack, preserves_flags)
            );
            // Unmask all IRQ lines on the slave PIC (0 = enabled).
            // We enable the cascade (IRQ 2) so slave IRQs 8..15 reach the CPU.
            asm!(
                "in al, 0xA1",
                "and al, 0xFB", // unmask IRQ 2 (cascade)
                "out 0xA1, al",
                options(nostack, preserves_flags)
            );
            common::info!("pic: i386 8259 PIC ready (timer+keyboard unmasked)");
        }
    }

    fn enable(irq: u32) {
        if irq > 15 {
            return;
        }
        unsafe {
            let port = if irq < 8 { PIC_MASTER_DATA } else { PIC_SLAVE_DATA };
            let bit = irq % 8;
            let cur: u8;
            asm!("in {v}, {p}", v = out("al") cur, p = in("dx") port, options(nostack, preserves_flags));
            asm!("mov dx, {p}; out dx, al", v = in("al") cur & !(1u8 << bit), p = in("dx") port, options(nostack, preserves_flags));
        }
    }

    fn disable(irq: u32) {
        if irq > 15 {
            return;
        }
        unsafe {
            let port = if irq < 8 { PIC_MASTER_DATA } else { PIC_SLAVE_DATA };
            let bit = irq % 8;
            let cur: u8;
            asm!("in {v}, {p}", v = out("al") cur, p = in("dx") port, options(nostack, preserves_flags));
            asm!("mov dx, {p}; out dx, al", v = in("al") cur | (1u8 << bit), p = in("dx") port, options(nostack, preserves_flags));
        }
    }

    fn ack(irq: u32) {
        // Acknowledgement is done in eoi() via send_eoi.
        // On 8259 PIC, EOI doubles as acknowledgement.
        unsafe { send_eoi(irq) }
    }

    fn eoi(irq: u32) {
        unsafe { send_eoi(irq) }
    }

    fn next_pending() -> Option<u32> {
        // Read the in-service register (ISR) to find the highest-priority
        // interrupt currently being handled. OCW3 with bit 5 set = read ISR.
        unsafe {
            // Send OCW3 to master: read ISR register.
            asm!("in al, 0x20", out("al") _, options(nostack, preserves_flags));
            let isr: u8;
            asm!(
                "mov al, 0x0B", // OCW3: read ISR
                "out 0x20, al",
                "in al, 0x20",
                v = out("al") isr,
                options(nostack, preserves_flags)
            );
            if isr != 0 {
                return Some(isr.trailing_zeros());
            }
        }
        None
    }
}
