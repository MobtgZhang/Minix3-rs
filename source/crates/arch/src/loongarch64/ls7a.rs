//! LoongArch LS7A southbridge interrupt controller (EXTIOI).
//!
//! Minimal driver for the LS7A interrupt controller on QEMU's `loongarch`
//! virt board. The LS7A exposes memory-mapped interrupt registers; the exact
//! register block is not documented in the QEMU source tree, so this driver
//! assumes the classic LS7A layout below. All behaviour that depends on the
//! silicon is clearly marked as an assumption.
//!
//! # Hardware assumptions (not verified on real silicon)
//!
//! * LS7A interrupt-controller MMIO base: `0x1FE00100`.
//!   Offset 0x00: IRQ enable set, 0x04: IRQ enable clear,
//!   0x08: IRQ pending (read), 0x0C: pending clear (write), one bit per IRQ.
//! * Up to 32 IRQ lines; IRQ 0 is the cascade/timer wire used by the virt
//!   board, UART is on IRQ 1 (typical PC/AT-like wiring).

use core::ptr;

use crate::interrupt::InterruptController;

/// LS7A interrupt controller MMIO base (assumed).
///
/// QEMU's `loongarch` **virt** board does not implement an EXTIOI register
/// block at this address — device interrupts there go through the CPU's
/// built-in EI controller instead. Touching the address raises #ADE, so all
/// EXTIOI access is gated behind [`EXTIOI_PRESENT`] (false until a board
/// that actually exposes the block is supported).
const LS7A_INT_BASE: *mut u32 = 0x1FE00100 as *mut u32;

/// Whether the EXTIOI register block is actually present. QEMU virt: no.
const EXTIOI_PRESENT: bool = false;

/// Register offsets (32-bit stride).
const REG_IRQ_ENABLE_SET: usize = 0x00;
const REG_IRQ_ENABLE_CLEAR: usize = 0x04;
const REG_IRQ_PENDING: usize = 0x08;
const REG_IRQ_PENDING_CLEAR: usize = 0x0C;

#[inline(always)]
unsafe fn irq_read(offset: usize) -> u32 {
    // Safety: LS7A INTCTL MMIO page.
    unsafe { ptr::read_volatile(LS7A_INT_BASE.add(offset)) }
}

#[inline(always)]
unsafe fn irq_write(offset: usize, val: u32) {
    // Safety: LS7A INTCTL MMIO page.
    unsafe { ptr::write_volatile(LS7A_INT_BASE.add(offset), val) }
}

pub struct Ls7a;

impl InterruptController for Ls7a {
    fn init() {
        if !EXTIOI_PRESENT {
            common::info!("ls7a: EXTIOI register block absent on this board; skipping init");
            return;
        }
        unsafe {
            // Mask all IRQs first, then clear any stale pending state.
            irq_write(REG_IRQ_ENABLE_CLEAR, 0xFFFF_FFFF);
            irq_write(REG_IRQ_PENDING_CLEAR, 0xFFFF_FFFF);
            // Enable the wires used by QEMU loongarch virt: timer (IRQ 0)
            // and the UART (IRQ 1). Other lines stay masked until explicitly
            // enabled via `enable()`.
            irq_write(REG_IRQ_ENABLE_SET, 0x0000_0003);
            common::info!("ls7a: loongarch64 LS7A interrupt controller initialised");
        }
    }

    fn enable(irq: u32) {
        if irq >= 32 || !EXTIOI_PRESENT {
            return;
        }
        unsafe {
            irq_write(REG_IRQ_ENABLE_SET, 1u32 << irq);
        }
    }

    fn disable(irq: u32) {
        if irq >= 32 || !EXTIOI_PRESENT {
            return;
        }
        unsafe {
            irq_write(REG_IRQ_ENABLE_CLEAR, 1u32 << irq);
        }
    }

    fn ack(irq: u32) {
        // On the LS7A the pending bit doubles as the interrupt acknowledgement:
        // writing the pending-clear register acknowledges the line.
        if irq >= 32 || !EXTIOI_PRESENT {
            return;
        }
        unsafe {
            irq_write(REG_IRQ_PENDING_CLEAR, 1u32 << irq);
        }
    }

    fn eoi(irq: u32) {
        // LS7A is EOI-less: pending-clear (ack above) is sufficient.
        let _ = irq;
    }

    fn next_pending() -> Option<u32> {
        if !EXTIOI_PRESENT {
            return None;
        }
        unsafe {
            let pending = irq_read(REG_IRQ_PENDING) & irq_read(REG_IRQ_ENABLE_SET);
            if pending != 0 {
                return Some(pending.trailing_zeros());
            }
        }
        None
    }
}

pub fn init() {
    <Ls7a as InterruptController>::init();
}

pub fn shutdown() -> ! {
    loop { core::hint::spin_loop() }
}
