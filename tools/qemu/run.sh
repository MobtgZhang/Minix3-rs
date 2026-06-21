#!/usr/bin/env bash
# QEMU launch script for Minix3-Rust.

set -euo pipefail

ARCH="${1:-x86_64}"
BUILD_DIR="${2:-build/$ARCH}"

case "$ARCH" in
    x86_64)
        OVMF="${OVMF:-/usr/share/ovmf/OVMF_CODE.fd}"
        if [[ ! -f "$OVMF" ]]; then
            OVMF="$(find /usr/share -name "OVMF_CODE.fd" 2>/dev/null | head -n1)"
        fi
        exec qemu-system-x86_64 \
            -enable-kvm -machine q35,accel=kvm \
            -cpu host -m 1024 -smp 2 \
            -drive if=pflash,format=raw,readonly=on,file="$OVMF" \
            -drive format=raw,file="$BUILD_DIR/image.img",if=virtio \
            -serial stdio -display none
        ;;
    aarch64)
        exec qemu-system-aarch64 \
            -machine virt,gic-version=3,accel=tcg \
            -cpu cortex-a72 -m 1024 -smp 4 \
            -bios /usr/share/qemu-efi/QEMU_EFI.fd \
            -drive format=raw,file="$BUILD_DIR/image.img",if=virtio \
            -serial stdio -display none
        ;;
    riscv64)
        exec qemu-system-riscv64 \
            -machine virt,accel=tcg \
            -m 1024 -smp 4 \
            -bios /usr/share/qemu-efi-riscv64/RISCV_VIRT_CODE.fd \
            -drive format=raw,file="$BUILD_DIR/image.img",if=virtio \
            -serial stdio -display none
        ;;
    i386)
        OVMF32="${OVMF32:-/usr/share/ovmf/OVMF32_CODE.fd}"
        exec qemu-system-i386 \
            -machine q35,accel=tcg \
            -m 512 -smp 1 \
            -drive if=pflash,format=raw,readonly=on,file="$OVMF32" \
            -drive format=raw,file="$BUILD_DIR/image.img",if=ide \
            -serial stdio -display none
        ;;
    loongarch64)
        exec qemu-system-loongarch64 \
            -machine virt,accel=tcg \
            -m 1024 -smp 4 \
            -bios /usr/share/qemu-efi-loongarch64/QEMU_EFI.fd \
            -drive format=raw,file="$BUILD_DIR/image.img",if=virtio \
            -serial stdio -display none
        ;;
    *)
        echo "unsupported arch: $ARCH" >&2
        exit 1
        ;;
esac
