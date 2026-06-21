//! x86_64 Interrupt Descriptor Table.
//!
//! Handlers are extern "C" functions whose bodies are emitted by the
//! linker from the `#[link_section = ".text"]` blocks below. They
//! acknowledge the PIC and dispatch to the high-level interrupt
//! service routines in [`super::interrupt`] and [`super::timer`].


use core::mem::size_of;

use super::interrupt::Lapic;
use super::timer;
use crate::interrupt::InterruptController;

const IDT_ENTRIES: usize = 256;

#[derive(Copy, Clone)]
#[repr(C, packed)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

impl IdtEntry {
    const fn missing() -> Self {
        Self {
            offset_low: 0, selector: 0, ist: 0, type_attr: 0,
            offset_mid: 0, offset_high: 0, reserved: 0,
        }
    }

    fn set_handler(&mut self, handler: u64) {
        self.offset_low = handler as u16;
        self.offset_mid = (handler >> 16) as u16;
        self.offset_high = (handler >> 32) as u32;
        self.selector = 0x08;
        self.type_attr = 0x8E;
        self.ist = 0;
        self.reserved = 0;
    }
}

#[repr(C, packed)]
struct IdtPtr {
    limit: u16,
    base: u64,
}

#[link_section = ".idt"]
static mut IDT: [IdtEntry; IDT_ENTRIES] = [IdtEntry::missing(); IDT_ENTRIES];

#[link_section = ".idt_ptr"]
static mut IDT_PTR: IdtPtr = IdtPtr { limit: 0, base: 0 };

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn default_handler() {
    loop { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) }
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq0() {
    timer::on_tick();
    <Lapic as InterruptController>::ack(0);
    <Lapic as InterruptController>::eoi(0);
    core::arch::asm!("iretq", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq1() {
    super::interrupt::keyboard_irq();
    <Lapic as InterruptController>::ack(1);
    <Lapic as InterruptController>::eoi(1);
    core::arch::asm!("iretq", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq14() {
    <Lapic as InterruptController>::ack(14);
    <Lapic as InterruptController>::eoi(14);
    core::arch::asm!("iretq", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn page_fault_handler() {
    let addr = super::asm::read_cr2();
    panic!("page fault at {:#x}", addr);
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn double_fault_handler() { panic!("double fault"); }

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn gpf_handler() { panic!("general protection fault"); }

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq_dispatch() {
    core::arch::asm!("iretq", options(nomem, preserves_flags));
}

pub unsafe fn init() {
    IDT[0].set_handler(default_handler as u64);
    IDT[1].set_handler(default_handler as u64);
    IDT[6].set_handler(default_handler as u64);
    IDT[8].set_handler(double_fault_handler as u64);
    IDT[13].set_handler(gpf_handler as u64);
    IDT[14].set_handler(page_fault_handler as u64);
    IDT[32].set_handler(irq0 as u64);
    IDT[33].set_handler(irq1 as u64);
    IDT[46].set_handler(irq14 as u64);
    IDT[0x80].set_handler(super::syscall::syscall_entry as u64);

    IDT_PTR.limit = (IDT.len() * size_of::<IdtEntry>() - 1) as u16;
    IDT_PTR.base = &raw const IDT as u64;
    super::asm::lidt(&raw const IDT_PTR as *const u8);

    super::asm::outb(0x20, 0x11);
    super::asm::outb(0xA0, 0x11);
    super::asm::outb(0x21, 0x20);
    super::asm::outb(0xA1, 0x28);
    super::asm::outb(0x21, 0x04);
    super::asm::outb(0xA1, 0x02);
    super::asm::outb(0x21, 0x01);
    super::asm::outb(0xA1, 0x01);
    super::asm::outb(0x21, 0x00);
    super::asm::outb(0xA1, 0x00);
    super::asm::outb(0x21, 0x00);
    super::asm::outb(0xA1, 0x00);
}
