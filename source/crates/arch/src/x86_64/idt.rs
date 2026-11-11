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

    /// Interrupt gate callable from ring 3 (DPL = 3) — used for the
    /// `int 0x80` syscall gate.
    fn set_user_gate(&mut self, handler: u64) {
        self.offset_low = handler as u16;
        self.offset_mid = (handler >> 16) as u16;
        self.offset_high = (handler >> 32) as u32;
        self.selector = 0x08;
        self.type_attr = 0xEF; // present, 64-bit, DPL 3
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
unsafe extern "C" fn exc0_handler() {
    super::serial::putc(b'#');
    super::serial::putc(b'0');
    super::serial::putc(b'\n');
    loop { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) }
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn exc1_handler() {
    super::serial::putc(b'#');
    super::serial::putc(b'1');
    super::serial::putc(b'\n');
    loop { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) }
}

#[inline]
unsafe fn print_hex(v: u64) {
    for i in (0..16).rev() {
        let d = ((v >> (i * 4)) & 0xF) as u8;
        super::serial::putc(if d < 10 { b'0' + d } else { b'a' + d - 10 });
    }
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn exc6_handler() {
    let rax: u64;
    let rip: u64;
    let cs: u64;
    let rflags: u64;
    let rsp: u64;
    let ss: u64;
    core::arch::asm!(
        "mov {rax}, [rsp]",
        "mov {rip}, [rsp + 8]",
        "mov {cs}, [rsp + 16]",
        "mov {rflags}, [rsp + 24]",
        "mov {rsp}, [rsp + 32]",
        "mov {ss}, [rsp + 40]",
        rax = out(reg) rax, rip = out(reg) rip, cs = out(reg) cs,
        rflags = out(reg) rflags, rsp = out(reg) rsp, ss = out(reg) ss,
        options(nostack));
    super::serial::putc(b'#');
    super::serial::putc(b'6');
    super::serial::putc(b' ');
    super::serial::putc(b'r');
    super::serial::putc(b'i');
    super::serial::putc(b'p');
    super::serial::putc(b'=');
    print_hex(rip);
    super::serial::putc(b' ');
    super::serial::putc(b'c');
    super::serial::putc(b's');
    super::serial::putc(b'=');
    print_hex(cs);
    super::serial::putc(b' ');
    super::serial::putc(b'r');
    super::serial::putc(b'a');
    super::serial::putc(b'x');
    super::serial::putc(b'=');
    print_hex(rax);
    super::serial::putc(b' ');
    super::serial::putc(b'r');
    super::serial::putc(b's');
    super::serial::putc(b'p');
    super::serial::putc(b'=');
    print_hex(rsp);
    super::serial::putc(b' ');
    super::serial::putc(b's');
    super::serial::putc(b's');
    super::serial::putc(b'=');
    print_hex(ss);
    super::serial::putc(b' ');
    super::serial::putc(b'r');
    super::serial::putc(b'f');
    super::serial::putc(b'l');
    super::serial::putc(b'=');
    print_hex(rflags);
    super::serial::putc(b'\n');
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
    // IRQ1 arrives through the 8259 PIC: EOI both the PIC (so the line
    // is re-armed) and the LAPIC.
    super::asm::outb(0x20, 0x20);
    <Lapic as InterruptController>::ack(1);
    <Lapic as InterruptController>::eoi(1);
    core::arch::asm!("iretq", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq14() {
    // ATA primary arrives through the PIC: EOI it as well.
    super::asm::outb(0x20, 0x20);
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
    IDT[0].set_handler(exc0_handler as *const () as u64);
    IDT[1].set_handler(exc1_handler as *const () as u64);
    IDT[6].set_handler(exc6_handler as *const () as u64);
    IDT[8].set_handler(double_fault_handler as *const () as u64);
    IDT[13].set_handler(gpf_handler as *const () as u64);
    // Page faults go through the full-save stub so ring-3 demand paging,
    // COW and stack growth are resolvable instead of panicking.
    IDT[14].set_handler(super::usermode::page_fault_entry as *const () as u64);
    // Timer / keyboard keep volatile registers when interrupting ring 3.
    IDT[32].set_handler(super::usermode::irq0_entry as *const () as u64);
    IDT[33].set_handler(super::usermode::irq1_entry as *const () as u64);
    IDT[46].set_handler(irq14 as *const () as u64);
    // The syscall gate: reachable from ring 3 (int 0x80).
    IDT[0x80].set_user_gate(super::usermode::user_syscall_entry as *const () as u64);
    // Placeholder IPI vectors (registered for real once SMP lands) so a
    // stray IPI cannot triple-fault the machine.
    IDT[0xE0].set_handler(irq_dispatch as *const () as u64);
    IDT[0xE1].set_handler(irq_dispatch as *const () as u64);
    IDT[0xE2].set_handler(irq_dispatch as *const () as u64);

    IDT_PTR.limit = (IDT_ENTRIES * size_of::<IdtEntry>() - 1) as u16;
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
