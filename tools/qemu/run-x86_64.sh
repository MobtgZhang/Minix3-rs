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

    # Disable network (avoid ARP noise).
    -net none

    # Serial console (stdio) for boot messages and shell I/O.
    -serial stdio

    # GDB stub on TCP port 1234 (connect with: target remote :1234).
    -s

    # No display – use -serial stdio for all I/O.
    -display none
)

echo ">>> launching Minix3-Rust in QEMU"
echo "    image:  $IMG"
echo "    OVMF:   ${OVMF_PATH:-none}"
echo "    gdb:    :1234 (connect with 'target remote :1234')"
echo ""

# Run QEMU.
exec qemu-system-x86_64 "${QEMU_ARGS[@]}"
