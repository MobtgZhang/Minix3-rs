//! x86_64 LAPIC / PIC interrupt controller.
//!
//! This module provides the interrupt controller implementation for x86_64,
//! including LAPIC configuration for SMP support.

use super::asm::{rdmsr, wrmsr};

/// LAPIC register offsets
const LAPIC_ID: usize = 0x20;
const LAPIC_VERSION: usize = 0x30;
const LAPIC_TASK_PRIORITY: usize = 0x80;
const LAPIC_EOI: usize = 0xB0;
const LAPIC_SPURIOUS_VECTOR: usize = 0xF0;
const LAPIC_LVT_TIMER: usize = 0x320;
const LAPIC_TIMER_DIVIDE: usize = 0x3E0;
const LAPIC_TIMER_INITIAL_COUNT: usize = 0x380;
const LAPIC_ICR_LOW: usize = 0x300;
const LAPIC_ICR_HIGH: usize = 0x310;

/// LAPIC enable flag
const LAPIC_ENABLE: u32 = 0x800;

/// IPI vectors for SMP
pub const SMP_SCHED_VECTOR: u8 = 0xE0;
pub const SMP_TLB_VECTOR: u8 = 0xE1;
pub const SMP_HALT_VECTOR: u8 = 0xE2;

/// IPI delivery modes
#[derive(Debug, Clone, Copy)]
pub enum IpiDelivery {
    Fixed = 0,
    LowPriority = 1,
    SMI = 2,
    NMI = 4,
    INIT = 5,
    Startup = 6,
    ExtINT = 7,
}

pub fn keyboard_irq() {
    // Forward to the input driver via IPC; full implementation is in
    // the drivers/input server.
}

pub fn disk_irq() {
    // Forward to the ATA driver.
}

pub struct Lapic;

impl Lapic {
    /// Get LAPIC base address from MSR
    pub fn get_base() -> u64 {
        // Read IA32_APIC_BASE MSR (0x1B)
        let base = unsafe { rdmsr(0x1B) };
        base & 0xFFFF_FFFFF_000
    }

    /// Read LAPIC register (reg is the MMIO offset, e.g. LAPIC_ID).
    pub fn read(reg: usize) -> u32 {
        let base = Self::get_base();
        if base == 0 {
            return 0;
        }
        unsafe {
            core::ptr::read_volatile((base + (reg as u64 & !0xF)) as *const u32)
        }
    }

    /// Write LAPIC register
    pub fn write(reg: usize, value: u32) {
        let base = Self::get_base();
        if base == 0 {
            return;
        }
        unsafe {
            core::ptr::write_volatile((base + reg as u64) as *mut u32, value);
        }
    }

    /// Get LAPIC ID
    pub fn get_id() -> u8 {
        ((Self::read(LAPIC_ID) >> 24) & 0xFF) as u8
    }

    /// Get LAPIC version
    pub fn get_version() -> u8 {
        (Self::read(LAPIC_VERSION) & 0xFF) as u8
    }

    /// Check if BSP
    pub fn is_bsp() -> bool {
        let base = Self::get_base();
        (base & 0x100) != 0
    }

    /// Enable LAPIC with proper SMP configuration
    pub fn enable() {
        let base = Self::get_base();
        if base == 0 {
            return;
        }

        // Enable LAPIC via MSR - set the enable bit
        let msr_val = base | 0x800;
        unsafe {
            wrmsr(0x1B, msr_val);
        }

        // Set spurious interrupt vector
        let spurious = 0xFF | LAPIC_ENABLE;
        Self::write(LAPIC_SPURIOUS_VECTOR, spurious);

        // Clear task priority to allow all interrupts
        Self::write(LAPIC_TASK_PRIORITY, 0);

        // Send EOI to clear any pending state
        Self::write(LAPIC_EOI, 0);
    }

    /// Send EOI (End of Interrupt)
    pub fn send_eoi() {
        Self::write(LAPIC_EOI, 0);
    }

    /// Send IPI to a specific CPU
    pub fn send_ipi(apic_id: u8, vector: u8, delivery: IpiDelivery) {
        // Wait for any previous IPI to complete
        while Self::read(LAPIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }

        // Set destination
        let high = (apic_id as u32) << 24;
        Self::write(LAPIC_ICR_HIGH, high);

        // Set command with delivery mode
        let delivery_mode = match delivery {
            IpiDelivery::Fixed => 0x0000_0000u32,
            IpiDelivery::INIT => 0x0000_0500u32,
            IpiDelivery::Startup => 0x0000_0600u32,
            _ => 0x0000_0000u32,
        };

        // Fixed delivery, physical destination
        let low = delivery_mode | (vector as u32);
        Self::write(LAPIC_ICR_LOW, low);

        // Wait for delivery
        while Self::read(LAPIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }
    }

