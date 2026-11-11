/* Minix3-Rust user program linker script (RISC-V).
 *
 * User programs are loaded at 0x8000_0000 (the RISC-V RAM base). The kernel
 * runs in the upper-half window (0xFFFF_FFC0_0000_0000); user space is
 * mapped through Sv48 satp.
 */
ENTRY(_start)

SECTIONS
{
    . = 0x80000000;

    .text : ALIGN(4096) {
        *(.text .text.*)
    }

    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(4096) {
        *(.data .data.*)
        *(.got .got.*)
        *(.got.plt .got.plt.*)
    }

    .bss (NOLOAD) : ALIGN(4096) {
        *(.bss .bss.*)
        *(COMMON)
    }

    /DISCARD/ : {
        *(.eh_frame .eh_frame.* .note .note.* .comment .debug*)
    }
}
