//! Build a bootable UEFI ISO / disk image from the `build/$ARCH/system`
//! tree produced by `cargo`.
//!
//! Usage:
//!
//! ```text
//! isoimage <arch> <system_root> <out_dir>
//! ```
//!
//! Produces:
//! * `out_dir/image.iso` – UEFI-only bootable hybrid ISO
//! * `out_dir/image.img` – GPT disk image (ESP + root partition)

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use isobemak::{build_iso, BootInfo, IsoImage, IsoImageFile, UefiBootInfo};

mod gpt_disk;

fn main() {
    let mut args = env::args().skip(1);
    let arch = args.next().expect("usage: isoimage <arch> <system_root> <out_dir>");
    let system = args.next().expect("missing system root");
    let out = args.next().expect("missing output dir");
    let system = PathBuf::from(system);
    let out = PathBuf::from(out);
    fs::create_dir_all(&out).expect("create out dir");

    build_uefi_efi(&arch, &system, &out);
    build_iso_image(&arch, &system, &out);
    build_disk_image(&arch, &system, &out);

    println!("[isoimage] {} done: iso={} img={}",
        arch,
        out.join("image.iso").display(),
        out.join("image.img").display(),
    );
}

fn build_uefi_efi(arch: &str, system: &Path, out: &Path) {
    // Find the bootloader .efi for this architecture.
    let src = match arch {
        "x86_64" => system.join("EFI/BOOT/BOOTX64.EFI"),
        "aarch64" => system.join("EFI/BOOT/BOOTAA64.EFI"),
        "riscv64" => system.join("EFI/BOOT/BOOTRISCV64.EFI"),
        "i386" => system.join("EFI/BOOT/BOOTIA32.EFI"),
        "loongarch64" => system.join("EFI/BOOT/BOOTLOONGARCH64.EFI"),
        other => panic!("unsupported arch: {}", other),
    };
    if !src.exists() {
        eprintln!("[isoimage] WARN: missing {} (bootloader not built)", src.display());
    }
    // The file is already placed by the build script – nothing to do here.
    let _ = out;
}

fn build_iso_image(arch: &str, system: &Path, out: &Path) {
    // Collect files to embed in the ISO root. We put the whole system
    // directory at the root for simplicity.
    let mut files = Vec::new();
    collect_files(system, "", &mut files);

    let efi_name = match arch {
        "x86_64" => "BOOTX64.EFI",
        "aarch64" => "BOOTAA64.EFI",
        "riscv64" => "BOOTRISCV64.EFI",
        "i386" => "BOOTIA32.EFI",
        "loongarch64" => "BOOTLOONGARCH64.EFI",
        _ => "BOOTX64.EFI",
    };

    let boot_src = system.join("EFI/BOOT").join(efi_name);
    let kernel_src = system.join("EFI/MINIX/kernel.elf");
    let uefi = if boot_src.exists() {
        Some(UefiBootInfo {
            boot_image: boot_src,
            kernel_image: kernel_src,
            destination_in_iso: format!("EFI/BOOT/{}", efi_name),
            additional_efi_boot_files: vec![],
            grub_cfg_content: None,
        })
    } else {
        None
    };

    let image = IsoImage {
        volume_id: Some("MINIX3RUST".to_string()),
        files,
        boot_info: BootInfo {
            bios_boot: None,
            uefi_boot: uefi,
        },
        layout_profile: Default::default(),
    };

    let iso_path = out.join("image.iso");
    if let Err(e) = build_iso(&iso_path, &image, true) {
        eprintln!("[isoimage] build_iso failed: {}", e);
    }
}

fn collect_files(base: &Path, prefix: &str, out: &mut Vec<IsoImageFile>) {
    let entries = match fs::read_dir(base) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() { name.clone() } else { format!("{}/{}", prefix, name) };
        if p.is_dir() {
            collect_files(&p, &rel, out);
        } else {
            out.push(IsoImageFile {
                source: p,
                destination: rel,
            });
        }
    }
}

fn build_disk_image(arch: &str, system: &Path, out: &Path) {
    let img_path = out.join("image.img");
    if let Err(e) = gpt_disk::build_gpt_image(arch, system, &img_path) {
        eprintln!("[isoimage] GPT build failed: {}", e);
    }
}
