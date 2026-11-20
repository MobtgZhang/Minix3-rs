# Minix3-Rust

Minix3-Rust is an experimental Rust microkernel project inspired by [upstream MINIX 3](https://github.com/Stichting-MINIX-Research-Foundation/minix). It boots through UEFI on x86-64, AArch64, RISC-V64, and LoongArch64.

**Project status:** All four architectures boot to a userspace shell in QEMU from both a GPT disk and an El Torito UEFI ISO. The complete MINIX 3 userspace service architecture is not yet integrated. A crate being present or packaged does not mean its functionality is available at runtime.

## `uname` on Four Architectures

Each screenshot shows `uname` typed in the Minix3-Rust guest after booting its disk image. The architecture on the last output line identifies the guest, not the QEMU host.

| x86-64 | AArch64 |
| :---: | :---: |
| ![Minix3-Rust uname output: x86_64](assets/uname-x86_64.png) | ![Minix3-Rust uname output: aarch64](assets/uname-aarch64.png) |
| **RISC-V64** | **LoongArch64** |
| ![Minix3-Rust uname output: riscv64](assets/uname-riscv64.png) | ![Minix3-Rust uname output: loongarch64](assets/uname-loongarch64.png) |

## Verified Runtime

- The same QEMU TCG workload runs on all four architectures and both boot media. It covers `uinit` and `ush`, shell restart, fork/exec/wait, sleep, RAMFS file operations, and redirection of external commands.
- The fixture image uses `smoke-abi` to check descriptor limits, access modes, EOF, directory records, and child exit status. It also exercises applets, including UTF-8 arguments and input, `tar` archive handling, `gzip` round trips and invalid input, and the supported `awk` subset.
- QMP injects keyboard events to test firmware navigation and guest input independently of serial input. Guest checks cover backspace, left and right modifiers, Ctrl+C, Ctrl+U, and command and path completion. Screenshot checks compare the banner, eight-column tab stops, scrolling, and distinct UTF-8 glyphs against an x86-64 baseline captured on the same boot medium.
- The working userspace path uses the kernel's `usys` syscall implementation and RAMFS. PM, VFS, RS, VM, and other server binaries are packaged but do not form the active service chain. Current IPC uses a mailbox with source-filtered receive and retained, coalesced per-source notifications, not MINIX's synchronous send queues.

## Build and Run

Install Rust nightly with `rust-src` and the required targets, Cargo, `cpio`, Python 3, QEMU for your target architectures, and compatible UEFI firmware. The verification used `rustc 1.102.0-nightly (9c5648833 2026-11-10)`.

Run these commands from the repository root. Replace `x86_64` with `aarch64`, `riscv64`, or `loongarch64` to select another guest.

```bash
bash build.sh x86_64
QEMU_DISPLAY=gtk bash tools/qemu/run.sh x86_64

# Boot the optical image instead of the disk.
MEDIA=iso QEMU_DISPLAY=gtk bash tools/qemu/run.sh x86_64

# Build all four architectures.
bash build.sh all
```

The shared runner defaults to TCG, one vCPU, and 1 GiB of RAM. `make run` defaults to two vCPUs; override this with `SMP=1`. Starting a guest with two vCPUs does not establish that the second CPU is online. If you prefer to omit a display, use `QEMU_DISPLAY=none`. The legacy `tools/qemu/run-x86_64.sh` forwards to the shared runner.

The runner uses temporary write snapshots. Set `FIRMWARE` and, for split firmware, the matching `FIRMWARE_VARS` to override autodetection. On x86-64, `ACCEL=kvm CPU=host` selects KVM. AArch64 and RISC-V64 default to a 1024×768 virtio-gpu display; set `DISPLAY_WIDTH` and `DISPLAY_HEIGHT` to change it. LoongArch64 uses `ramfb`. The shell selects a full or compact banner based on the number of console columns, including after a shell restart.

### UEFI Menus and Keyboard

The Minix boot menu supports the arrow keys, number keys, Enter, and Esc. It uses GOP Blt for graphics and falls back to a text menu when no graphics mode is available. In QEMU, x86-64 uses PS/2; the three other guests expose a USB keyboard to the firmware and a virtio keyboard to the kernel.

To open the firmware's own boot device picker, press **F2** during the Minix menu countdown or use **Up → Enter** to select **UEFI Firmware Setup** (option 5). This requires firmware that supports booting to its setup UI. If the reboot first opens a device list, select **EFI Firmware Setup**. In setup, open **Boot Manager**, then choose the Minix disk or optical device with the arrow keys and Enter. The firmware picker selects a boot device; the Minix menu selects a boot mode.

### Build Outputs

| Path under `build/<arch>/` | Contents |
| --- | --- |
| `system/` | Staged userspace programs and EFI files |
| `initramfs.cpio` | `newc` CPIO archive without a duplicate EFI tree |
| `image.img` | GPT disk with a FAT32 EFI system partition and an empty MINIX v3 data partition |
| `image.iso` | El Torito UEFI optical image, not a hybrid USB disk image |

Use `MINIX_BUILD_DIR` to isolate build outputs and `MINIX_LOG_DIR` to direct build logs elsewhere. With `SMOKE_FIXTURES=1`, the build writes to `build/smoke/<arch>/` by default; regular images do not contain those test programs or data. All four architectures use the same staging list. Duplicate alternative programs have `coreutils-*` or `legacy-*` build target names so they cannot overwrite the selected guest applets.

The four targets build the in-tree UEFI loader. x86-64 and AArch64 produce PE32+ EFI applications directly; RISC-V64 and LoongArch64 convert statically linked ELF binaries with `source/tools/efiwrap`. Use `bash build.sh efi <arch>` to build only the loader, or `EFI_BOOTLOADER` to supply a compatible replacement. A failed image build returns a nonzero status and preserves the previous successful output.

The MINIX data partition uses 1 KiB blocks, 64-byte inodes, and 64-byte directory entries. It is not mounted as the guest root. Guest file changes are stored in RAMFS and do not survive a reboot.

## Checks and Tests

```bash
# Check every architecture and fail on warnings without suppressing them.
for arch in x86_64 aarch64 riscv64 loongarch64; do
    MINIX_CHECK_NO_WARNINGS=1 bash build.sh check "$arch" || exit 1
done

# Run host tests without starting QEMU.
cargo test --manifest-path tests/Cargo.toml --workspace
cargo test --manifest-path source/Cargo.toml -p isoimage -p efiwrap
cargo test --manifest-path source/Cargo.toml -p ucoreutils --lib

# Build ordinary images and fixture images, then run the full guest matrix.
bash build.sh all
SMOKE_FIXTURES=1 bash build.sh all
SMP=2 cargo test --manifest-path tests/Cargo.toml -p tests-integration --test guest -- --ignored --test-threads=1
```

The guest matrix checks disk and ISO workloads, the native firmware Boot Manager on both media, the compact AArch64 and RISC-V64 banner at 640×480, and the staged file list against x86-64. Test logs and screenshots go to `logs/integration-<pid>/` by default; `MINIX_SMOKE_LOG_DIR` changes the parent directory.

To run individual diagnostics:

```bash
# Run the firmware picker test from an ordinary image.
python3 tools/qemu/uefi-menu.py riscv64 --media iso --firmware-boot-picker

# Run the screenshot and guest ABI tests from a fixture image.
python3 tools/qemu/smoke.py x86_64 --media disk --timeout 145 --display
python3 tools/qemu/smoke.py aarch64 --media disk --timeout 145 --display --compare-x86

# Isolate firmware-to-loader handoff without injecting keyboard input.
SMP=2 python3 tools/qemu/uefi-menu.py riscv64 --media iso --handoff-only --timeout 40 --log-dir logs/uefi-handoff

# Boot a minimal GPT disk containing the loader, kernel, and an empty initramfs.
python3 tools/qemu/efi-boot.py aarch64
```

The menu runner also supports `--firmware-setup`, `--verbose`, `--escape-default`, and (on AArch64 and RISC-V64) `--compact-logo`. `smoke.py` offers a separate `--command-timeout` and `--repeat-sleep-keyboard 20` for repeated sleep and interrupt checks within a single boot. Use distinct `--log-dir` values when comparing runs. RISC-V64 defaults to single-threaded TCG to avoid intermittent firmware handoff stalls; `RISCV_TCG_THREAD=multi` changes the translation mode independently of the guest vCPU count.

## Scope and Roadmap

The implementation was compared against upstream MINIX commit `4db99f4012570a577414fe2a43697b2f239b699e`, focusing on kernel startup and process tables, the reincarnation server, and the MINIX v3 filesystem's on-disk layout.

1. Implement synchronous IPC, endpoint lifetimes, blocking and wakeups, and permission checks for operations such as `SENDREC`.
2. Start RS, PM, SCHED, VFS, VM, DS, filesystems, and drivers in dependency order, then route calls to these services.
3. Complete per-architecture exception handling, context switching, process isolation, user-memory access, and exec rollback. Some kernel calls still access user pointers directly; do not run untrusted programs on this prototype.
4. Connect real block transports and filesystem services. The boot image's valid partition layout does not validate the MFS service or persistent storage.
5. Replace x86 port-I/O assumptions with supported device transports on other architectures and qualify recovery, networking, permissions, SMP, and data consistency. The results above are from QEMU, not physical hardware.

## Source Layout

- `source/crates/bootloader`, `arch`, `kernel`, and `common`: UEFI loading, architecture support, the active kernel, and shared definitions.
- `source/crates/servers`, `fs`, and `drivers`: service, filesystem, and device code with varying levels of integration.
- `source/crates/userspace`: `ulib`, `uinit`, `ush`, and userspace commands.
- `source/tools/isoimage` and `source/tools/efiwrap`: boot image construction and ELF-to-PE conversion.
- `tools/qemu` and `tests`: QEMU runners, guest regressions, and host-side tests.

## License

MIT