    /// Configure timer for one-shot mode
    pub fn configure_timer(vector: u8, initial_count: u32) {
        // Set divide configuration (divide by 1)
        Self::write(LAPIC_TIMER_DIVIDE, 0x0B);

        // Set LVT for one-shot mode
        Self::write(LAPIC_LVT_TIMER, 0x20000 | (vector as u32));

        // Set initial count
        Self::write(LAPIC_TIMER_INITIAL_COUNT, initial_count);
    }

    /// Stop the timer
    pub fn stop_timer() {
        let lvt = Self::read(LAPIC_LVT_TIMER);
        Self::write(LAPIC_LVT_TIMER, lvt | 0x10000);
        Self::write(LAPIC_TIMER_INITIAL_COUNT, 0);
    }
}

impl crate::interrupt::InterruptController for Lapic {
    fn init() {
        // Disable all 8259 interrupts initially
        unsafe {
            super::asm::outb(0x21, 0xFF);
            super::asm::outb(0xA1, 0xFF);
        }

        // Enable LAPIC for SMP
        Self::enable();
    }

    fn enable(irq: u32) {
        unsafe {
            if irq < 8 {
                let mask = super::asm::inb(0x21);
                super::asm::outb(0x21, mask & !(1u8 << irq));
            } else if irq < 16 {
                let mask = super::asm::inb(0xA1);
                super::asm::outb(0xA1, mask & !(1u8 << (irq - 8)));
            }
        }
    }

    fn disable(irq: u32) {
        unsafe {
            if irq < 8 {
                let mask = super::asm::inb(0x21);
                super::asm::outb(0x21, mask | (1u8 << irq));
            } else if irq < 16 {
                let mask = super::asm::inb(0xA1);
                super::asm::outb(0xA1, mask | (1u8 << (irq - 8)));
            }
        }
    }

    fn ack(_irq: u32) {}

    fn eoi(_irq: u32) {
        Lapic::send_eoi();
    }

    fn next_pending() -> Option<u32> { None }
}

/// Additional SMP-related functions
impl Lapic {
    /// Get current CPU's APIC ID
    pub fn current_apic_id() -> u8 {
        Self::get_id()
    }

    /// Get current CPU number (from APIC ID)
    pub fn current_cpu() -> u32 {
        Self::get_id() as u32
    }

    /// Check if running on BSP
    pub fn is_current_bsp() -> bool {
        Self::is_bsp()
    }

    /// Send scheduler IPI to a CPU
    pub fn send_sched_ipi(cpu_id: u32) {
        // Get APIC ID for CPU (assumes direct mapping for now)
        Self::send_ipi(cpu_id as u8, SMP_SCHED_VECTOR, IpiDelivery::Fixed);
    }

    /// Send TLB shootdown IPI to a CPU
    pub fn send_tlb_ipi(cpu_id: u32) {
        Self::send_ipi(cpu_id as u8, SMP_TLB_VECTOR, IpiDelivery::Fixed);
    }

    /// Send INIT IPI to a CPU
    pub fn send_init_ipi(cpu_id: u32) {
        Self::send_ipi(cpu_id as u8, 0, IpiDelivery::INIT);
    }

    /// Send INIT-SIPI-SIPI sequence to start an AP
    pub fn start_ap(apic_id: u8, vector: u8) -> bool {
        // Send INIT IPI
        Self::send_ipi(apic_id, 0, IpiDelivery::INIT);

        // Wait 10ms
        for _ in 0..100_000 {
            unsafe { core::arch::asm!("pause", options(nostack)); }
        }

        // Send first STARTUP IPI
        Self::send_ipi(apic_id, vector, IpiDelivery::Startup);

        // Wait 200us
        for _ in 0..2000 {
            unsafe { core::arch::asm!("pause", options(nostack)); }
        }

        // Send second STARTUP IPI
        Self::send_ipi(apic_id, vector, IpiDelivery::Startup);

        // Wait 200us
        for _ in 0..2000 {
            unsafe { core::arch::asm!("pause", options(nostack)); }
        }

        true
    }
}
