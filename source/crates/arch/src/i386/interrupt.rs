//! i386 8259 PIC interrupt controller.
//!
//! The i386 uses the standard PC/AT dual-8259 setup:
//! - Master PIC at I/O ports 0x20 (command) / 0x21 (data)
//! - Slave PIC at I/O ports 0xA0 (command) / 0xA1 (data)
//!
//! The PIC is already remapped by `idt.rs` to vectors 0x20..0x2F.

#![allow(dead_code)]

use core::sync::atomic::{AtomicU8, Ordering};

use crate::interrupt::InterruptController;

use super::asm::{inb, outb};

const PIC_MASTER_CMD: u16 = 0x20;
const PIC_MASTER_DATA: u16 = 0x21;
const PIC_SLAVE_CMD: u16 = 0xA0;
const PIC_SLAVE_DATA: u16 = 0xA1;

// OCW2: End-of-interrupt command (non-specific EOI).
const PIC_OCW2_EOI: u8 = 0x20;
// OCW3: read In-Service Register.
const PIC_OCW3_READ_ISR: u8 = 0x0B;

// PS/2 keyboard scancode queue, mirrored from the x86_64 design: the IRQ1
// handler reads the scancode from the keyboard data port (0x60) and enqueues
// it here; the input driver (or poller) drains it with [`pop_scancode`].
static KBD_QUEUE: [AtomicU8; 16] = [const { AtomicU8::new(0) }; 16];
static KBD_HEAD: AtomicU8 = AtomicU8::new(0);
static KBD_TAIL: AtomicU8 = AtomicU8::new(0);

/// IRQ1 handler: acknowledge the 8259A and fetch the scancode from the
/// keyboard controller. Reading the PS/2 data port also clears the "output
/// buffer full" condition that asserted IRQ1.
pub fn keyboard_irq() {
    // Read the scancode from the keyboard data port. This acknowledges the
    // keyboard controller (clears output-buffer-full) and de-asserts IRQ1.
    let scancode = unsafe { inb(0x60) };

    // Enqueue (drop if full).
    let head = KBD_HEAD.load(Ordering::Relaxed);
    let tail = KBD_TAIL.load(Ordering::Relaxed);
    let next = tail.wrapping_add(1);
    if next != head {
        KBD_QUEUE[tail as usize].store(scancode, Ordering::Relaxed);
        KBD_TAIL.store(next, Ordering::Relaxed);
    }

    // Acknowledge IRQ1 at the master 8259 (EOI is also sent by irq1_keyboard
    // in idt.rs; a non-specific EOI here is idempotent).
    unsafe { outb(PIC_MASTER_CMD, PIC_OCW2_EOI) };
}

/// Pop a scancode from the queue, if any.
pub fn pop_scancode() -> Option<u8> {
    let head = KBD_HEAD.load(Ordering::Relaxed);
    let tail = KBD_TAIL.load(Ordering::Relaxed);
    if head == tail {
        return None;
    }
    let scancode = KBD_QUEUE[head as usize].load(Ordering::Relaxed);
    KBD_HEAD.store(head.wrapping_add(1), Ordering::Relaxed);
    Some(scancode)
}

/// Send an end-of-interrupt acknowledgement to the PIC(s).
unsafe fn send_eoi(irq: u32) {
    if irq >= 8 {
        unsafe { outb(PIC_SLAVE_CMD, PIC_OCW2_EOI) };
    }
    unsafe { outb(PIC_MASTER_CMD, PIC_OCW2_EOI) };
}

pub struct I386Pic;

impl InterruptController for I386Pic {
    fn init() {
        // The PIC is already initialised in 8086/PC mode by idt.rs::pic_init().
        // Here we just unmask the timer (IRQ 0) and keyboard (IRQ 1).
        unsafe {
            // Mask all except IRQ 0, 1, 2 (cascade): 0b11111000 = 0xF8.
            let mask = inb(PIC_MASTER_DATA);
            outb(PIC_MASTER_DATA, mask & 0xF8);
            // Unmask the cascade (IRQ 2) on the slave so IRQs 8..15 propagate.
            let smask = inb(PIC_SLAVE_DATA);
            outb(PIC_SLAVE_DATA, smask & 0xFB);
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
            let mask = inb(port);
            outb(port, mask & !(1u8 << bit));
        }
    }

    fn disable(irq: u32) {
        if irq > 15 {
            return;
        }
        unsafe {
            let port = if irq < 8 { PIC_MASTER_DATA } else { PIC_SLAVE_DATA };
            let bit = irq % 8;
            let mask = inb(port);
            outb(port, mask | (1u8 << bit));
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
        // Read the In-Service Registers: write OCW3, then read the data port.
        unsafe {
            outb(PIC_MASTER_CMD, PIC_OCW3_READ_ISR);
            let isr = inb(PIC_MASTER_DATA);
            if isr != 0 {
                return Some(isr.trailing_zeros());
            }
            outb(PIC_SLAVE_CMD, PIC_OCW3_READ_ISR);
            let isr = inb(PIC_SLAVE_DATA);
            if isr != 0 {
                return Some(8 + isr.trailing_zeros());
            }
        }
        None
    }
}
