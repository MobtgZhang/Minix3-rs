# Minix3-Rust – top-level Makefile
#
# `make run` always rebuilds through build.sh first, so it never boots
# stale artifacts. Architecture is selected with ARCH= (defaults to
# x86_64); build.sh and the QEMU invocation below are both aware of
# x86_64 / aarch64 / riscv64 / loongarch64.
#
#   make run             build (incremental) + boot with a GUI window
#   make run-headless    build + boot, serial console only
#   make build           build system root, initramfs and disk image
#   make kernel          build only the kernel ELF for $(ARCH)
#   make iso             rebuild only the ISO/IMG from build/$(ARCH)/system
#   make check           cargo check the workspace for $(ARCH)
#   make clean           remove build/ and logs/
#
# Extra QEMU flags can be appended with QEMU_EXTRA=... .
# NOTE: this file never kills running QEMU instances – start/stop your
# own experiments manually.

ARCH ?= x86_64

# Firmware images are distribution-specific. Override any of these on
# the command line when your distro installs EDK2 elsewhere. Writable
# VARS pflash images are private copies in build/ — firmware never
# writes back to the system-installed file.
X86_FIRMWARE    ?= $(shell for f in /usr/share/qemu/OVMF.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/ovmf/OVMF_CODE.fd; do [ -f "$$f" ] && echo "$$f" && break; done)
AARCH64_CODE    ?= $(shell for f in /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd /usr/share/AAVMF/AAVMF_CODE.fd /usr/share/qemu-efi/QEMU_EFI.fd; do [ -f "$$f" ] && echo "$$f" && break; done)
AARCH64_VARS    ?= $(shell mkdir -p build; for f in /usr/share/AAVMF/AAVMF_VARS.fd; do [ -f "$$f" ] && { [ -f build/AAVMF_VARS.fd ] || cp "$$f" build/AAVMF_VARS.fd; echo build/AAVMF_VARS.fd; break; }; done)
RISCV_CODE      ?= $(shell for f in /usr/share/qemu-efi-riscv64/RISCV_VIRT_CODE.fd /data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT.fd; do [ -f "$$f" ] && echo "$$f" && break; done)
RISCV_VARS      ?= $(shell mkdir -p build; for f in /usr/share/qemu-efi-riscv64/RISCV_VIRT_VARS.fd /data/nt61-core-new1/scripts/firmware/riscv64/DEBUGRISCV64_VIRT_VARS.fd; do [ -f "$$f" ] && { [ -f build/RISCV_VIRT_VARS.fd ] || cp "$$f" build/RISCV_VIRT_VARS.fd; echo build/RISCV_VIRT_VARS.fd; break; }; done)
LOONGARCH_CODE  ?= $(shell for f in /usr/share/qemu-efi-loongarch64/QEMU_EFI.fd /data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_EFI.fd; do [ -f "$$f" ] && echo "$$f" && break; done)
LOONGARCH_VARS  ?= $(shell mkdir -p build; for f in /usr/share/qemu-efi-loongarch64/QEMU_VARS.fd /data/nt61-core-new1/scripts/firmware/loongarch64/DEBUGLOONGARCH64_QEMU_VARS.fd; do [ -f "$$f" ] && { [ -f build/LOONGARCH_VARS.fd ] || cp "$$f" build/LOONGARCH_VARS.fd; echo build/LOONGARCH_VARS.fd; break; }; done)

# Per-architecture QEMU machinery. Keep every architecture in its own
# block so adding a new ISA is a matter of one stanza.
ifeq ($(ARCH),x86_64)
QEMU := qemu-system-x86_64
QEMU_ARGS := -machine q35 -cpu max -m 1024 -smp 2 \
             -drive if=pflash,format=raw,readonly=on,file=$(X86_FIRMWARE) \
             -drive format=raw,file=build/$(ARCH)/image.img,if=virtio \
             -device virtio-gpu-pci \
             -device virtio-keyboard-pci -device virtio-mouse-pci \
             -net none -no-reboot
