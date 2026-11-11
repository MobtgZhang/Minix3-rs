#!/usr/bin/env bash
# tools/qemu/run-x86_64.sh – Launch Minix3-Rust in QEMU (x86_64).
#
# Usage:
#   tools/qemu/run-x86_64.sh [BUILD_DIR]
#
# Defaults:
#   BUILD_DIR = build/x86_64
#
# Requirements:
#   - QEMU with x86_64 support (qemu-system-x86_64)
#   - OVMF UEFI firmware (OVMF_CODE.fd)
#   - The disk image at $BUILD_DIR/image.img

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

ARCH="${1:-x86_64}"
BUILD_DIR="${2:-"$ROOT/build/$ARCH"}"

IMG="$BUILD_DIR/image.img"

if [[ ! -f "$IMG" ]]; then
    echo "error: disk image not found: $IMG" >&2
    echo "  Run: bash build.sh x86_64" >&2
    exit 1
fi

# ─── Locate OVMF firmware ─────────────────────────────────────────────────
OVMF_PATH="${OVMF:-}"
if [[ -z "$OVMF_PATH" ]]; then
    for candidate in \
        /usr/share/ovmf/OVMF_CODE.fd \
        /usr/share/edk2/ovmf/OVMF_CODE.fd \
        /usr/share/qemu/OVMF.fd \
        /usr/share/ovmf/x64/OVMF.fd \
        /usr/share/OVMF/OVMF.fd
    do
        if [[ -f "$candidate" ]]; then
            OVMF_PATH="$candidate"
            break
        fi
    done
fi

if [[ -z "$OVMF_PATH" || ! -f "$OVMF_PATH" ]]; then
    echo "warning: OVMF firmware not found." >&2
    echo "  Install edk2-ovmf or specify path:" >&2
    echo "    OVMF=/path/to/OVMF_CODE.fd $0" >&2
    echo "  Continuing without UEFI firmware (BIOS boot only)..." >&2
    OVMF_ARGS=()
else
    echo "    using OVMF: $OVMF_PATH"
    OVMF_ARGS=(
        -drive "if=pflash,format=raw,readonly=on,file=$OVMF_PATH"
    )
fi

# ─── Build QEMU arguments ─────────────────────────────────────────────────
QEMU_ARGS=(
    # Machine type.
    -machine q35

    # CPU.
    -cpu host

    # Memory and topology.
    -m 1024
    -smp 2

    # OVMF UEFI firmware.
    "${OVMF_ARGS[@]:-}"

    # Disk image (raw format).
    -drive "format=raw,file=$IMG,if=virtio"

    # Virtual GPU (driven by the userspace video driver; the UEFI boot
    # menu and kernel early console render through the same display).
    # 1024x768 so the console is readable on modern hardware.
    -device virtio-gpu-pci,resolution=1024x768

    # Virtio keyboard + mouse so the GTK display actually receives keypresses
    # (works on Q35 without needing a separate USB controller).
    -device virtio-keyboard-pci -device virtio-mouse-pci

    # Disable network (avoid ARP noise).
    -net none

    # Serial console (stdio) for boot messages and shell I/O.
    -serial stdio

    # GDB stub on TCP port 1234 (connect with: target remote :1234).
    -s

    # Visible display for the GOP menu / kernel fbcon / virtual GPU.
    # Override with DISPLAY_BACKEND=none for headless runs.
    -display "${DISPLAY_BACKEND:-gtk}"
)

echo ">>> launching Minix3-Rust in QEMU"
echo "    image:  $IMG"
echo "    OVMF:   ${OVMF_PATH:-none}"
echo "    gdb:    :1234 (connect with 'target remote :1234')"
echo ""

# Run QEMU.
exec qemu-system-x86_64 "${QEMU_ARGS[@]}"
