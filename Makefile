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

SMP ?= 2
QEMU ?= qemu-system-$(ARCH)
export QEMU SMP X86_FIRMWARE X86_VARS AARCH64_CODE AARCH64_VARS RISCV_CODE RISCV_VARS LOONGARCH_CODE LOONGARCH_VARS

ifeq ($(ARCH),x86_64)
KTARGET := x86_64-unknown-none
else ifeq ($(ARCH),aarch64)
KTARGET := aarch64-unknown-none
else ifeq ($(ARCH),riscv64)
KTARGET := riscv64gc-unknown-none-elf
else ifeq ($(ARCH),loongarch64)
KTARGET := loongarch64-unknown-none
endif

MINIX_BUILD_DIR ?= build

.PHONY: run run-headless build kernel iso check clean help

# Always rebuild first: `run` must never boot stale artifacts.
run: build
	QEMU_DISPLAY=gtk bash tools/qemu/run.sh $(ARCH) "$(MINIX_BUILD_DIR)/$(ARCH)" $(QEMU_EXTRA)

run-headless: build
	QEMU_DISPLAY=none bash tools/qemu/run.sh $(ARCH) "$(MINIX_BUILD_DIR)/$(ARCH)" $(QEMU_EXTRA)

build:
	MINIX_BUILD_DIR="$(MINIX_BUILD_DIR)" bash build.sh $(ARCH)

kernel:
	cd source && cargo build --release -p kernel --features smp --target $(KTARGET)

iso:
	MINIX_BUILD_DIR="$(MINIX_BUILD_DIR)" bash build.sh iso $(ARCH)

check:
	bash build.sh check $(ARCH)

clean:
	bash build.sh clean

help:
	@echo "Targets: run | run-headless | build | kernel | iso | check | clean"
	@echo "ARCH=    one of x86_64 aarch64 riscv64 loongarch64 (default x86_64)"
	@echo "Firmware overrides: X86_FIRMWARE X86_VARS AARCH64_CODE AARCH64_VARS RISCV_CODE RISCV_VARS LOONGARCH_CODE LOONGARCH_VARS"
