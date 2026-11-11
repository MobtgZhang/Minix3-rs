//! RISC-V NS16550 UART driver with SBI legacy console fallback.
//!
//! QEMU's `virt` board maps a 16550-compatible UART at `0x10000000` with a
//! **byte stride**. Register offsets match the standard 16550 layout
//! (RBR/THR/DLL at +0, IER/DLH at +1, IIR/FCR at +2, LCR at +3, LSR at +5).
//!
//! If the MMIO UART does not respond (LSR reads as `0xFF`), `putc` falls
//! back to the SBI legacy console (EID 0x01, FID 0x02), which OpenSBI
//! always provides on QEMU virt.
//!
//! # Hardware assumptions (not verified on real silicon)
//!
//! * UART base: `0x10000000`, byte stride, 16550 register layout.
//! * Input clock: 14.7456 MHz → divisor 8 for 115200 baud.

use core::ptr;

use super::sbi;

/// MMIO base address of the UART on QEMU riscv64 virt.
const UART_BASE: *mut u8 = 0x1000_0000 as *mut u8;

/// 16550 register offsets (byte stride).
const REG_RBR_THR_DLL: usize = 0;
const REG_IER_DLH: usize = 1;
const REG_IIR_FCR: usize = 2;
const REG_LCR: usize = 3;
const REG_LSR: usize = 5;

const LSR_DR: u8 = 0x01;   // data ready
const LSR_THRE: u8 = 0x20; // transmitter holding register empty

const UART_CLK_HZ: u64 = 14_745_600;
const BAUD: u64 = 115_200;

#[inline(always)]
unsafe fn reg_read(offset: usize) -> u8 {
    // Safety: UART MMIO page.
    unsafe { ptr::read_volatile(UART_BASE.add(offset)) }
}

#[inline(always)]
unsafe fn reg_write(offset: usize, val: u8) {
    // Safety: UART MMIO page.
    unsafe { ptr::write_volatile(UART_BASE.add(offset), val) }
}

/// Initialise the UART: 115200 baud, 8N1, FIFO enabled, interrupts disabled.
pub unsafe fn init() {
    reg_write(REG_IER_DLH, 0x00); // disable interrupts
    reg_write(REG_LCR, 0x80);     // DLAB = 1
    let divisor = UART_CLK_HZ / (16 * BAUD); // = 8 for 14.7456 MHz / 115200
    reg_write(REG_RBR_THR_DLL, divisor as u8);
    reg_write(REG_IER_DLH, (divisor >> 8) as u8);
    reg_write(REG_LCR, 0x03); // DLAB = 0, 8N1
    reg_write(REG_IIR_FCR, 0x07); // enable FIFOs, clear RX/TX
    common::info!(
        "serial: riscv64 NS16550 at {:#x}, {} baud (SBI fallback)",
        UART_BASE as usize,
        BAUD
    );
}

/// Send one byte. Falls back to the SBI legacy console if the MMIO UART
/// does not respond (LSR reads as all-ones).
pub unsafe fn putc(b: u8) {
    // Probe the UART: an absent device typically returns all-ones on LSR.
    if reg_read(REG_LSR) == 0xFF {
        // SBI legacy console putchar (EID 0x01, FID 0x02) as fallback.
        unsafe { sbi::console_putchar(b) };
        return;
    }
    while (reg_read(REG_LSR) & LSR_THRE) == 0 {
        core::hint::spin_loop();
    }
    reg_write(REG_RBR_THR_DLL, b);
}

/// Receive one byte if one is available; does not block.
pub fn getc() -> Option<u8> {
    unsafe {
        if (reg_read(REG_LSR) & LSR_DR) == 0 {
            None
        } else {
            Some(reg_read(REG_RBR_THR_DLL))
        }
    }
}
