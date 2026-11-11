//! LoongArch LS7A 16550-compatible UART driver.
//!
//! QEMU's `loongarch` virt board exposes a 16550-compatible UART (LS7A
//! style) at MMIO address `0x1FE001E0` with a **byte stride** (consecutive
//! byte offsets, unlike the stride-4 MMIO UARTs found on some other
//! platforms).
//!
//! # Hardware assumptions (not verified on real silicon)
//!
//! * UART base address: `0x1FE001E0`, 8 byte-wide registers at offsets
//!   0..7 matching the standard 16550 register layout (RBR/THR/DLL, IER/DLH,
 //!   IIR/FCR, LCR, MCR, LSR, MSR, SPR).
//! * Input clock: 14.7456 MHz (the classic 16550 reference clock), which
//!   yields an exact divisor of 8 for 115200 baud. QEMU does not document
//!   the LS7A UART clock for the virt machine; if the real clock differs the
//!   baud rate will be off accordingly.
//! * The UART is always present; there is no firmware console fallback on
//!   LoongArch.

use core::ptr;

/// MMIO base address of the LS7A-compatible UART on QEMU loongarch virt.
const UART_BASE: *mut u8 = 0x1FE001E0 as *mut u8;

/// 16550 register offsets (byte stride).
const REG_RBR_THR_DLL: usize = 0;
const REG_IER_DLH: usize = 1;
const REG_IIR_FCR: usize = 2;
const REG_LCR: usize = 3;
#[allow(dead_code)]
const REG_MCR: usize = 4;
const REG_LSR: usize = 5;

/// Line Status Register: data ready (receiver buffer has a byte).
const LSR_DR: u8 = 0x01;
/// Line Status Register: transmitter holding register empty (ready to send).
const LSR_THRE: u8 = 0x20;

/// UART input clock in Hz.
const UART_CLK_HZ: u64 = 14_745_600;
/// Target baud rate.
const BAUD: u64 = 115_200;

#[inline(always)]
unsafe fn reg_read(offset: usize) -> u8 {
    // Safety: `UART_BASE + offset` is the UART's MMIO register page.
    unsafe { ptr::read_volatile(UART_BASE.add(offset)) }
}

#[inline(always)]
unsafe fn reg_write(offset: usize, val: u8) {
    // Safety: `UART_BASE + offset` is the UART's MMIO register page.
    unsafe { ptr::write_volatile(UART_BASE.add(offset), val) }
}

/// Initialise the UART: 115200 baud, 8N1, FIFO enabled, interrupts disabled.
pub unsafe fn init() {
    reg_write(REG_IER_DLH, 0x00); // disable all UART interrupts
    reg_write(REG_LCR, 0x80);     // DLAB = 1: access divisor latches
    let divisor = UART_CLK_HZ / (16 * BAUD); // = 8 for 14.7456 MHz / 115200
    reg_write(REG_RBR_THR_DLL, divisor as u8);
    reg_write(REG_IER_DLH, (divisor >> 8) as u8);
    reg_write(REG_LCR, 0x03);     // DLAB = 0, 8 data bits, no parity, 1 stop
    reg_write(REG_IIR_FCR, 0x07); // enable FIFOs, clear RX and TX FIFOs
    common::info!(
        "serial: loongarch64 LS7A UART at {:#x}, {} baud",
        UART_BASE as usize,
        BAUD
    );
}

/// Send one byte. Blocks until the transmitter holding register is empty.
pub unsafe fn putc(b: u8) {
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
