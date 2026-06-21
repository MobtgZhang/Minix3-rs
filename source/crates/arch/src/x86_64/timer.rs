//! x86_64 PIT (Programmable Interval Timer).


use super::asm::{inb, outb};
use crate::timer as arch_timer;

const PIT_CH0: u16 = 0x40;
const PIT_CMD: u16 = 0x43;
const HZ: u64 = 100;

pub unsafe fn init() {
    // Channel 0, low/high byte, square wave, mode 3.
    outb(PIT_CMD, 0x36);
    let divisor = (1_193_182u32 / HZ as u32) as u16;
    outb(PIT_CH0, (divisor & 0xFF) as u8);
    outb(PIT_CH0 + 0, (divisor >> 8) as u8);
    common::info!("timer: PIT @ {} Hz", HZ);
}

/// Called from the IRQ0 handler in `idt.rs`.
pub fn on_tick() {
    arch_timer::tick();
}
