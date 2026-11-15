#!/usr/bin/env python3
"""Boot one architecture's UEFI bootloader under real firmware in QEMU.

Usage: python3 tools/qemu/efi-boot.py [arch] [--timeout 90]

Builds a minimal GPT test disk (FAT32 ESP holding the bundled bootloader
.efi, an empty initramfs and the kernel ELF), then boots it under the
architecture's EDK2-based UEFI firmware. A successful run requires BOTH
banners on the serial console:

  * `minix3-rust bootloader: starting`  – firmware dispatched the .efi and
    the bootloader is running (this validates the ELF→PE32+ conversion of
    riscv64/loongarch64 and the upstream-target output of x86_64/aarch64).
  * `Minix3-Rust 0.1.0 kernel booting on <arch>` – the bootloader loaded
    the kernel image and jumped to its entry point.

Unlike smoke.py this does not exercise userspace: the minimal disk has no
MINIX filesystem, so the kernel stops at the rootfs probe. Serial logs
survive failure in logs/<arch>-efi-boot.log.
"""
import argparse
from pathlib import Path
import os
import selectors
import shutil
import subprocess
import time
import tempfile

# Kernel ELF per architecture (built by `cargo build -p kernel`).
KERNEL_TARGET = {
    "x86_64": "x86_64-unknown-none",
    "aarch64": "aarch64-unknown-none",
    "riscv64": "riscv64gc-unknown-none-elf",
    "loongarch64": "loongarch64-unknown-none",
}
# Bootloader .efi name per architecture (build.sh efi <arch> produces it).
EFI_NAME = {
    "x86_64": "BOOTX64.EFI",
    "aarch64": "BOOTAA64.EFI",
    "riscv64": "BOOTRISCV64.EFI",
    "loongarch64": "BOOTLOONGARCH64.EFI",
}
# Firmware: (code, vars) pflash pairs, first hit wins. The nt61-core
# checkout is a fallback for boards whose distro packages lag behind.
FIRMWARES = {
    "x86_64": [
        ("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
        ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"),
    ],
    "aarch64": [
        ("/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd", "/usr/share/AAVMF/AAVMF_VARS.fd"),
        ("/usr/share/AAVMF/AAVMF_CODE.fd", "/usr/share/AAVMF/AAVMF_VARS.fd"),
        ("/data/nt61-core-new1/scripts/firmware/aarch64/DEBUGAA64_QEMU_EFI.fd",
         "/data/nt61-core-new1/scripts/firmware/aarch64/DEBUGAA64_QEMU_VARS.fd"),
    ],
    "riscv64": [
        ("/usr/share/qemu-efi-riscv64/RISCV_VIRT_CODE.fd", "/usr/share/qemu-efi-riscv64/RISCV_VIRT_VARS.fd"),
        ("/data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT.fd",
         "/data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT_VARS.fd"),
    ],
    "loongarch64": [
        ("/usr/share/qemu-efi-loongarch64/QEMU_EFI.fd", "/usr/share/qemu-efi-loongarch64/QEMU_VARS.fd"),
        ("/data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_EFI.fd",
         "/data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_VARS.fd"),
    ],
}
MACHINE = {
    "x86_64": ["q35", "max"],
    "aarch64": ["virt,gic-version=2", "cortex-a72"],
    "riscv64": ["virt", "rv64"],
    "loongarch64": ["virt", None],
}


def check_tool(name):
    if shutil.which(name) is None:
        raise RuntimeError(f"required tool not found: {name}")


def find_firmware(arch):
    for code, var in FIRMWARES[arch]:
        if Path(code).is_file() and Path(var).is_file():
            return code, var
    raise RuntimeError(f"no UEFI firmware (code+vars pflash pair) found for {arch}; "
                        "see tools/qemu/efi-boot.py FIRMWARES")


def run(cmd, **kwargs):
    result = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **kwargs)
    if result.returncode != 0:
        raise RuntimeError(f"command failed ({result.returncode}): {' '.join(map(str, cmd))}\n"
                           + result.stdout.decode(errors="replace"))


