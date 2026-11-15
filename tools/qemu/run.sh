#!/usr/bin/env bash
# UEFI QEMU runner. TCG is the default so this also works without /dev/kvm.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ARCH="${1:-x86_64}"
BUILD_DIR="${2:-$ROOT/build/$ARCH}"
MEDIA="${MEDIA:-disk}"
SMP="${SMP:-1}"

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

# Some EDK2 builds reject a read-only variable store; every firmware above
# needs a writable VARS pflash alongside the CODE image. A private copy is
# made in the build directory so the system firmware is never touched.
choose_firmware_vars() {
    if [[ -n "${FIRMWARE_VARS:-}" ]]; then
        [[ -f "$FIRMWARE_VARS" ]] || { echo "Firmware vars not found: $FIRMWARE_VARS" >&2; exit 1; }
        return
    fi
    local candidate
    for candidate in "$@"; do
        if [[ -f "$candidate" ]]; then
            FIRMWARE_VARS="$BUILD_DIR/firmware-vars.fd"
            cp "$candidate" "$FIRMWARE_VARS"
            return
        fi
    done
    echo "UEFI firmware vars not found for $ARCH; set FIRMWARE_VARS=/absolute/path" >&2
    exit 1
}

case "$ARCH" in
    x86_64)
        choose_firmware "${OVMF:-/usr/share/qemu/OVMF.fd}" /usr/share/OVMF/OVMF_CODE.fd /usr/share/ovmf/OVMF_CODE.fd
        emulator=qemu-system-x86_64
        machine=(-machine "q35,accel=${ACCEL:-tcg}" -cpu "${CPU:-max}")
        firmware=(-drive "if=pflash,format=raw,readonly=on,file=$FIRMWARE")
        ;;
    aarch64)
        choose_firmware /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd /usr/share/AAVMF/AAVMF_CODE.fd /usr/share/qemu-efi/QEMU_EFI.fd
        emulator=qemu-system-aarch64
        machine=(-machine virt,gic-version=2,accel=tcg -cpu cortex-a72)
        firmware=(-drive "if=pflash,format=raw,readonly=on,file=$FIRMWARE")
        ;;
    riscv64)
        choose_firmware /usr/share/qemu-efi-riscv64/RISCV_VIRT_CODE.fd /data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT.fd
        choose_firmware_vars /usr/share/qemu-efi-riscv64/RISCV_VIRT_VARS.fd /data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT_VARS.fd
        emulator=qemu-system-riscv64
        machine=(-machine virt,accel=tcg -cpu rv64)
        firmware=(-drive "if=pflash,format=raw,readonly=on,file=$FIRMWARE" -drive "if=pflash,format=raw,file=$FIRMWARE_VARS")
        ;;
    loongarch64)
        choose_firmware /usr/share/qemu-efi-loongarch64/QEMU_EFI.fd /data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_EFI.fd
        choose_firmware_vars /usr/share/qemu-efi-loongarch64/QEMU_VARS.fd /data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_VARS.fd
        emulator=qemu-system-loongarch64
        machine=(-machine virt,accel=tcg)
        firmware=(-drive "if=pflash,format=raw,readonly=on,file=$FIRMWARE" -drive "if=pflash,format=raw,file=$FIRMWARE_VARS")
        ;;
    *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
esac
case "$MEDIA" in
    disk) medium=(-drive "format=raw,file=$BUILD_DIR/image.img,if=virtio,snapshot=on") ;;
    iso) medium=(-cdrom "$BUILD_DIR/image.iso" -boot d) ;;
    *) echo "MEDIA must be disk or iso" >&2; exit 1 ;;
esac
exec "$emulator" "${machine[@]}" -m "${MEMORY:-1024}" -smp "$SMP" \
    "${firmware[@]}" "${medium[@]}" -net none -no-reboot -monitor none -serial stdio -display none
