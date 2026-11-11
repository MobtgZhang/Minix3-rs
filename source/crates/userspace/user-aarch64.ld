/* Minix3-Rust user program linker script (AArch64).
 *
 * User programs are loaded at 0x4000_0000 (the AArch64 RAM base). The kernel
 * runs at higher addresses using the upper-half identity window; user space
 * occupies the lower half mapped through TTBR0_EL1.
 */
ENTRY(_start)

SECTIONS
{
    . = 0x40000000;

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