else ifeq ($(ARCH),aarch64)
QEMU := qemu-system-aarch64
QEMU_ARGS := -machine virt -cpu cortex-a72 -m 1024 -smp 2 \
             -drive if=pflash,format=raw,readonly=on,file=$(AARCH64_CODE) \
             -drive if=pflash,format=raw,file=$(AARCH64_VARS) \
             -drive format=raw,file=build/$(ARCH)/image.img,if=virtio \
             -device pcie-root-port,bus=pcie.0,chassis=1,port=0x10,id=rp1 \
             -device virtio-gpu-pci,bus=rp1,addr=0x0 \
             -device pcie-root-port,bus=pcie.0,chassis=2,port=0x11,id=rp2 \
             -device virtio-keyboard-pci,bus=rp2 \
             -device pcie-root-port,bus=pcie.0,chassis=3,port=0x12,id=rp3 \
             -device virtio-mouse-pci,bus=rp3 \
             -net none -no-reboot
else ifeq ($(ARCH),riscv64)
QEMU := qemu-system-riscv64
QEMU_ARGS := -machine virt -cpu rv64 -m 1024 -smp 2 \
             -drive if=pflash,format=raw,readonly=on,file=$(RISCV_CODE) \
             -drive if=pflash,format=raw,file=$(RISCV_VARS) \
             -drive format=raw,file=build/$(ARCH)/image.img,if=virtio \
             -device pcie-root-port,bus=pcie.0,chassis=1,port=0x10,id=rp1 \
             -device virtio-gpu-pci,bus=rp1,addr=0x0 \
             -device pcie-root-port,bus=pcie.0,chassis=2,port=0x11,id=rp2 \
             -device virtio-keyboard-pci,bus=rp2 \
             -device pcie-root-port,bus=pcie.0,chassis=3,port=0x12,id=rp3 \
             -device virtio-mouse-pci,bus=rp3 \
             -net none -no-reboot
else ifeq ($(ARCH),loongarch64)
QEMU := qemu-system-loongarch64
QEMU_ARGS := -machine virt -m 1024 -smp 2 \
             -drive if=pflash,format=raw,readonly=on,file=$(LOONGARCH_CODE) \
             -drive if=pflash,format=raw,file=$(LOONGARCH_VARS) \
             -drive format=raw,file=build/$(ARCH)/image.img,if=virtio \
             -device pcie-root-port,bus=pcie.0,chassis=1,port=0x10,id=rp1 \
             -device virtio-gpu-pci,bus=rp1,addr=0x0 \
             -device pcie-root-port,bus=pcie.0,chassis=2,port=0x11,id=rp2 \
             -device virtio-keyboard-pci,bus=rp2 \
             -device pcie-root-port,bus=pcie.0,chassis=3,port=0x12,id=rp3 \
             -device virtio-mouse-pci,bus=rp3 \
             -net none -no-reboot
else
$(error unsupported ARCH=$(ARCH); one of x86_64 aarch64 riscv64 loongarch64)
endif

# Cargo target triple per architecture (mirrors build.sh).
ifeq ($(ARCH),x86_64)
KTARGET := x86_64-unknown-none
else ifeq ($(ARCH),aarch64)
KTARGET := aarch64-unknown-none
else ifeq ($(ARCH),riscv64)
KTARGET := riscv64gc-unknown-none-elf
else ifeq ($(ARCH),loongarch64)
KTARGET := loongarch64-unknown-none
endif

IMAGE := build/$(ARCH)/image.img

.PHONY: run run-headless build kernel iso check clean help

# Always rebuild first: `run` must never boot stale artifacts.
run: build
	$(QEMU) $(QEMU_ARGS) $(QEMU_EXTRA) -display gtk -serial stdio

run-headless: build
	$(QEMU) $(QEMU_ARGS) $(QEMU_EXTRA) -display none -serial stdio

build:
	bash build.sh $(ARCH)

kernel:
	cd source && cargo build --release -p kernel --features smp --target $(KTARGET)

iso:
	bash build.sh iso $(ARCH)

check:
	bash build.sh check $(ARCH)

clean:
	bash build.sh clean

help:
	@echo "Targets: run | run-headless | build | kernel | iso | check | clean"
	@echo "ARCH=    one of x86_64 aarch64 riscv64 loongarch64 (default x86_64)"
	@echo "Firmware overrides: X86_FIRMWARE AARCH64_CODE AARCH64_VARS RISCV_CODE RISCV_VARS LOONGARCH_FIRMWARE"
