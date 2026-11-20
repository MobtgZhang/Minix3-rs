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
BUILD="${MINIX_BUILD_DIR:-$ROOT/build}"
if [[ "$BUILD" != /* ]]; then BUILD="$PWD/$BUILD"; fi
LOG_DIR="${MINIX_LOG_DIR:-$ROOT/logs}"
if [[ "$LOG_DIR" != /* ]]; then LOG_DIR="$PWD/$LOG_DIR"; fi
if [[ "${SMOKE_FIXTURES:-0}" == 1 ]]; then
    BUILD="$BUILD/smoke"
    LOG_DIR="$LOG_DIR/smoke-build"
fi

mkdir -p "$LOG_DIR" "$BUILD"

# Convert architecture to UEFI triple and image name.
#
# x86_64 and aarch64 build against the upstream `*-unknown-uefi`
# targets (rust-lld emits a real PE32+ EFI application directly).
# RISC-V64 and LoongArch64 have no upstream `*-unknown-uefi` Rust
# target, so the bootloader is linked as a static ELF for the
# `*-unknown-none` targets and converted to a PE32+ EFI application by
# `tools/efiwrap` — the ELF→PE pipeline used by the nt61-core project.
uefi_target() {
    case "$1" in
        x86_64)      echo "x86_64-unknown-uefi" ;;
        aarch64)     echo "aarch64-unknown-uefi" ;;
        riscv64)     echo "riscv64gc-unknown-none-elf" ;;
        loongarch64) echo "loongarch64-unknown-none" ;;
        *) echo "unsupported arch: $1" >&2; return 1 ;;
    esac
}

# Whether the arch supports a UEFI bootloader build.
has_uefi_bootloader() {
    case "$1" in
        x86_64|aarch64|riscv64|loongarch64) return 0 ;;
        *) return 1 ;;
    esac
}

# Whether the bootloader must be wrapped ELF -> PE32+ by tools/efiwrap
# (upstream Rust has no `*-unknown-uefi` target for this architecture).
needs_elf_to_pe() {
    case "$1" in
        riscv64|loongarch64) return 0 ;;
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

# ─── build_bootloader_efi ─────────────────────────────────────────────
# Build the UEFI bootloader .efi for an architecture at the given path.
#   * x86_64/aarch64: `cargo build --target <arch>-unknown-uefi` emits
#     a real PE32+ file directly.
#   * riscv64/loongarch64: no upstream UEFI target — the bootloader
#     crate links a static ELF (see crates/bootloader/.cargo/config.toml
#     for the --entry/--image-base/--emit-relocs flags) and
#     tools/efiwrap converts it into a PE32+ EFI application carrying a
#     real .reloc section with DIR64 base relocations.
# EFI_BOOTLOADER overrides the bundled build for any architecture.
build_bootloader_efi() {
    local arch="$1"
    local destination="$2"
    local uefi_target_str log
    log="$LOG_DIR/${arch}-bootloader.log"

    if [[ -n "${EFI_BOOTLOADER:-}" ]]; then
        [[ -f "$EFI_BOOTLOADER" ]] || { echo "EFI_BOOTLOADER not found: $EFI_BOOTLOADER" >&2; return 1; }
        echo "    using external UEFI bootloader: $EFI_BOOTLOADER"
        cp "$EFI_BOOTLOADER" "$destination"
        return
    fi

    uefi_target_str="$(uefi_target "$arch")" || return 1
    # Cargo only honours .cargo/config.toml from the crate directory
    # (it holds the riscv64/loongarch64 linker configuration), so the
    # bootloader build runs from there — not from the workspace root.
    # Keep the bootloader compiler and wrapper diagnostics in the build log.
    echo "    building UEFI bootloader for $arch" >&2
    ( cd "$SRC/crates/bootloader" &&
      cargo build --release -p bootloader --target "$uefi_target_str" ) \
        > "$log" 2>&1 || { cat "$log" >&2; return 1; }
    local bin_dir="$SRC/target/$uefi_target_str/release"
    if needs_elf_to_pe "$arch"; then
        [[ -f "$bin_dir/bootloader" ]] || return 1
        ( cd "$SRC" &&
          cargo run --release --quiet -p efiwrap -- "$arch" \
              "$bin_dir/bootloader" "$destination" ) \
            >> "$log" 2>&1 || { cat "$log" >&2; return 1; }
    else
        # The upstream *-unknown-uefi targets emit a real PE32+ .efi.
        cp "$bin_dir/bootloader.efi" "$destination"
    fi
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
        # ring-3 init and shell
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
    local kernel_target_str
    kernel_target_str="$(kernel_target "$arch")"
    local efi
    efi="$(efi_name "$arch")"

    echo ">>> building $arch (kernel=$kernel_target_str)"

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

    # 2. Build the UEFI bootloader. All four architectures are covered:
    #    x86_64/aarch64 via upstream UEFI targets, riscv64/loongarch64
    #    via the ELF→PE32+ conversion in tools/efiwrap.
    build_bootloader_efi "$arch" "$out/system/EFI/BOOT/$efi" || return 1

    # 3. Build all user-mode servers, file systems, drivers, and tools.
    local packages=(
        ds rs pm sched vfs mib vm init
        mfs pfs procfs
        ext2 fat32 ntfs xfs isofs
        pci ata tty clock net_driver input random klog video
        ugetty ulogin
        usu upasswd uuseradm uchown uwhoami uid
        ruinit rush rapplets
    )
    local package_args=() package
    for package in "${packages[@]}"; do
        package_args+=(-p "$package")
    done
    # Select the per-architecture user linker script. x86_64 uses
    # user.ld (0x800_0000_0000); other ISAs get their own linker scripts.
    local user_ld="$SRC/crates/userspace/user.ld"
    case "$arch" in
        aarch64)  user_ld="$SRC/crates/userspace/user-aarch64.ld" ;;
        riscv64)  user_ld="$SRC/crates/userspace/user-riscv64.ld" ;;
        loongarch64) user_ld="$SRC/crates/userspace/user-loongarch64.ld" ;;
    esac

    local user_rustflags="-C link-arg=-T$user_ld -C link-arg=-no-pie -C link-arg=--fatal-warnings"
    {
        RUSTFLAGS="$user_rustflags" cargo build --release --bins "${package_args[@]}" \
            --target "$kernel_target_str" || return 1
        if [[ "${SMOKE_FIXTURES:-0}" == 1 ]]; then
            RUSTFLAGS="$user_rustflags" cargo build --release -p ucoreutils --bin tar --bin gzip --bin awk \
                --target "$kernel_target_str" || return 1
        fi
    } 2>&1 | tee "$LOG_DIR/${arch}-bins.log"

    # 4. Stage binaries into the system tree.
    stage_binaries "$arch" "$out"

    # 5. Copy the kernel ELF.
    local target_dir="$SRC/target/$kernel_target_str/release"
    if [[ -f "$target_dir/kernel" ]]; then
        cp "$target_dir/kernel" "$out/system/EFI/MINIX/kernel.elf"
    fi

    # 7. Create default /etc/rc.
    create_rc_script "$out/system/etc"
    if [[ "${SMOKE_FIXTURES:-0}" == 1 ]]; then
        cp "$target_dir/smoke-abi" "$out/system/sbin/smoke-abi"
        cp "$target_dir/tar" "$out/system/sbin/tar"
        cp "$target_dir/gzip" "$out/system/sbin/gzip"
        cp "$target_dir/awk" "$out/system/sbin/awk"
        local row
        for row in {00..49}; do
            printf 'Row%s\tABCDEFGHIJK %s\n' "$row" "$row"
        done > "$out/system/etc/smoke-tabs"
        for row in {00..49}; do
            printf 'Row%s   ABCDEFGHIJK %s\n' "$row" "$row"
        done > "$out/system/etc/smoke-text"
        tail -n 3 "$out/system/etc/smoke-text" > "$out/system/etc/smoke-tail"
        printf 'Console UTF-8: 键盘输入与滚屏\n' > "$out/system/etc/smoke-utf8"
        printf '中文X\tMIXED\n' > "$out/system/etc/smoke-wide-tab"
        printf '中文X   MIXED\n' > "$out/system/etc/smoke-wide-spaces"
    fi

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

    # 9b. startup.nsh at the ESP root. The UEFI shell auto-runs it after
    #    its countdown, so boot works even when the firmware's NVRAM
    #    (fresh/blank RISCV_VIRT_VARS.fd & co.) boots the shell instead of
    #    the \EFI\BOOT fallback loader. The shell resolves the script's
    #    own filesystem, so a relative path is enough.
    cat > "$out/system/startup.nsh" <<EOF
@echo -off
EFI\BOOT\\$efi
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
    echo "  efi <arch>                  build only the UEFI bootloader .efi for <arch>"
    echo "                              (into build/<arch>/efi/BOOT<ARCH>.EFI)"
    echo "  iso <arch>                  build only the ISO/IMG for <arch> (assumes ELF exists)"
    echo ""
    echo "Outputs:"
    echo "  build/<arch>/system/        system root with EFI/ tree"
    echo "  build/<arch>/image.iso      bootable UEFI ISO"
    echo "  build/<arch>/image.img      bootable GPT disk image"
    echo "  build/<arch>/initramfs.cpio cpio archive of system/"
    echo "  SMOKE_FIXTURES=1 writes to build/smoke/<arch>/ instead"
    echo "  MINIX_BUILD_DIR overrides the build/ root for image outputs"
    echo "  MINIX_LOG_DIR overrides the logs/ root for build diagnostics"
    echo "  MINIX_CHECK_NO_WARNINGS=1 fails check if any compiler warning is found"
    exit 0
fi

cmd="$1"; shift || true

case "$cmd" in
    clean)
        if [[ -n "${MINIX_BUILD_DIR:-}" ]]; then
            echo "clean only supports the default build root; unset MINIX_BUILD_DIR first" >&2
            exit 1
        fi
        rm -rf "$ROOT/build" "$ROOT/logs"
        echo "cleaned $ROOT/build and $ROOT/logs"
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
        check_log="$LOG_DIR/${arch}-check.log"
        if ! {
            cargo check --workspace --exclude bootloader --exclude isoimage --exclude build --exclude efiwrap --features kernel/smp --target "$kt" &&
            cargo check -p isoimage -p build -p efiwrap &&
            cargo check -p bootloader --target "$(uefi_target "$arch")"
        } > "$check_log" 2>&1; then
            tail -n 60 "$check_log" >&2
            echo "check failed: $arch (see $check_log)" >&2
            exit 1
        fi
        warnings="$(awk '/^warning: / && !/^warning: `[^`]+` \(.*\) generated [0-9]+ warnings?/ { count++ } END { print count+0 }' "$check_log")"
        if [[ "${MINIX_CHECK_NO_WARNINGS:-0}" == 1 && "$warnings" != 0 ]]; then
            echo "check failed: $arch emitted $warnings warning(s) (see $check_log)" >&2
            exit 1
        fi
        echo "check passed: $arch ($warnings warning(s); see $check_log)"
        ;;
    efi)
        # Build only the UEFI bootloader .efi for one architecture.
        arch="${1:?architecture required: x86_64|aarch64|riscv64|loongarch64}"
        has_uefi_bootloader "$arch" || { echo "unsupported arch: $arch" >&2; exit 1; }
        efi="$(efi_name "$arch")"
        dest="$BUILD/$arch/efi"
        mkdir -p "$dest"
        build_bootloader_efi "$arch" "$dest/$efi" || exit 1
        echo ">>> done: $dest/$efi"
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
