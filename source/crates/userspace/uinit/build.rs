//! Build script: link every binary in this crate with the shared user
//! linker script (base 0x800_0000_0000) as a static, non-PIE image.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let script = manifest
        .parent()
        .unwrap()
        .join("user.ld");
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rustc-link-arg-bins=-T{}", script.display());
    println!("cargo:rustc-link-arg-bins=-no-pie");
    println!("cargo:rustc-link-arg-bins=--no-dynamic-linker");
}
