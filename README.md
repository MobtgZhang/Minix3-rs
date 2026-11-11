# Minix3-Rust

A complete Rust reimplementation of the [Minix 3][minix3] microkernel
operating system, targeting five architectures (i386, x86_64, aarch64,
riscv64, loongarch64) and booting exclusively through UEFI.

<table>
  <tr>
    <td><img src="assets/image1.png" alt="Image 1" width="100%"></td>
    <td><img src="assets/image2.png" alt="Image 2" width="100%"></td>
  </tr>
</table>

[minix3]: https://www.minix3.org/

## Quick start

```bash
# Build for x86_64
bash build.sh x86_64

# Run in QEMU
bash tools/qemu/run.sh x86_64
```

After the build, the artifacts live in `build/<arch>/`:

```
build/x86_64/
├── system/                # System root tree
│   └── EFI/
│       ├── BOOT/BOOTX64.EFI
│       └── MINIX/
│           ├── kernel.elf
│           ├── mod01_ds
│           ├── mod02_rs
│           ├── mod03_pm
│           ├── mod04_sched
│           ├── mod05_vfs
│           ├── mod06_mib
│           ├── mod07_vm
│           ├── mod08_tty
│           ├── mod09_memory
│           ├── mod10_pfs
│           ├── mod11_mfs
│           ├── mod12_init
│           └── initramfs.cpio
├── image.iso              # UEFI bootable ISO
└── image.img              # UEFI bootable disk image
```

## Architecture overview

The project follows the Minix 3 layered process model:

| Layer | Component | Crate |
|---|---|---|
| L1 | Microkernel | `crates/kernel` |
| L2 | System servers (PM, VFS, RS, DS, SCHED, VM, MIB, init) | `crates/servers/*` |
| L3 | File systems (MFS, PFS, ProcFS) | `crates/fs/*` |
| L4 | Device drivers (PCI, ATA, TTY, clock, net, input, random, log) | `crates/drivers/*` |
| L5 | User space (init, sh, coreutils, login, getty) | `crates/userspace/*` |

## Crate map

```
source/
├── Cargo.toml                Workspace manifest
├── rust-toolchain.toml       Toolchain pinning
├── crates/
│   ├── bootloader/           UEFI .efi bootloader
│   ├── kernel/               Microkernel
│   ├── ipc/                  Shared IPC types
│   ├── libsys/               Userland syscall wrappers
│   ├── common/               Shared types (endpoint, message, error)
│   ├── servers/              User-mode system servers
│   ├── fs/                   File system servers
│   ├── drivers/              User-mode device drivers
│   └── userspace/            Init, shell, coreutils
└── tools/
    ├── build/                Build orchestration helper
    ├── isoimage/             ISO/IMG image generation
    └── qemu/                 QEMU test scripts
```

## License

MIT
