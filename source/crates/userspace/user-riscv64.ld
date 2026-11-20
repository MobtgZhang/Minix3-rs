/* Minix3-Rust user program linker script (RISC-V).
 *
 * User programs are loaded at 0x2400_0000 — a QEMU `virt` address hole
 * holding no firmware region and no kernel identity mapping: the UEFI
 * flash banks end at 0x2400_0000 and the PCIe ECAM starts at 0x3000_0000.
 * The kernel identity-maps PLIC/UART/ECAM below it and RAM (plus the
 * firmware-assigned PCI BARs, e.g. the virtio-vga VRAM aperture at
 * 0x4000_0000..0x4082_0000) everywhere else, so user mappings must stay
 * inside [0x2400_0000, 0x3000_0000) (see USER_STACK_TOP in exec.rs) — a
 * user VA colliding with a kernel identity window would let execve
 * overwrite the shared subtree's device PTEs and fault every later
 * kernel MMIO access through that address space.
 */
ENTRY(_start)

SECTIONS
{
    . = 0x24000000;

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
