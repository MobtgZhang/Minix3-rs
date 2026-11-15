#!/usr/bin/env bash
# build.sh – build the Minix3-Rust ISO and IMG for a target architecture.
#
# Usage:  bash build.sh <arch>
#         bash build.sh all
#
# Outputs:
#   build/<arch>/system/       system root
#   build/<arch>/image.iso     UEFI optical boot ISO (use image.img for disks)
#   build/<arch>/image.img      bootable GPT disk image
#   build/<arch>/initramfs.cpio  cpio archive of system/ for use as initramfs

set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
SRC="$ROOT/source"
BUILD="$ROOT/build"
LOG_DIR="$ROOT/logs"

mkdir -p "$LOG_DIR" "$BUILD"

# Convert architecture to UEFI triple and image name.
uefi_target() {
    case "$1" in
        x86_64)      echo "x86_64-unknown-uefi" ;;
        aarch64)     echo "aarch64-unknown-uefi" ;;
        *) echo "no Rust UEFI target for $1; supply EFI_BOOTLOADER=/absolute/path/to/loader.efi" >&2; return 1 ;;
    esac
}

# Whether the arch supports a UEFI bootloader build.
has_uefi_bootloader() {
    case "$1" in
        x86_64|aarch64) return 0 ;;
        *) return 1 ;;
    esac
}

kernel_target() {
    case "$1" in
        x86_64)      echo "x86_64-unknown-none" ;;
        aarch64)     echo "aarch64-unknown-none" ;;
        riscv64)     echo "riscv64gc-unknown-none-elf" ;;
        loongarch64) echo "loongarch64-unknown-none" ;;
        *) echo "unsupported arch: $1" >&2; return 1 ;;
    esac
}

efi_name() {
    case "$1" in
        x86_64)      echo "BOOTX64.EFI" ;;
        aarch64)     echo "BOOTAA64.EFI" ;;
        riscv64)     echo "BOOTRISCV64.EFI" ;;
        loongarch64) echo "BOOTLOONGARCH64.EFI" ;;
        *) echo "unsupported arch: $1" >&2; return 1 ;;
    esac
}

# ─── assemble_initramfs ──────────────────────────────────────────────────
# Create an initramfs cpio archive from the system root.
assemble_initramfs() {
    local system_root="$1"
    local out_cpio="$2"

    echo ">>> building initramfs from $system_root"

    command -v cpio >/dev/null || { echo "cpio is required (newc format)" >&2; return 1; }
    (cd "$system_root" && find . -path ./EFI -prune -o -print0 | LC_ALL=C sort -z | cpio --null -o --format=newc > "$out_cpio")

}

# ─── create_rc_script ────────────────────────────────────────────────────
# Write a default /etc/rc boot script into the system root.
create_rc_script() {
    local system_etc="$1"
    mkdir -p "$system_etc"
    cat > "$system_etc/rc" <<'RCEOF'
#!/bin/sh
# /etc/rc – system boot script (Minix3-Rust)

# Mount essential filesystems
echo "Mounting filesystems..."
/bin/mount -t mfs /dev/hd0 /

# Start essential services
echo "Starting services..."
/bin/logd &
/bin/getty 9600 tty0 &
/bin/getty 9600 tty1 &
/bin/getty 9600 tty2 &

# Set hostname
hostname Minix3-Rust

# Set up the shell environment
export PATH=/bin:/sbin:/usr/bin:/usr/sbin
export HOME=/root

echo "Boot complete."
RCEOF
    chmod +x "$system_etc/rc"
    echo "    created $system_etc/rc"
}

# ─── stage_binaries ───────────────────────────────────────────────────────
# Copy pre-built ELF binaries from target/ into the system tree.
stage_binaries() {
    local arch="$1"
    local out="$2"
    local target_dir="$SRC/target/$(kernel_target "$arch")/release"

    local bins=(
        ds rs pm sched vfs mib vm init
        mfs pfs procfs
        ext2 fat32 ntfs xfs isofs
        pci ata tty clock net_driver input random logd video
        ugetty ulogin
        su passwd useradd userdel usermod groupadd chown whoami id
        # ring-3 applets (ulib syscall based)
        ls cat cp mv chmod touch stat ln mkdir rmdir rm kill head tail wc echo pwd
        ps uname uptime sleep
        # ring-3 userspace (overwrites any legacy leftovers)
        uinit ush
    )

    local placed=0
    for b in "${bins[@]}"; do
        local src="$target_dir/$b"
        if [[ -f "$src" ]]; then
            local dst="$out/system/sbin/$b"
            mkdir -p "$(dirname "$dst")"
            cp "$src" "$dst"
            placed=$((placed + 1))
        else
            echo "missing built binary: $src" >&2
            return 1
        fi
    done

    echo "    staged $placed binaries to $out/system/"
}

