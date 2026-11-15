/* Kernel image linker script (x86_64, UEFI handoff, identity map).
 *
 * The bootloader copies each PT_LOAD segment to its physical address
 * (`p_paddr`) and zero-fills the bss tail, so the image is linked at
 * 32 MiB on x86_64 — the value returned by `arch::x86_64::kernel_phys_base()`.
 * Addresses are physical/virtual identical (the kernel runs on the
 * UEFI identity map).
 *
 * NOTE: every custom `#[link_section]` used by the kernel (GDT/TSS,
 * IDT/IDT pointer) must be captured here — orphan sections would not
 * be part of any PT_LOAD and the firmware would never copy them.
 */
ENTRY(_start)

SECTIONS
{
    /* KERNEL_PHYS_BASE is supplied by build.rs per target architecture:
     * x86_64 0x02000000, aarch64 0x40000000, riscv64 0x84000000,
     * loongarch64 0x00100000. */
    . = KERNEL_PHYS_BASE;

    .text : ALIGN(4096) {
        *(.text .text.*)
    }

    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(4096) {
        *(.data .data.*)
        /* Custom sections used with #[link_section] (GDT/TSS, IDT). */
        *(.gdt) *(.gdt_ptr)
        *(.tss)
        *(.idt) *(.idt_ptr)
    }

    .bss (NOLOAD) : ALIGN(4096) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        __bss_end = .;
    }

    /DISCARD/ : {
        *(.comment)
        *(.note .note.*)
        *(.eh_frame .eh_frame_hdr)
    }
}
