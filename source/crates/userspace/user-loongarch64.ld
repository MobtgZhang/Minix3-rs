/* Minix3-Rust user program linker script (LoongArch64).
 *
 * User programs are loaded at 0x0010_0000 (the LoongArch kernel phys base,
 * which is inside the DMW1 direct-mapped window). The kernel runs at
 * 0x8000_0000_0000_0000 (DMW1); user space is mapped through PGDL/PGDH.
 */
ENTRY(_start)

SECTIONS
{
    . = 0x100000;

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
