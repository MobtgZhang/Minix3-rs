//! x86_64 serial port driver (COM1 at 0x3F8).


use super::asm::{inb, outb};

const COM1: u16 = 0x3F8;

pub unsafe fn init() {
    outb(COM1 + 1, 0x00); // disable interrupts
    outb(COM1 + 3, 0x80); // enable DLAB
    outb(COM1 + 0, 0x03); // divisor low (38400)
    outb(COM1 + 1, 0x00); // divisor high
    outb(COM1 + 3, 0x03); // 8N1
    outb(COM1 + 2, 0xC7); // enable FIFO
    outb(COM1 + 4, 0x0B); // IRQ enabled, RTS/DSR set
}

pub unsafe fn putc(b: u8) {
    while (inb(COM1 + 5) & 0x20) == 0 {}
    outb(COM1, b);
}

pub fn getc() -> Option<u8> {
    unsafe {
        if (inb(COM1 + 5) & 0x01) == 0 {
            None
        } else {
            Some(inb(COM1))
        }
    }
}
