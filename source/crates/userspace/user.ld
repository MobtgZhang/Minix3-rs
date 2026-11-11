/* Minix3-Rust user program linker script (x86_64).
 *
 * User programs live in PML4 entry 16 (base 0x800_0000_0000): the kernel
 * runs on the UEFI identity map occupying entry 0, and a per-process PML4
 * shares the kernel's entry-0 subtree — user mappings must never touch it.
 * The user stack sits just below 0x87FF_FFFF_F000 (kernel: USER_STACK_TOP).
 */
ENTRY(_start)

SECTIONS
{
    . = 0x80000000000;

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
