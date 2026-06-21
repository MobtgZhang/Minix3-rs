//! x86_64 inline assembly primitives. All `asm!` invocations for this ISA
//! are concentrated here so we have a single, well-audited file.


use core::arch::asm;

use crate::context::Context;

/// `STI` – set the interrupt flag.
#[inline(always)]
pub unsafe fn sti() {
    asm!("sti", options(nomem, nostack, preserves_flags));
}

/// `CLI` – clear the interrupt flag.
#[inline(always)]
pub unsafe fn cli() {
    asm!("cli", options(nomem, nostack, preserves_flags));
}

/// `STI`; `HLT` – wait for the next interrupt (used by idle loop).
#[inline(always)]
pub fn sti_hlt() {
    unsafe { asm!("sti; hlt", options(nomem, nostack, preserves_flags)) }
}

/// Push EFLAGS, clear IF, return previous IF state.
#[inline(always)]
pub unsafe fn save_and_cli() -> bool {
    let r: u64;
    asm!(
        "pushfq",
        "pop {r}",
        "cli",
        r = out(reg) r,
        options(nostack, preserves_flags)
    );
    (r & 0x200) != 0
}

/// `RDTSC` – read the time-stamp counter.
#[inline(always)]
pub unsafe fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    asm!(
        "rdtsc",
        out("eax") lo,
        out("edx") hi,
        options(nomem, nostack, preserves_flags)
    );
    ((hi as u64) << 32) | (lo as u64)
}

/// Calibrate TSC ticks per microsecond. A simple 1 ms busy wait is used
/// to estimate the value; the result is cached in a static.
pub fn tsc_per_us() -> u64 {
    use core::sync::atomic::{AtomicU64, Ordering};
    static CAL: AtomicU64 = AtomicU64::new(0);
    let cached = CAL.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let start = unsafe { rdtsc() };
    unsafe {
        asm!(
            "mov ecx, 0x0FFFFF",
            "2:",
            "loop 2b",
            options(nomem, nostack, preserves_flags)
        );
    }
    let end = unsafe { rdtsc() };
    // The 0x0FFFFF-iteration `loop` takes roughly 1 ms on a 2 GHz+ machine.
    // We assume 1 ms = 1000 us, so per_us = delta / 1000. The estimate is
    // accurate enough for boot-time `delay_us`; PM timer calibration will
    // produce a more precise value later.
    let delta = end.saturating_sub(start);
    let per_us = delta / 1000;
    if per_us > 0 {
        CAL.store(per_us, Ordering::Relaxed);
    }
    per_us
}

/// `INB` – read a byte from an I/O port.
#[inline(always)]
pub unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", out("al") v, in("dx") port, options(nostack, preserves_flags));
    v
}

/// `OUTB` – write a byte to an I/O port.
#[inline(always)]
pub unsafe fn outb(port: u16, val: u8) {
    asm!("out dx, al", in("dx") port, in("al") val, options(nostack, preserves_flags));
}

/// `INL` – read 4 bytes from an I/O port.
#[inline(always)]
pub unsafe fn inl(port: u16) -> u32 {
    let v: u32;
    asm!("in eax, dx", out("eax") v, in("dx") port, options(nostack, preserves_flags));
    v
}

/// `OUTL` – write 4 bytes to an I/O port.
#[inline(always)]
pub unsafe fn outl(port: u16, val: u32) {
    asm!("out dx, eax", in("dx") port, in("eax") val, options(nostack, preserves_flags));
}

/// `LGDT` – load the global descriptor table.
#[inline(always)]
pub unsafe fn lgdt(ptr: *const u8) {
    asm!("lgdt [{p}]", p = in(reg) ptr, options(preserves_flags));
}

/// `LIDT` – load the interrupt descriptor table.
#[inline(always)]
pub unsafe fn lidt(ptr: *const u8) {
    asm!("lidt [{p}]", p = in(reg) ptr, options(preserves_flags));
}

/// `LTR` – load the task register (TSS).
#[inline(always)]
pub unsafe fn ltr(sel: u16) {
    asm!("ltr ax", in("ax") sel, options(nomem, nostack, preserves_flags));
}

