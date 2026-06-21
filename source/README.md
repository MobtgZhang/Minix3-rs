# Minix3-Rust

A complete Rust reimplementation of the Minix 3 microkernel operating system, targeting `i386`, `x86_64`, `aarch64`, `riscv64`, and `loongarch64`. All architectures boot via UEFI (no legacy BIOS).

## Architecture Overview

This project follows the Minix 3 layered process model:

| Layer | Component | Crate |
|---|---|---|
| L1 | Microkernel (IPC, scheduling, MM, syscalls) | `crates/kernel` |
| L2 | System servers (PM, VFS, RS, DS, SCHED, VM, MIB) | `crates/servers/*` |
| L3 | File systems (MFS, PFS, ProcFS) | `crates/fs/*` |
| L4 | Device drivers (PCI, ATA, TTY, clock, net, input) | `crates/drivers/*` |
| L5 | User space (init, sh, coreutils) | `crates/userspace/*` |

## Building

```bash
# Build for a specific architecture
./build.sh x86_64

# Build every supported architecture
./build.sh all

# Clean build artifacts
./build.sh clean

# Quick syntax / type check for a single architecture
./build.sh check x86_64

# Rebuild only the ISO/IMG (assumes ELF binaries are already built)
./build.sh iso x86_64

# Output
build/x86_64/system/        # System root (UEFI + kernel + servers + drivers)
build/x86_64/image.iso      # UEFI bootable ISO
build/x86_64/image.img      # UEFI bootable disk image
```

Supported architectures: `i386`, `x86_64`, `aarch64`, `riscv64`, `loongarch64`.

## Implementation status

| Layer | Component | Status |
|---|---|---|
| **Kernel** | Memory management (frame allocator, kernel heap, copy_from/to_user) | ✅ done |
| | Process table + round-robin scheduler + context switch | ✅ done |
| | IPC (send / receive / sendrec / sendnb / notify) | ✅ done |
| | System calls (30+ syscalls, copy_from_user, vmctl, etc.) | ✅ done |
| | Per-process page tables (scaffold) | ✅ done |
| **libsys** | Real IPC wrappers using `arch::current::userland::syscall` | ✅ done |
| | Kernel-call helpers (`kernel_call`, `getsysinfo`, endpoints) | ✅ done |
| | Env parsing (scaffold) | 🟡 partial |
| **Servers** | PM (fork/exec/exit/wait/kill/getuid/setuid) | ✅ done |
| | VFS (open/close/read/write/lseek/mount/umount/getdents) | ✅ done |
| | RS (RS_UP/RS_HEARTBEAT/RS_INIT/RS_DOWN/RS_FORK/RS_EXEC) | ✅ done |
| | DS (publish/subscribe/retrieve/delete) | ✅ done |
| | SCHED (start/stop/nice/getnice) | ✅ done |
| | VM (mmap/munmap/mprotect/brk/remap) | ✅ done |
| | MIB (read/write/getinfo) | ✅ done |
| | IS (dump PM/VFS/VM/VM/RS) | ✅ done |
| **Drivers** | PCI (bus enumeration via ports 0xCF8/0xCFC on x86) | ✅ done |
| | ATA (open/close/transfer/geometry) | ✅ done |
| | TTY (read/write/ioctl) | ✅ done |
| | Input (PS/2 scancode buffer) | ✅ done |
| | Clock (gettime/uptime/boottime/settime) | ✅ done |
| | Net (e1000/virtio scaffold + stat) | 🟡 partial |
| | Random (xorshift PRNG) | ✅ done |
| | Klog (write/read/clear/setsink) | ✅ done |
| **File systems** | MFS v3 (mount/lookup/read/write/readdir/stat) | ✅ done |
| | PFS (named pipes) | ✅ done |
| | ProcFS (lookup/read/readdir) | ✅ done |
| | ISOFS (placeholder) | 🟡 stub |
| | Ext2 (placeholder) | 🟡 stub |
| **Userspace** | init (mount + spawn getty + spawn shell) | ✅ done |
| | sh (REPL with `ls/ps/uname/help/exit/reboot`) | ✅ done |
| | login (prompt + exec shell) | ✅ done |
| | getty (open tty + exec login) | ✅ done |
| | coreutils (cat/ls/mkdir/mount/ps) | ✅ done |
| **Bootloader** | UEFI scaffold (banner, future: load ELF, exit_boot_services) | 🟡 partial |
| **Build** | build.sh (clean/all/check/iso) | ✅ done |
| **QEMU** | tools/qemu/run.sh | 🟡 partial |

### Cross-compile matrix

| Target | cargo check | bootloader | build.sh |
|---|---|---|---|
| `x86_64-unknown-none` + `x86_64-unknown-uefi` | ✅ | ✅ | ✅ |
| `aarch64-unknown-none` + `aarch64-unknown-uefi` | ✅ | ✅ | ✅ |
| `i686-unknown-uefi` (i386) | ✅ | ✅ | ✅ |
| `riscv64gc-unknown-none-elf` (riscv64) | ✅ | 🟡 | ✅ |
| `loongarch64-unknown-none` | ✅ | 🟡 | ✅ |

## Layout

```
source/
├── Cargo.toml                Workspace manifest
├── rust-toolchain.toml       Toolchain pinning
├── crates/
│   ├── bootloader/           UEFI .efi bootloader
│   ├── kernel/               Microkernel
│   ├── ipc/                  Shared IPC types
│   ├── libsys/               Userland syscall wrappers (libminix replacement)
│   ├── common/               Shared types (endpoint, message, etc.)
│   ├── servers/              User-mode system servers
│   ├── fs/                   File system servers
│   ├── drivers/              User-mode device drivers
│   └── userspace/            Init, shell, coreutils
├── tools/
│   ├── build/                Build orchestration
│   ├── isoimage/             ISO/IMG image generation
│   └── qemu/                 QEMU test scripts
└── config/                   Image layout configuration

build/<arch>/                 Build artifacts
references/minix/             Upstream Minix 3 source (reference only)
```

## Testing

```bash
# Run in QEMU (x86_64)
./tools/qemu/run-x86_64.sh
```

## License

MIT License - see [LICENSE](LICENSE) for details.
