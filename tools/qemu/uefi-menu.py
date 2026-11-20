#!/usr/bin/env python3
"""Test visible UEFI navigation with QMP keyboard events (not serial input)."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from smoke import Qmp, capture, text_bands


LOADER_START = b"minix3-rust bootloader: starting"


def wait_until(process, timeout, stage, check):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"{stage}: QEMU exited ({process.returncode})")
        if result := check():
            return result
        time.sleep(0.05)
    raise RuntimeError(f"{stage}: timed out after {timeout:g}s")


def selection(rows):
    accent = bytes.fromhex("4a9eff")
    lines = [index for index, row in enumerate(rows) if row.count(accent) >= 4]
    return min(lines) if len(lines) >= 8 else None


def firmware_selection(rows):
    top = len(rows) // 8
    highlight = bytes(64 * 3)
    background = b"\x98\x98\x98"
    selected = [index for index, row in enumerate(rows[top:len(rows) // 2], top)
                if highlight in row and row.count(background) >= len(row) // 6]
    return min(selected) if len(selected) >= 3 else None


def compact_logo_bands(rows):
    if len(rows) != 480 or len(rows[0]) != 640 * 3:
        raise RuntimeError("expected a 640x480 guest display for the compact logo")
    bands = text_bands(rows)[-4:]
    if len(bands) != 4 or bands[0] != bands[2] or any(
        max(map(len, band)) > 15 * 14 * 3 for band in bands
    ):
        raise RuntimeError("compact logo or prompt is not contained in its visible columns")
    return bands


def check_menu(args, process, qmp, log, prefix):
    def screen(stage):
        return capture(qmp, prefix.with_name(f"{prefix.name}-{stage}.ppm"))

    def serial():
        return log.read_bytes().replace(b"\r", b"")

    def wait_for(marker, stage, offset=0):
        return wait_until(process, args.timeout, stage, lambda: marker in serial()[offset:])

    def check_kernel_keyboard():
        offset = len(serial())
        qmp.keys("u n a m e ret")
        wait_for(b"uname\n", "kernel keyboard after handoff", offset)
        wait_for(b"\nMinix3-Rust\n" + args.arch.encode() + b"\n", "kernel uname result", offset)
        return offset

    wait_for(LOADER_START, "firmware handoff to Minix loader")
    if args.handoff_only:
        return
    wait_for(b"bootloader: preparing display", "Minix loader display preparation")
    first = wait_until(process, args.timeout, "visible Minix boot menu", lambda: selection(screen("menu")))
    if b"bootloader: reading kernel.elf" in serial():
        raise RuntimeError("the boot menu must be available before reading the boot payload")
    if args.firmware_setup or args.firmware_boot_picker:
        offset = len(serial())
        if args.select_firmware_entry:
            qmp.keys("up")

            def firmware_entry_selected():
                rows = screen("menu-firmware-selected")
                row = selection(rows)
                return row is not None and row >= len(rows) * 7 // 8

            wait_until(process, 4, "UEFI Firmware Setup entry selected with Up", firmware_entry_selected)
            qmp.keys("ret")
        else:
            qmp.keys("f2")
        setup = b"Boot Maintenance Manager"
        picker = b"Please select boot device:"
        wait_until(process, args.timeout, "firmware UI after F2", lambda: any(
            marker in serial()[offset:] for marker in (setup, picker)
        ))
        if setup not in serial()[offset:]:
            wait_for(b"EFI Firmware Setup", "firmware setup option in device menu", offset)
            screen("firmware-device-menu")
            qmp.keys("ret")
        wait_for(setup, "firmware setup after F2", offset)
        wait_for(b"Select Entry", "firmware setup footer", offset)
        row = wait_until(process, args.timeout, "firmware highlighted entry",
                         lambda: firmware_selection(screen("firmware")))
        def move_down(previous, stage):
            def check():
                selected = firmware_selection(screen(stage))
                return selected if selected is not None and selected >= previous + 16 else None

            qmp.keys("down")
            return wait_until(process, 8, stage, check)

        device_row = move_down(row, "firmware-down")
        if args.firmware_boot_picker:
            move_down(device_row, "firmware-boot-manager-selected")
            menu_offset = len(serial())
            qmp.keys("ret")
            wait_for(b"Boot Manager Menu", "firmware boot option list opens on Enter", menu_offset)
            wait_until(process, args.timeout, "boot medium listed in the firmware picker", lambda: any(
                marker in serial()[menu_offset:] for marker in (b"UEFI Misc Device", b"UEFI QEMU DVD-ROM")
            ))
            wait_for(b"to exit the Boot Manager Menu.", "firmware picker instructions", menu_offset)
            screen("firmware-boot-picker")
            boot_offset = len(serial())
            qmp.keys("ret")
            wait_for(LOADER_START, "loader launched from firmware picker", boot_offset)
            wait_for(b"bootloader: preparing display", "loader display after firmware picker", boot_offset)
            wait_until(process, args.timeout, "visible Minix menu after firmware picker",
                       lambda: selection(screen("firmware-picker-minix-menu")))
            qmp.keys("ret")
            wait_for(b"root:/> ", "shell reached from firmware picker", boot_offset)
            check_kernel_keyboard()
            return
        qmp.keys("up")
        wait_until(process, 8, "firmware selection returns on Up",
                   lambda: firmware_selection(screen("firmware-up")) == row)
        return

    def moved(key, stage, lower, upper):
        qmp.keys(key)

        def check():
            current = selection(screen(stage))
            return current is not None and lower <= current - first <= upper

        wait_until(process, 4, stage, check)

    moved("down", "menu-down", 60, 90)
    moved("up", "menu-up", -2, 2)
    if b"bootloader: reading kernel.elf" in serial():
        raise RuntimeError("reading the boot payload before confirming the boot choice")
    if args.escape_default:
        moved("3", "menu-before-escape", 135, 160)
        offset = len(serial())
        qmp.keys("esc")
        wait_for(b"root:/> ", "default shell prompt after Escape", offset)
        if b"SMP disabled by command line (nosmp)" in serial():
            raise RuntimeError("Escape booted the highlighted safe mode instead of the default")
    elif args.verbose:
        moved("2", "menu-verbose", 60, 90)
        qmp.keys("ret")
        wait_for(b"DEBUG: kernel: boot command line: minix3-rust init=/sbin/init loglevel=7",
                 "verbose kernel logging")
    else:
        moved("3", "menu-safe-mode", 135, 160)
        qmp.keys("ret")
        wait_for(b"SMP disabled by command line (nosmp)", "safe mode kernel parameter")
    wait_for(b"root:/> ", "shell prompt")
    if not args.verbose and b"DEBUG: kernel: boot command line:" in serial():
        raise RuntimeError("debug logging is enabled outside verbose boot")
    if args.compact_logo:
        banner = b"\n+-------------+\n| Minix3 Rust |\n+-------------+\n\nroot:/> "
        if banner not in serial():
            raise RuntimeError("compact logo missing or malformed at the initial prompt")
        initial_bands = compact_logo_bands(screen("compact-logo"))
    offset = check_kernel_keyboard()

    if args.compact_logo:
        wait_for(b"root:/> ", "prompt after uname", offset)
        offset = len(serial())
        qmp.keys("e x i t ret")
        wait_for(banner, "compact logo after shell respawn", offset)
        if compact_logo_bands(screen("compact-respawn")) != initial_bands:
            raise RuntimeError("compact logo pixel layout changed after shell respawn")


def capture_failure(qmp, prefix):
    try:
        qmp.command("stop")
        hmp = "human-monitor-command"
        registers = qmp.command(hmp, **{"command-line": "info registers -a"})
        prefix.with_suffix(".registers").write_text(registers)
        capture(qmp, prefix.with_name(f"{prefix.name}-failure.ppm"))
        addresses = dict.fromkeys(re.findall(r"(?im)^\s*pc\s*(?:=\s*)?([\da-f]{8,16})\b", registers))
        code = [qmp.command(hmp, **{"command-line": f"x /20i 0x{max(0, int(pc, 16) - 16):x}"})
                for pc in addresses]
        if code:
            prefix.with_suffix(".instructions").write_text("\n".join(code))
    except (RuntimeError, OSError, ValueError):
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arch", choices=("x86_64", "aarch64", "riscv64", "loongarch64"))
    parser.add_argument("--media", choices=("disk", "iso"), default="disk")
    parser.add_argument("--timeout", type=float, default=60)
    parser.add_argument("--log-dir", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--handoff-only", action="store_true",
                       help="measure firmware handoff without pressing a key or waiting for the kernel")
    modes.add_argument("--firmware-setup", action="store_true")
    modes.add_argument("--firmware-boot-picker", action="store_true",
                       help="open the firmware's own Boot Manager and boot Minix from it")
    modes.add_argument("--compact-logo", action="store_true")
    modes.add_argument("--verbose", action="store_true", help="verify the verbose boot entry")
    modes.add_argument("--escape-default", action="store_true", help="verify Escape boots the default entry")
    parser.add_argument("--select-firmware-entry", action="store_true",
                        help="open firmware setup with Up and Enter instead of F2")
    args = parser.parse_args()
    if args.select_firmware_entry and not (args.firmware_setup or args.firmware_boot_picker):
        parser.error("--select-firmware-entry requires a firmware menu test")
    if not 0 < args.timeout < float("inf"):
        parser.error("--timeout must be finite and positive")
    if args.compact_logo and args.arch not in ("aarch64", "riscv64"):
        parser.error("--compact-logo requires a virtio-gpu display with configurable resolution")
    root = Path(__file__).resolve().parents[2]
    image_dir = Path(os.environ.get("MINIX_BUILD_DIR", root / "build")).resolve() / args.arch
    if not (image_dir / ("image.img" if args.media == "disk" else "image.iso")).is_file():
        parser.error(f"missing {args.media} image in {image_dir}")
    log_dir = (args.log_dir or root / "logs").resolve()
    log_dir.mkdir(parents=True, exist_ok=True)
    mode = "menu"
    if args.handoff_only:
        mode = "handoff"
    elif args.firmware_boot_picker:
        mode = "firmware-picker"
    elif args.firmware_setup:
        mode = "firmware"
    elif args.compact_logo:
        mode = "compact"
    elif args.verbose:
        mode = "verbose"
    elif args.escape_default:
        mode = "escape"
    prefix = log_dir / f"{args.arch}-{args.media}-uefi-{mode}"
    log = prefix.with_suffix(".log")
    env = {**os.environ, "MEDIA": args.media, "QEMU_DISPLAY": "none"}
    if args.compact_logo:
        env.update(DISPLAY_WIDTH="640", DISPLAY_HEIGHT="480")
    with tempfile.TemporaryDirectory(prefix="minix-qmp-") as temporary, log.open("wb") as output:
        qmp_path = Path(temporary) / "qmp"
        with subprocess.Popen(
            ["bash", str(root / "tools/qemu/run.sh"), args.arch, str(image_dir),
             "-qmp", f"unix:{qmp_path},server=on,wait=off"],
            env=env, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT,
        ) as process:
            started = time.monotonic()
            try:
                qmp = Qmp(qmp_path, time.monotonic() + 5, process)
                try:
                    check_menu(args, process, qmp, log, prefix)
                    elapsed = time.monotonic() - started
                except (RuntimeError, OSError):
                    capture_failure(qmp, prefix)
                    raise
                finally:
                    qmp.close()
            except (RuntimeError, OSError) as error:
                raise SystemExit(f"FAIL {args.arch} {args.media}: {error} (see {log})") from error
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        process.kill()
    print(f"PASS {args.arch} {args.media}: UEFI {mode} in {elapsed:.2f}s ({log})")


if __name__ == "__main__":
    main()
