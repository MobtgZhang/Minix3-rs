/* Minix3-Rust user program linker script (LoongArch64).
 *
 * User programs live in VSEG15 (canonical upper half: VA[63:48] = 0xFFFF,
 * VA[47] = 1), base 0xFFFF_8000_0000_0000.  The kernel identity-maps its own
 * memory through DMW0 (VSEG0, PLV0-only), so user VAs must NOT be in VSEG0 —
 * kernel access to user memory (argv setup, COW copies) would otherwise be
 * misdirected by the direct-map window instead of walking the page tables.
 * VSEG15 VAs miss every DMW window and translate through PGDH + hardware
 * PTW, using the shared root table the kernel installs.
 */
ENTRY(_start)

SECTIONS
{
    . = 0xFFFF800000000000;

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
