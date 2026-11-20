#!/usr/bin/env bash
# UEFI QEMU runner. TCG is the default so this also works without /dev/kvm.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ARCH="${1:-x86_64}"
BUILD_DIR="${2:-${MINIX_BUILD_DIR:-$ROOT/build}/$ARCH}"
MEDIA="${MEDIA:-disk}"
SMP="${SMP:-1}"
extra=("${@:3}")
display="${QEMU_DISPLAY:-}"
if [[ -z "$display" ]]; then
    if [[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" && -t 0 ]]; then
        display=gtk
    else
        display=none
    fi
fi

choose_firmware() {
    if [[ -n "${FIRMWARE:-}" ]]; then
        [[ -f "$FIRMWARE" ]] || { echo "Firmware not found: $FIRMWARE" >&2; exit 1; }
        return
    fi
    local candidate
    for candidate in "$@"; do
        if [[ -f "$candidate" ]]; then FIRMWARE="$candidate"; return; fi
    done
    echo "UEFI firmware not found for $ARCH; set FIRMWARE=/absolute/path" >&2
    exit 1
}

choose_firmware_vars() {
    if [[ -n "${FIRMWARE_VARS:-}" ]]; then
        [[ -f "$FIRMWARE_VARS" ]] || { echo "Firmware vars not found: $FIRMWARE_VARS" >&2; exit 1; }
        return
    fi
    local candidate
    for candidate in "$@"; do
        if [[ -f "$candidate" ]]; then
            FIRMWARE_VARS="$candidate"
            return
        fi
    done
    echo "UEFI firmware vars not found for $ARCH; set FIRMWARE_VARS=/absolute/path" >&2
    exit 1
}

devices=()
case "$ARCH" in
    x86_64)
        FIRMWARE="${FIRMWARE:-${X86_FIRMWARE:-}}"
        FIRMWARE_VARS="${FIRMWARE_VARS:-${X86_VARS:-}}"
        choose_firmware "${OVMF:-/usr/share/qemu/OVMF.fd}" /usr/share/ovmf/OVMF.fd \
            /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/ovmf/OVMF_CODE.fd
        if [[ -n "$FIRMWARE_VARS" ]]; then
            choose_firmware_vars
        else
            case "${FIRMWARE##*/}" in
                OVMF_CODE_4M*.fd) choose_firmware_vars "$(dirname -- "$FIRMWARE")/OVMF_VARS_4M.fd" ;;
                OVMF_CODE*.fd) choose_firmware_vars "$(dirname -- "$FIRMWARE")/OVMF_VARS.fd" ;;
            esac
        fi
        machine=(-machine "q35,accel=${ACCEL:-tcg}" -cpu "${CPU:-max}")
        devices=(-device virtio-gpu-pci)
        ;;
    aarch64)
        FIRMWARE="${FIRMWARE:-${AARCH64_CODE:-}}"
        FIRMWARE_VARS="${FIRMWARE_VARS:-${AARCH64_VARS:-}}"
        choose_firmware /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd /usr/share/AAVMF/AAVMF_CODE.fd /usr/share/qemu-efi/QEMU_EFI.fd
        if [[ -n "$FIRMWARE_VARS" ]]; then
            choose_firmware_vars
        elif [[ "${FIRMWARE##*/}" == AAVMF_CODE*.fd ]]; then
            choose_firmware_vars "$(dirname -- "$FIRMWARE")/AAVMF_VARS.fd"
        fi
        machine=(-machine virt,gic-version=2,highmem-ecam=off -cpu cortex-a72)
        ;;
    riscv64)
        FIRMWARE="${FIRMWARE:-${RISCV_CODE:-}}"
        FIRMWARE_VARS="${FIRMWARE_VARS:-${RISCV_VARS:-}}"
        choose_firmware /usr/share/qemu-efi-riscv64/RISCV_VIRT_CODE.fd /data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT.fd
        if [[ "$FIRMWARE" == */DEBUGRISCV64_VIRT.fd ]]; then
            choose_firmware_vars "${FIRMWARE%/*}/DEBUGRISCV64_VIRT_VARS.fd"
        else
            choose_firmware_vars "${FIRMWARE%/*}/RISCV_VIRT_VARS.fd" /usr/share/qemu-efi-riscv64/RISCV_VIRT_VARS.fd
        fi
        machine=(-machine virt -cpu "${RISCV_CPU:-rv64}" -accel "tcg,thread=${RISCV_TCG_THREAD:-single}")
        ;;
    loongarch64)
        FIRMWARE="${FIRMWARE:-${LOONGARCH_CODE:-}}"
        FIRMWARE_VARS="${FIRMWARE_VARS:-${LOONGARCH_VARS:-}}"
        choose_firmware /usr/share/qemu-efi-loongarch64/QEMU_EFI.fd /data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_EFI.fd
        if [[ "$FIRMWARE" == */DEBUGLOONGARCH64_QEMU_EFI.fd ]]; then
            choose_firmware_vars "${FIRMWARE%/*}/DEBUGLOONGARCH64_QEMU_VARS.fd"
        else
            choose_firmware_vars "${FIRMWARE%/*}/QEMU_VARS.fd" /usr/share/qemu-efi-loongarch64/QEMU_VARS.fd
        fi
        machine=(-machine virt -cpu la464,ptw=on)
        devices=(-device ramfb)
        ;;
    *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
esac
if [[ "$ARCH" != x86_64 ]]; then
    if [[ "$ARCH" == riscv64 ]]; then
        devices+=(-device pcie-root-port,bus=pcie.0,chassis=1,port=0x10,id=rp1
                  -device "virtio-gpu-pci,bus=rp1,addr=0x0,xres=${DISPLAY_WIDTH:-1024},yres=${DISPLAY_HEIGHT:-768}")
    fi
    devices+=(-device pcie-root-port,bus=pcie.0,chassis=2,port=0x11,id=rp2
              -device virtio-keyboard-pci,bus=rp2,addr=0x0
              -device pcie-root-port,bus=pcie.0,chassis=3,port=0x12,id=rp3
              -device virtio-mouse-pci,bus=rp3,addr=0x0
              -device qemu-xhci,id=uefi-usb
              -device usb-kbd,bus=uefi-usb.0)
    if [[ "$ARCH" == aarch64 ]]; then
        devices+=(-device "virtio-gpu-pci,bus=pcie.0,xres=${DISPLAY_WIDTH:-1024},yres=${DISPLAY_HEIGHT:-768}")
    fi
fi
firmware=(-drive "if=pflash,format=raw,readonly=on,file=$FIRMWARE")
if [[ -n "${FIRMWARE_VARS:-}" ]]; then
    firmware+=(-drive "if=pflash,format=raw,file=$FIRMWARE_VARS,snapshot=on")
fi
case "$MEDIA" in
    disk) medium=(-drive "format=raw,file=$BUILD_DIR/image.img,if=virtio,snapshot=on") ;;
    iso) medium=(-cdrom "$BUILD_DIR/image.iso" -boot d) ;;
    *) echo "MEDIA must be disk or iso" >&2; exit 1 ;;
esac
exec "${QEMU:-qemu-system-$ARCH}" "${machine[@]}" -m "${MEMORY:-1024}" -smp "$SMP" \
    "${firmware[@]}" "${medium[@]}" "${devices[@]}" -net none \
    -monitor none -serial stdio -display "$display" "${extra[@]}"
