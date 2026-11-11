//! AArch64 PL011 UART driver.
//!
//! PL011 is a PrimeCell UART (AMBA peripheral). On the ARM Virt board
//! the UART is at physical address 0x09000000. This driver implements
//! 115200-8N1 polling output.

#![allow(dead_code)]

use core::arch::asm;

// Base address of the PL011 UART on ARM Virt.
const UART_BASE: usize = 0x0900_0000;

// PL011 register offsets
const UART_DR:     usize = 0x00; // Data register
const UART_RSR:    usize = 0x04; // Receive status / clear error
const UART_FR:     usize = 0x18; // Flag register
const UART_ILPR:   usize = 0x20; // IrDA low-power register (not used)
const UART_IBRD:   usize = 0x24; // Integer baud rate divisor
const UART_FBRD:   usize = 0x28; // Fractional baud rate divisor
const UART_LCRH:   usize = 0x2C; // Line control register
const UART_CR:     usize = 0x30; // Control register
const UART_IFLS:   usize = 0x34; // Interrupt FIFO level select
const UART_IMSC:   usize = 0x38; // Interrupt mask set/clear
const UART_RIS:    usize = 0x3C; // Raw interrupt status
const UART_MIS:    usize = 0x40; // Masked interrupt status
const UART_ICR:    usize = 0x44; // Interrupt clear register
const UART_DMACR:  usize = 0x48; // DMA control register

// Bit fields
const FR_TX_FE: u8 = 1 << 7; // Transmit FIFO empty (1 = empty)
const FR_RX_BU: u8 = 1 << 6; // Receive FIFO not empty (0 = not empty)

const LCRH_FEN: u8  = 1 << 4; // Enable FIFOs
const LCRH_WLEN8: u8 = 0b11 << 5; // 8-bit word length

const CR_UARTEN: u16 = 1 << 0;  // UART enable
const CR_TXE:    u16 = 1 << 8; // Transmit enable
const CR_RXE:    u16 = 1 << 9; // Receive enable

#[inline(always)]
unsafe fn uart_read8(addr: usize) -> u8 {
    let v: u8;
    asm!("ldrb {v:w}, [{a}]", v = out(reg) v, a = in(reg) addr, options(nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn uart_write8(addr: usize, val: u8) {
    asm!("strb {v:w}, [{a}]", v = in(reg) val, a = in(reg) addr, options(nostack, preserves_flags));
}

#[inline(always)]
unsafe fn uart_write16(addr: usize, val: u16) {
    asm!("strh {v:w}, [{a}]", v = in(reg) val, a = in(reg) addr, options(nostack, preserves_flags));
}

/// Initialise the PL011 UART at 115200-8N1.
///
/// The baud rate is set via:
///   IBRD = clk / (16 × baud)   → for 115200 with 3.6864 MHz clk: IBRD = 2
///   FBRD = round((clk % (16×baud)) × 64 / (16×baud))
///
/// With a 24 MHz clock (typical for ARM Virt):
///   IBRD = 24000000 / (16 × 115200) = 13.0208 → 13
///   FBRD = round(0.0208 × 64) = round(1.33) = 1
/// But to get 115200 exactly we need a specific clock. The commonly-quoted
/// values 1/40 work for a ~1.8432 MHz clock (IBRD=1, FBRD=40).
pub unsafe fn init() {
    // Disable the UART while programming (CR is 16-bit).
    uart_write16(UART_BASE + UART_CR, 0);

    // --- Set baud rate: 115200, assuming ~1.8432 MHz clock (IBRD=1, FBRD=40) ---
    // LCRH: write 0 to access divisor latches (must be done before setting IBRD/FBRD)
    uart_write8(UART_BASE + UART_LCRH, 0);
    uart_write16(UART_BASE + UART_IBRD, 1);   // Integer part of divisor
    uart_write16(UART_BASE + UART_FBRD, 40);  // Fractional part of divisor

    // --- Line control: 8N1, FIFO enabled ---
    uart_write8(UART_BASE + UART_LCRH, LCRH_WLEN8 | LCRH_FEN);

    // --- Disable all interrupts ---
    uart_write16(UART_BASE + UART_IMSC, 0);
    uart_write16(UART_BASE + UART_ICR, 0x7FF); // Clear all pending interrupts

    // --- Enable UART, transmitter, and receiver ---
    uart_write16(UART_BASE + UART_CR, CR_UARTEN | CR_TXE | CR_RXE);

    // Drain any stale data.
    while (uart_read8(UART_BASE + UART_FR) & FR_RX_BU) != 0 {
        let _ = uart_read8(UART_BASE + UART_DR);
    }

    common::info!("serial: aarch64 PL011 UART @ {:#x} (115200-8N1)", UART_BASE);
}

/// Write one byte to the UART. Blocks until the transmit FIFO has space.
pub unsafe fn putc(b: u8) {
    // Wait until TX FIFO is not full (TXFE bit = 1 when empty).
    while (uart_read8(UART_BASE + UART_FR) & FR_TX_FE) == 0 {
        core::hint::spin_loop();
    }
    uart_write8(UART_BASE + UART_DR, b);
}
