//! Build script for the kernel binary: apply the custom linker script
//! that places the image at the architecture's physical RAM base.

use std::path::PathBuf;

/// Physical load address for each target architecture.
///
/// The kernel is copied by the UEFI bootloader to this address, so it must
/// lie inside the firmware's usable RAM and match `arch::kernel_phys_base()`.
fn kernel_phys_base(arch: &str) -> Option<u64> {
    match arch {
        "x86_64" => Some(0x00100000),
        "aarch64" => Some(0x40000000),
        "riscv64" => Some(0x80000000),
        "loongarch64" => Some(0x00100000),
        _ => None,
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let script = manifest.join("kernel.ld");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let base = kernel_phys_base(&arch).unwrap_or_else(|| {
        panic!("kernel/build.rs: unsupported target architecture {arch}");
    });

    println!("cargo:rerun-if-changed=kernel.ld");
    // Only the binary target links with the script; library builds and
    // cargo check for other targets stay unaffected.
    println!(
        "cargo:rustc-link-arg-bins=-T{}",
        script.display()
    );
    // Define KERNEL_PHYS_BASE for the linker script (`kernel.ld`).
    println!(
        "cargo:rustc-link-arg-bins=--defsym=KERNEL_PHYS_BASE={:#x}",
        base
    );
    // Emit a static, non-PIE image (also the target default for
    // x86_64-unknown-none, but be explicit for the entry address).
    println!("cargo:rustc-link-arg-bins=-no-pie");
    println!("cargo:rustc-link-arg-bins=--no-dynamic-linker");
}
