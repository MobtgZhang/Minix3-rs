//! Package a staged system as a UEFI ISO and a GPT disk image.
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use isobemak::{BootInfo, DiskLayout, IsoBuilder, IsoImageFile, IsoRegion, UefiBootInfo};
use std::io::{Seek, SeekFrom, Write};

mod efi;
mod gpt_disk;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: isoimage <arch> <system_root> <out_dir>".into());
    }
    let arch = &args[0];
    let system = PathBuf::from(&args[1]);
    let out = PathBuf::from(&args[2]);
    let efi_name = match arch.as_str() {
        "x86_64" => "BOOTX64.EFI",
        "aarch64" => "BOOTAA64.EFI",
        "riscv64" => "BOOTRISCV64.EFI",
        "loongarch64" => "BOOTLOONGARCH64.EFI",
        _ => return Err(format!("unsupported architecture: {arch}").into()),
    };
    // Validate the boot contract before creating any output files.
    for relative in [
        format!("EFI/BOOT/{efi_name}"),
        "EFI/MINIX/kernel.elf".into(),
        "EFI/MINIX/initramfs.cpio".into(),
    ] {
        let path = system.join(relative);
        if !path.is_file() || fs::metadata(&path)?.len() == 0 {
            return Err(format!("missing or empty boot file: {}", path.display()).into());
        }
    }
    efi::validate(&fs::read(system.join("EFI/BOOT").join(efi_name))?, arch)?;
    fs::create_dir_all(&out)?;
    let mut files = Vec::new();
    collect_files(&system, "", &mut files)?;
    // The convenience hybrid builder hardcodes x86 paths. Reserve an
    // explicit FAT boot region, then place ISO file data after that region.
    let esp = gpt_disk::esp_image(&system)?;
    let esp_lba = 512u32; // 1 MiB, in ISO sectors (2048 bytes).
    let esp_sectors = (esp.len() / 2048) as u32;
    let mut builder = IsoBuilder::new();
    builder.set_volume_id(Some("MINIX3RUST".into()));
    builder.set_disk_layout(DiskLayout {
        partitions: vec![],
        iso_region: IsoRegion {
            data_start_lba: esp_lba + esp_sectors,
            total_sectors: 0,
        },
    });
    builder.set_boot_info(BootInfo {
        bios_boot: None,
        uefi_boot: Some(UefiBootInfo {
            boot_image: system.join("EFI/BOOT").join(efi_name),
            kernel_image: system.join("EFI/MINIX/kernel.elf"),
            destination_in_iso: format!("EFI/BOOT/{efi_name}"),
            additional_efi_boot_files: vec![],
            grub_cfg_content: None,
        }),
    });
    for file in files {
        builder.add_file(&file.destination, &file.source)?;
    }
    let iso_path = out.join("image.iso");
    let mut iso = fs::File::create(&iso_path)?;
    builder.build(&mut iso, &iso_path, Some(esp_lba), Some(esp_sectors))?;
    iso.seek(SeekFrom::Start(u64::from(esp_lba) * 2048))?;
    iso.write_all(&esp)?;
    iso.sync_all()?;
    drop(iso);
    gpt_disk::build_gpt_image(arch, &system, &out.join("image.img"))?;
    println!(
        "[isoimage] {arch} done: {} {}",
        out.join("image.iso").display(),
        out.join("image.img").display()
    );
    Ok(())
}

fn collect_files(base: &Path, prefix: &str, out: &mut Vec<IsoImageFile>) -> io::Result<()> {
    let mut entries = fs::read_dir(base)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 image path"))?;
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_files(&entry.path(), &relative, out)?;
        } else if kind.is_file() {
            out.push(IsoImageFile {
                source: entry.path(),
                destination: relative,
            });
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported image file type",
            ));
        }
    }
    Ok(())
}