/// `CR3` write – switch the page table root.
#[inline(always)]
pub unsafe fn write_cr3(val: u64) {
    asm!("mov cr3, {}", in(reg) val, options(nostack, preserves_flags));
}

/// `CR3` read.
#[inline(always)]
pub unsafe fn read_cr3() -> u64 {
    let v: u64;
    asm!("mov {}, cr3", out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// `CR2` read (faulting address from a page fault).
#[inline(always)]
pub unsafe fn read_cr2() -> u64 {
    let v: u64;
    asm!("mov {}, cr2", out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

/// `WRMSR` – write a model-specific register.
#[inline(always)]
pub unsafe fn wrmsr(msr: u32, val: u64) {
    let lo = (val & 0xFFFF_FFFF) as u32;
    let hi = (val >> 32) as u32;
    asm!(
        "wrmsr",
        in("ecx") msr,
        in("eax") lo,
        in("edx") hi,
        options(nostack, preserves_flags)
    );
}

/// `RDMSR` – read a model-specific register.
#[inline(always)]
pub unsafe fn rdmsr(msr: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    asm!(
        "rdmsr",
        in("ecx") msr,
        out("eax") lo,
        out("edx") hi,
        options(nostack, preserves_flags)
    );
    ((hi as u64) << 32) | (lo as u64)
}

/// `INVLPG` – invalidate a single TLB entry.
#[inline(always)]
pub unsafe fn invlpg(addr: u64) {
    asm!("invlpg [{}]", in(reg) addr, options(nostack, preserves_flags));
}

/// `MOV to CR3` – invalidate the entire TLB.
#[inline(always)]
pub unsafe fn flush_tlb() {
    let cr3 = read_cr3();
    write_cr3(cr3);
}

/// Switch CPU contexts. Saves the outgoing `prev` state and restores the
/// incoming `next` state.
#[inline(never)]
pub unsafe fn switch_context(
    prev: *mut Context,
    next: *const Context,
) {
    // The order of saves and loads must match the layout of
    // `X86_64Context` in `arch::context::x86_64`.
    asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [{p} + 0x00], r15", // r15
        "mov [{p} + 0x08], r14",
        "mov [{p} + 0x10], r13",
        "mov [{p} + 0x18], r12",
        "mov [{p} + 0x20], rbp",
        "mov [{p} + 0x28], rbx",
        "mov [{p} + 0x30], r11",
        "mov [{p} + 0x38], r10",
        "mov [{p} + 0x40], r9",
        "mov [{p} + 0x48], r8",
        "mov [{p} + 0x50], rcx",
        "mov [{p} + 0x58], rdx",
        "mov [{p} + 0x60], rsi",
        "mov [{p} + 0x68], rdi",
        "mov [{p} + 0x70], rax",
        "pushfq",
        "pop rax",
        "mov [{p} + 0x78], rax", // rflags
        "lea rax, [rip + 2f]",
        "mov [{p} + 0x80], rax", // rip = label 2
        "mov [{p} + 0x88], rsp",
        "mov [{p} + 0x90], ss",
        // Restore next context
        "mov r15, [{n} + 0x00]",
        "mov r14, [{n} + 0x08]",
        "mov r13, [{n} + 0x10]",
        "mov r12, [{n} + 0x18]",
        "mov rbp, [{n} + 0x20]",
        "mov rbx, [{n} + 0x28]",
        "mov r11, [{n} + 0x30]",
        "mov r10, [{n} + 0x38]",
        "mov r9,  [{n} + 0x40]",
        "mov r8,  [{n} + 0x48]",
        "mov rcx, [{n} + 0x50]",
        "mov rdx, [{n} + 0x58]",
        "mov rsi, [{n} + 0x60]",
        "mov rdi, [{n} + 0x68]",
        "mov rax, [{n} + 0x70]",
        "push qword ptr [{n} + 0x78]", // rflags
        "pop rax",
        "mov rax, [{n} + 0x88]",       // rsp
        "mov rsp, rax",
        "mov ss,  [{n} + 0x90]",
        "push qword ptr [{n} + 0x80]", // rip
        "ret",
        "2:",
        "pop rbx",
        "pop rbp",
        "pop r12",
        "pop r13",
        "pop r14",
        "pop r15",
        p = in(reg) prev,
        n = in(reg) next,
        options(noreturn)
    );
}