# ─── build_arch ───────────────────────────────────────────────────────────
build_arch() (
    local arch="$1"
    local uefi_target_str
    local kernel_target_str
    uefi_target_str="external"
    if has_uefi_bootloader "$arch"; then
        uefi_target_str="$(uefi_target "$arch")"
    elif [[ ! -f "${EFI_BOOTLOADER:-}" ]]; then
        echo "No Rust UEFI target for $arch. Supply a compatible EFI_BOOTLOADER; refusing an unbootable image." >&2
        return 1
    fi
    kernel_target_str="$(kernel_target "$arch")"
    local efi
    efi="$(efi_name "$arch")"

    echo ">>> building $arch (uefi=$uefi_target_str, kernel=$kernel_target_str)"

    local out="$BUILD/$arch"
    # Keep the last successful image if compilation or packaging fails.
    local final_out="$out"
    out="$(mktemp -d "$BUILD/.${arch}.XXXXXX")"
    trap 'rm -rf -- "$out"' EXIT
    mkdir -p "$out/system/EFI/BOOT"
    mkdir -p "$out/system/EFI/MINIX"
    mkdir -p "$out/system/bin"
    mkdir -p "$out/system/sbin"
    mkdir -p "$out/system/etc"
    mkdir -p "$out/system/dev"
    mkdir -p "$out/system/proc"
    mkdir -p "$out/system/usr/bin"
    mkdir -p "$out/system/usr/sbin"
    mkdir -p "$out/system/lib"

    cd "$SRC"

    # 1. Build the kernel for this arch. SMP support is compiled in; a
    #    single-CPU machine still boots normally (AP bring-up is a no-op).
    cargo build --release -p kernel --features smp --target "$kernel_target_str" \
        2>&1 | tee "$LOG_DIR/${arch}-kernel.log"

    # 2. Build the UEFI bootloader (x86_64/aarch64 only; RISC-V/LoongArch
    #    need a nightly toolchain with UEFI targets that aren't yet available).
    if has_uefi_bootloader "$arch"; then
        cargo build --release -p bootloader --target "$uefi_target_str" \
            2>&1 | tee "$LOG_DIR/${arch}-bootloader.log"
    else
        echo "    using external UEFI bootloader: $EFI_BOOTLOADER"
    fi

    # 3. Build all user-mode servers, file systems, drivers, and tools.
    local bins=(
        ds rs pm sched vfs mib vm init
        mfs pfs procfs
        ext2 fat32 ntfs xfs isofs
        pci ata tty clock net_driver input random logd video
        ugetty ulogin
        su passwd useradd userdel usermod groupadd chown whoami id
        # ring-3 applets (ulib syscall based)
        ls cat cp mv chmod touch stat ln mkdir rmdir rm kill head tail wc echo pwd
        ps uname uptime sleep
        # ring-3 userspace (overwrites any legacy leftovers)
        uinit ush
    )
    # Select the per-architecture user linker script. x86_64 uses
    # user.ld (0x800_0000_0000); other ISAs get their own linker scripts.
    local user_ld="$SRC/crates/userspace/user.ld"
    case "$arch" in
        aarch64)  user_ld="$SRC/crates/userspace/user-aarch64.ld" ;;
        riscv64)  user_ld="$SRC/crates/userspace/user-riscv64.ld" ;;
        loongarch64) user_ld="$SRC/crates/userspace/user-loongarch64.ld" ;;
    esac

    : > "$LOG_DIR/${arch}-bins.log"
    for b in "${bins[@]}"; do
        echo "    building $b"
        RUSTFLAGS="-C link-arg=-T$user_ld -C link-arg=-no-pie" cargo build --release --bin "$b" --target "$kernel_target_str" \
            >>"$LOG_DIR/${arch}-bins.log" 2>&1
    done

    # 3b. Build the ring-3 userspace: ulib + uinit + ush + busybox-style
    #     applets (int-0x80 ABI, linked via the per-arch user linker script).
    RUSTFLAGS="-C link-arg=-T$user_ld -C link-arg=-no-pie" cargo build --release -p ruinit -p rush -p rapplets \
        --target "$kernel_target_str" \
        2>&1 | tee "$LOG_DIR/${arch}-userspace.log"

    # 4. Stage binaries into the system tree.
    stage_binaries "$arch" "$out"

    # 5. Copy the kernel ELF.
    local target_dir="$SRC/target/$kernel_target_str/release"
    if [[ -f "$target_dir/kernel" ]]; then
        cp "$target_dir/kernel" "$out/system/EFI/MINIX/kernel.elf"
    fi

    # 6. Copy the UEFI bootloader.
    local efi_src="${EFI_BOOTLOADER:-}"
    if has_uefi_bootloader "$arch"; then
        efi_src="$SRC/target/$uefi_target_str/release/bootloader.efi"
    fi
    cp "$efi_src" "$out/system/EFI/BOOT/$efi"

    # 7. Create default /etc/rc.
    create_rc_script "$out/system/etc"

    # 8. Build initramfs cpio archive. It must live on the ESP under
    #    EFI/MINIX: the bootloader loads it from there before ExitBootServices.
    #    Build outside the system tree (find would include the archive).
    assemble_initramfs "$out/system" "$out/initramfs.cpio"
    mkdir -p "$out/system/EFI/MINIX"
    cp "$out/initramfs.cpio" "$out/system/EFI/MINIX/initramfs.cpio"

    # 9. boot.cfg.
    cat > "$out/system/EFI/MINIX/boot.cfg" <<EOF
