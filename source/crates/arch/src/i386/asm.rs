//! i386 inline-assembly primitives.


use core::arch::asm;

#[inline(always)]
pub unsafe fn sti() { asm!("sti", options(nomem, nostack, preserves_flags)); }
#[inline(always)]
pub unsafe fn cli() { asm!("cli", options(nomem, nostack, preserves_flags)); }
#[inline(always)]
pub fn sti_hlt() { unsafe { asm!("sti; hlt", options(nomem, nostack, preserves_flags)) } }

#[inline(always)]
pub unsafe fn save_and_cli() -> bool {
    let r: u32;
    asm!("pushfd; pop {r}; cli", r = out(reg) r, options(nostack, preserves_flags));
    (r & 0x200) != 0
}

#[inline(always)]
pub unsafe fn rdtsc() -> u64 { 0 }

#[inline(always)]
pub unsafe fn inb(p: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", out("al") v, in("dx") p, options(nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn outb(p: u16, v: u8) {
    asm!("out dx, al", in("dx") p, in("al") v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn inl(p: u16) -> u32 {
    let v: u32;
    asm!("in eax, dx", out("eax") v, in("dx") p, options(nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn outl(p: u16, v: u32) {
    asm!("out dx, eax", in("dx") p, in("eax") v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn lgdt(p: *const u8) { asm!("lgdt [{p}]", p = in(reg) p, options(preserves_flags)); }
#[inline(always)]
pub unsafe fn lidt(p: *const u8) { asm!("lidt [{p}]", p = in(reg) p, options(preserves_flags)); }
#[inline(always)]
pub unsafe fn ltr(s: u16) { asm!("ltr ax", in("ax") s, options(nomem, nostack, preserves_flags)); }

#[inline(always)]
pub unsafe fn write_cr3(v: u32) { asm!("mov cr3, {v}", v = in(reg) v, options(nostack, preserves_flags)); }
#[inline(always)]
pub unsafe fn read_cr3() -> u32 {
    let v: u32;
    asm!("mov {v}, cr3", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}
#[inline(always)]
pub unsafe fn read_cr2() -> u32 {
    let v: u32;
    asm!("mov {v}, cr2", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn invlpg(a: u32) { asm!("invlpg [{a}]", a = in(reg) a, options(nostack, preserves_flags)); }
#[inline(always)]
pub unsafe fn flush_tlb() { let cr3 = read_cr3(); write_cr3(cr3); }

#[inline(never)]
pub unsafe fn switch_context(
    prev: *mut crate::context::Context,
    next: *const crate::context::Context,
) {
    // i386 push/pop-based switch.
    asm!(
        "push ebx",
        "push ebp",
        "push esi",
        "push edi",
        "mov [{p} + 0x00], edi",
        "mov [{p} + 0x04], esi",
        "mov [{p} + 0x08], ebp",
        "mov [{p} + 0x14], ebx",
        "mov [{p} + 0x18], edx",
        "mov [{p} + 0x1C], ecx",
        "mov [{p} + 0x20], eax",
        "pushfd",
        "pop eax",
        "mov [{p} + 0x24], eax",
        "lea eax, 0f",
        "mov [{p} + 0x28], eax",
        "mov [{p} + 0x2C], esp",
        "mov edi, [{n} + 0x00]",
        "mov esi, [{n} + 0x04]",
        "mov ebp, [{n} + 0x08]",
        "mov ebx, [{n} + 0x14]",
        "mov edx, [{n} + 0x18]",
        "mov ecx, [{n} + 0x1C]",
        "mov eax, [{n} + 0x20]",
        "push dword ptr [{n} + 0x24]",
        "pop eax",
        "mov esp, [{n} + 0x2C]",
        "push dword ptr [{n} + 0x28]",
        "ret",
        "9:",
        "pop edi",
        "pop esi",
        "pop ebp",
        "pop ebx",
        p = in(reg) prev,
        n = in(reg) next,
        options(noreturn)
    );
}