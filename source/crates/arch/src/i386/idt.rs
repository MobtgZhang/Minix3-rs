//! i386 Interrupt Descriptor Table.
//!
//! Adapts the x86_64 IDT for 32-bit protected mode:
//! - 8-byte interrupt/trap gate descriptors
//! - Interrupt gates (type_attr = 0x8E) for hardware IRQs
//! - Trap gates (type_attr = 0x8F) for exceptions
//! - DPL=3 for INT 0x80 (syscall), DPL=0 for everything else

#![allow(dead_code)]

use core::mem::size_of;

use crate::interrupt::InterruptController;
use super::interrupt::I386Pic;

/// Number of IDT entries.
const IDT_ENTRIES: usize = 256;

/// i386 8-byte gate descriptor.
#[derive(Copy, Clone)]
#[repr(C, packed)]
struct IdtEntry {
    offset_low:  u16,  // Offset bits 0..15
    selector:    u16,  // Code segment selector
    _zero:      u8,   // Must be 0
    type_attr:  u8,   // Gate type + DPL + present
    offset_high: u16, // Offset bits 16..31
}

impl IdtEntry {
    /// Create a missing (null) gate.
    const fn missing() -> Self {
        Self { offset_low: 0, selector: 0, _zero: 0, type_attr: 0, offset_high: 0 }
    }

    /// Fill in a handler for this entry.
    fn set_handler(&mut self, handler: u32) {
        self.offset_low  = handler as u16;
        self.offset_high = (handler >> 16) as u16;
        self.selector   = 0x08; // kernel code segment
        self._zero      = 0;
        self.type_attr   = 0x8E; // 32-bit interrupt gate, DPL=0, present
    }

    /// Set a trap gate (different from interrupt gate: does not clear IF on entry).
    fn set_trap(&mut self, handler: u32) {
        self.offset_low  = handler as u16;
        self.offset_high = (handler >> 16) as u16;
        self.selector   = 0x08;
        self._zero      = 0;
        self.type_attr   = 0x8F; // 32-bit trap gate, DPL=0, present
    }

    /// Set a user-callable trap gate (DPL=3, e.g. INT 0x80).
    fn set_user_trap(&mut self, handler: u32) {
        self.offset_low  = handler as u16;
        self.offset_high = (handler >> 16) as u16;
        self.selector   = 0x08;
        self._zero      = 0;
        // type=0xF (32-bit trap), DPL=3 (0x60), present=1 (0x80) → 0xEF
        self.type_attr   = 0xEF;
    }
}

/// IDT pointer – passed to LIDT.
#[repr(C, packed)]
struct IdtPtr {
    limit: u16,
    base:  u32,
}

#[link_section = ".idt"]
static mut IDT: [IdtEntry; IDT_ENTRIES] = [IdtEntry::missing(); IDT_ENTRIES];

#[link_section = ".idt_ptr"]
static mut IDT_PTR: IdtPtr = IdtPtr { limit: 0, base: 0 };

