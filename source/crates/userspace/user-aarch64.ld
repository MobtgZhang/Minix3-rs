/* Minix3-Rust user program linker script (AArch64).
 *
 * User programs are loaded at 0x1000_0000 — BELOW the RAM identity window.
 * The kernel image itself is loaded at the RAM base 0x4000_0000 and the
 * kernel identity-maps all of RAM [0x4000_0000, 0x8000_0000) through the
 * shared page-table root, so user mappings must never land inside that
 * window: map_single_page() walking a user VA into the shared tree would
 * otherwise replace the kernel's own identity-map PTEs and free the kernel's
 * frames. 0x1000_0000 sits in L1[0]->L2[16], unused by the kernel (MMIO/ECAM
 * live at L2 idx 72 and 495..510), and below USER_STACK_TOP (0x3FFF_F000).
 */
ENTRY(_start)

SECTIONS
{
    . = 0x10000000;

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
