//! i386 Programmable Interval Timer (PIT) driver.
//!
//! The PIT (Intel 8253/8254) has three independent 16-bit counters.
//! Counter 0 is connected to IRQ 0 and is used as the system tick timer.
//! The PIT runs at a base frequency of 1.193182 MHz (or 14.31818 MHz / 12).
//!
//! We configure counter 0 in mode 3 (square wave generator) for a configurable
//! interrupt rate. The divisor must be a 16-bit value: divisor = 1193182 / HZ.

#![allow(dead_code)]

use super::asm::{inb, outb};
use crate::timer as arch_timer;

// I/O ports for the PIT (x86 PC/AT)
const PIT_CH0_DATA: u16 = 0x40; // Counter 0 data port (read/write)
const PIT_CH1_DATA: u16 = 0x41; // Counter 1 (typically not used)
const PIT_CH2_DATA: u16 = 0x42; // Counter 2 (used for PC speaker)
const PIT_CMD:       u16 = 0x43; // Mode/command register

// PIT command register bits
// Bits 7-6: Select counter (00=counter 0, 01=counter 1, 10=counter 2, 11=read-back)
// Bits 5-4: Read/write format (00=latch, 01=LSB only, 10=MSB only, 11=LSB then MSB)
// Bits 3-1: Mode (000=mode 0, 001=mode 1, x10=mode 2, x11=mode 3, 100=mode 4, 101=mode 5)
// Bit 0: BCD (0=binary, 1=BCD, we always use binary)

/// Select counter 0, LSB then MSB, mode 3 (square wave), binary.
const PIT_CMD_COUNTER0: u8 = 0x36; // 0b00110110

/// Target interrupt rate in Hz.
const HZ: u64 = 100;

/// Base frequency of the PIT in Hz (Quartz crystal = 14.31818 MHz, divided by 12).
const PIT_FREQ_HZ: u64 = 1_193_182;

/// Minimum divisor (for maximum frequency).
const MIN_DIVISOR: u16 = 1;
/// Maximum divisor (16-bit, for minimum frequency).
const MAX_DIVISOR: u16 = 0xFFFF;

/// Initialise PIT counter 0 to generate interrupts at `HZ` Hz.
pub unsafe fn init() {
    // Compute the divisor: divisor = PIT_FREQ_HZ / HZ
    let divisor = (PIT_FREQ_HZ / HZ) as u16;

    // Sanity check.
    if divisor < MIN_DIVISOR || divisor > MAX_DIVISOR {
        common::warn!(
            "PIT: requested HZ={} gives divisor={}, clamping to {}",
            HZ, divisor,
            if divisor < MIN_DIVISOR { MIN_DIVISOR } else { MAX_DIVISOR }
        );
    }

    let div = divisor.clamp(MIN_DIVISOR, MAX_DIVISOR);

    // Send the command byte to select counter 0, lobyte/hibyte, mode 3.
    outb(PIT_CMD, PIT_CMD_COUNTER0);

    // Write the divisor LSB then MSB.
    outb(PIT_CH0_DATA, (div & 0xFF) as u8);
    outb(PIT_CH0_DATA, ((div >> 8) & 0xFF) as u8);

    common::info!(
        "timer: i386 PIT initialised (divisor={}, rate={} Hz, target={} Hz)",
        div,
        PIT_FREQ_HZ / (div as u64),
        HZ
    );
}

/// Called from the IRQ 0 handler.
pub fn on_tick() {
    arch_timer::tick();
}

/// Set the timer to fire at a one-shot interval (divisor = `ticks`).
pub unsafe fn set_one_shot(ticks: u16) {
    outb(PIT_CMD, 0x30); // counter 0, lobyte/hibyte, mode 0 (interrupt on terminal count)
    outb(PIT_CH0_DATA, (ticks & 0xFF) as u8);
    outb(PIT_CH0_DATA, ((ticks >> 8) & 0xFF) as u8);
}

/// Read the current counter 0 value without disturbing the running timer.
pub unsafe fn read_counter() -> u16 {
    // Latch counter 0 value.
    outb(PIT_CMD, 0x00);
    let lo = inb(PIT_CH0_DATA) as u16;
    let hi = inb(PIT_CH0_DATA) as u16;
    hi << 8 | lo
}