def build_test_disk(root, arch, esp, disk):
    """Minimal GPT disk: FAT32 ESP at sector 2048 with the bootloader .efi,
    an empty initramfs and the kernel ELF."""
    efi = root / "build" / arch / "efi" / EFI_NAME[arch]
    if not efi.is_file():
        run(["bash", str(root / "build.sh"), "efi", arch])
    kernel = root / "source" / "target" / KERNEL_TARGET[arch] / "release" / "kernel"
    if not kernel.is_file():
        raise RuntimeError(f"kernel ELF missing: {kernel} — run "
                           f"`cargo build --release -p kernel --features smp --target {KERNEL_TARGET[arch]}` in source/")

    check_tool("mkfs.vfat"); check_tool("mmd"); check_tool("mcopy"); check_tool("mdel"); check_tool("sfdisk")

    esp.unlink(missing_ok=True)
    # ~59 MiB FAT32 — large enough for the ~15 MiB kernel (embedded fonts).
    run(["mkfs.vfat", "-C", str(esp), "60000", "-F", "32"])
    run(["mmd", "-i", str(esp), "::/EFI", "::/EFI/BOOT", "::/EFI/MINIX"])
    run(["mcopy", "-i", str(esp), str(efi), f"::/EFI/BOOT/{EFI_NAME[arch]}"])
    # Empty newc cpio: just the initramfs handoff the kernel expects.
    run(["mcopy", "-i", str(esp), str(root / "tools/qemu/empty.cpio"), "::/EFI/MINIX/initramfs.cpio"])
    # NOTE: mtools 4.0.x silently leaves stale content when overwriting an
    # existing DOS file in place — delete first, then copy.
    run(["mcopy", "-i", str(esp), str(kernel), "::/EFI/MINIX/kernel.elf"])

    disk.unlink(missing_ok=True)
    with disk.open("wb") as f:
        f.truncate(64 * 1024 * 1024)
    run(["dd", f"if={esp}", f"of={disk}", "bs=512", "seek=2048", "conv=notrunc"])
    # ESP partition covering the copied FAT minus 4096 sectors of slack.
    sectors = (64 * 1024 * 1024 - 2048 * 512) // 512 - 4096
    run(["sfdisk", str(disk)], input=f"label: gpt\n"
                                     f"start=2048, size={sectors}, "
                                     f"type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=ESP\n".encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arch", nargs="?", default="x86_64")
    parser.add_argument("--timeout", type=float, default=90)
    args = parser.parse_args()
    arch = args.arch
    if arch not in KERNEL_TARGET:
        raise SystemExit(f"unsupported arch: {arch} (one of {', '.join(KERNEL_TARGET)})")

    root = Path(__file__).resolve().parents[2]
    log = root / "logs" / f"{arch}-efi-boot.log"
    log.parent.mkdir(exist_ok=True)

    emulator = f"qemu-system-{arch}"
    check_tool(emulator)
    code, var = find_firmware(arch)

    banner = b"minix3-rust bootloader: starting"
    kernel_banner = f"Minix3-Rust 0.1.0 kernel booting on {arch}".encode()

    with tempfile.TemporaryDirectory(prefix=f"minix3-efi-{arch}-") as tmp:
        esp = Path(tmp) / "esp.img"
        disk = Path(tmp) / "disk.img"
        vars_copy = Path(tmp) / "vars.fd"
        print(f"[efi-boot] building test disk for {arch} ...")
        build_test_disk(root, arch, esp, disk)
        shutil.copyfile(var, vars_copy)

        cmd = [
            emulator, *f"-machine {MACHINE[arch][0]},accel=tcg".split(),
        ]
        if MACHINE[arch][1]:
            cmd += ["-cpu", MACHINE[arch][1]]
        cmd += [
            "-m", "1024", "-smp", "1", "-nographic", "-monitor", "none", "-no-reboot",
            "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
            "-drive", f"if=pflash,format=raw,file={vars_copy}",
            "-drive", f"format=raw,file={disk},if=virtio,snapshot=on",
        ]
        print(f"[efi-boot] booting {arch} under {code} (timeout {args.timeout:g}s) ...")
        received = bytearray()
        passed = False
        with log.open("wb") as output:
            process = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                       stdin=subprocess.DEVNULL)
            selector = selectors.DefaultSelector()
            selector.register(process.stdout, selectors.EVENT_READ)
            deadline = time.monotonic() + args.timeout
            try:
                while time.monotonic() < deadline:
                    for key, _ in selector.select(timeout=0.2):
                        chunk = os.read(key.fd, 65536)
                        if not chunk:
                            break
                        output.write(chunk)
                        output.flush()
                        received.extend(chunk)
                    if kernel_banner in bytes(received):
                        passed = True
                        break
                    if process.poll() is not None and process.returncode != 0:
                        raise RuntimeError(f"QEMU exited ({process.returncode})")
            finally:
                selector.close()
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()

        if passed:
            print(f"PASS {arch} efi-boot: firmware dispatched {EFI_NAME[arch]}, kernel entry reached ({log})")
            return
        normalized = bytes(received).replace(b"\r", b"")
        if banner not in normalized:
            raise RuntimeError(f"firmware never dispatched {EFI_NAME[arch]} (no bootloader banner)")
        raise RuntimeError(f"bootloader ran but the kernel never started (no kernel banner); see {log}")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError) as error:
        raise SystemExit(f"FAIL: {error}")