default=1
timeout=5
menu=Start Minix3-Rust:kernel /EFI/MINIX/kernel.elf initrd=/EFI/MINIX/initramfs.cpio loglevel=4
menu=Recovery:kernel /EFI/MINIX/kernel.elf initrd=/EFI/MINIX/initramfs.cpio loglevel=7 single
EOF

    # 10. Build ISO/IMG using the isoimage tool.
    cargo run --release -p isoimage -- "$arch" "$out/system" "$out" \
        2>&1 | tee "$LOG_DIR/${arch}-iso.log"
    rm -rf "$final_out"
    mv "$out" "$final_out"
    echo ">>> done: $final_out/image.iso $final_out/image.img"

)

if [[ $# -lt 1 ]]; then
    echo "usage: $0 <command> [arch]"
    echo ""
    echo "Commands:"
    echo "  clean                       remove build/ and logs/"
    echo "  all                         build every supported architecture"
    echo "  <arch>                      build a single architecture"
    echo "                              (one of: x86_64, aarch64, riscv64, loongarch64)"
    echo "  check <arch>                run cargo check on the workspace for <arch>"
    echo "  iso <arch>                  build only the ISO/IMG for <arch> (assumes ELF exists)"
    echo ""
    echo "Outputs:"
    echo "  build/<arch>/system/        system root with EFI/ tree"
    echo "  build/<arch>/image.iso      bootable UEFI ISO"
    echo "  build/<arch>/image.img      bootable GPT disk image"
    echo "  build/<arch>/initramfs.cpio cpio archive of system/"
    exit 0
fi

cmd="$1"; shift || true

case "$cmd" in
    clean)
        rm -rf "$BUILD" "$LOG_DIR"
        echo "cleaned $BUILD and $LOG_DIR"
        ;;
    all)
        for a in x86_64 aarch64 riscv64 loongarch64; do
            build_arch "$a"
        done
        ;;
    check)
        arch="${1:-x86_64}"
        kt="$(kernel_target "$arch")"
        cd "$SRC"
        cargo check --workspace --exclude bootloader --exclude isoimage --exclude build --features kernel/smp --target "$kt" \
            > "$LOG_DIR/${arch}-check.log" 2>&1
        cargo check -p isoimage -p build >> "$LOG_DIR/${arch}-check.log" 2>&1
        if has_uefi_bootloader "$arch"; then
            cargo check -p bootloader --target "$(uefi_target "$arch")" >> "$LOG_DIR/${arch}-check.log" 2>&1
        else
            echo "Bare-metal check only: $arch has no bundled UEFI target."
        fi
        echo "check passed: $arch (see $LOG_DIR/${arch}-check.log)"
        ;;
    iso)
        arch="${1:-x86_64}"
        out="$BUILD/$arch"
        ( cd "$SRC" && cargo run --release -p isoimage -- "$arch" "$out/system" "$out" ) \
            2>&1 | tee "$LOG_DIR/${arch}-iso.log"
        ;;
    *)
        build_arch "$cmd"
        ;;
esac