// ── Exception / IRQ handlers ───────────────────────────────────────────────

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn default_handler() {
    loop { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) }
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn divide_error() {
    panic!("divide error");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn debug_exception() {
    panic!("debug exception");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn nmi_handler() {
    panic!("NMI");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn breakpoint_handler() {
    // For INT3 (BP), just return (ignore).
    core::arch::asm!("iretd", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn overflow_handler() {
    panic!("overflow");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn bounds_check_handler() {
    panic!("bounds check");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn invalid_opcode_handler() {
    panic!("invalid opcode");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn coprocessor_not_available() {
    panic!("coprocessor not available");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn double_fault_handler() {
    panic!("double fault");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn coprocessor_segment_overrun() {
    panic!("coprocessor segment overrun");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn invalid_tss_handler() {
    panic!("invalid TSS");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn segment_not_present_handler() {
    panic!("segment not present");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn stack_fault_handler() {
    panic!("stack fault");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn general_protection_fault_handler() {
    panic!("general protection fault");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn page_fault_handler() {
    let addr = super::asm::read_cr2();
    panic!("page fault at {:#x}", addr);
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn coprocessor_error_handler() {
    panic!("coprocessor error");
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq0_timer() {
    super::timer::on_tick();
    I386Pic::ack(0);
    I386Pic::eoi(0);
    core::arch::asm!("iretd", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn irq1_keyboard() {
    super::interrupt::keyboard_irq();
    I386Pic::ack(1);
    I386Pic::eoi(1);
    core::arch::asm!("iretd", options(nomem, preserves_flags));
}

#[link_section = ".text"]
#[no_mangle]
unsafe extern "C" fn syscall_handler() {
    super::syscall::syscall_entry();
    core::arch::asm!("iretd", options(nomem, preserves_flags));
}

// ── PIC initialisation (8086/PC AT dual-PIC) ────────────────────────────────

/// Send a byte to an 8259 PIC port.
unsafe fn pic_send(cmd: u16, val: u8) {
    super::asm::outb(cmd, val);
}

/// Initialise the master and slave PICs in 8086/PC AT mode.
unsafe fn pic_init() {
    // ICW1: initialise + cascade mode + ICW4 needed
    pic_send(0x20, 0x11);
    pic_send(0xA0, 0x11);

    // ICW2: interrupt vector offset (remap IRQs 0..7 to 0x20..0x27)
    pic_send(0x21, 0x20);
    // IRQs 8..15 map to 0x28..0x2F
    pic_send(0xA1, 0x28);

    // ICW3: cascade on IRQ 2 (master has IRQ2, slave cascaded to IRQ2)
    pic_send(0x21, 0x04);
    // Slave is cascaded on IRQ 2 of master
    pic_send(0xA1, 0x02);

    // ICW4: 8086/PC mode
    pic_send(0x21, 0x01);
    pic_send(0xA1, 0x01);

    // OCW1: mask all interrupts initially (enable no IRQ)
    pic_send(0x21, 0xFF);
    pic_send(0xA1, 0xFF);
}

// ── Public init ─────────────────────────────────────────────────────────────

pub unsafe fn init() {
    // Install exception handlers.
    IDT[0].set_handler(divide_error as u32);
    IDT[1].set_handler(debug_exception as u32);
    IDT[2].set_handler(nmi_handler as u32);
    IDT[3].set_trap(breakpoint_handler as u32);       // trap gate for INT3
    IDT[4].set_handler(overflow_handler as u32);
    IDT[5].set_handler(bounds_check_handler as u32);
    IDT[6].set_handler(invalid_opcode_handler as u32);
    IDT[7].set_handler(coprocessor_not_available as u32);
    IDT[8].set_handler(double_fault_handler as u32);  // trap gate with error code
    IDT[9].set_handler(coprocessor_segment_overrun as u32);
    IDT[10].set_handler(invalid_tss_handler as u32);
    IDT[11].set_handler(segment_not_present_handler as u32);
    IDT[12].set_handler(stack_fault_handler as u32);
    IDT[13].set_handler(general_protection_fault_handler as u32);
    IDT[14].set_handler(page_fault_handler as u32);
    IDT[16].set_handler(coprocessor_error_handler as u32);

    // Hardware IRQ handlers (remapped to 0x20+ by PIC).
    IDT[32].set_handler(irq0_timer as u32);
    IDT[33].set_handler(irq1_keyboard as u32);

    // INT 0x80 – system call (DPL=3 so user space can invoke it).
    IDT[0x80].set_user_trap(syscall_handler as u32);

    // Fill the rest with a default handler.
    for entry in IDT.iter_mut().skip(17) {
        if entry.type_attr == 0 {
            entry.set_handler(default_handler as u32);
        }
    }

    // Set up the IDT pointer.
    IDT_PTR.limit = (IDT.len() * size_of::<IdtEntry>() - 1) as u16;
    IDT_PTR.base  = &raw const IDT as u32;

    super::asm::lidt(&raw const IDT_PTR as *const u8);

    // Initialise the dual-PIC (master at 0x20, slave at 0xA0).
    pic_init();

    common::info!("idt: i386 IDT installed ({} entries)", IDT.len());
}
