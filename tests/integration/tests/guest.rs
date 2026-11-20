use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const ARCHES: [&str; 4] = ["x86_64", "aarch64", "riscv64", "loongarch64"];
const BOOT_FILES: [&str; 4] = [
    "BOOTX64.EFI",
    "BOOTAA64.EFI",
    "BOOTRISCV64.EFI",
    "BOOTLOONGARCH64.EFI",
];

fn collect_files(root: &Path, relative: &Path, files: &mut BTreeSet<PathBuf>) {
    let dir = root.join(relative);
    for entry in fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display())) {
        let entry = entry.expect("could not enumerate system files");
        let path = relative.join(entry.file_name());
        if entry
            .file_type()
            .expect("could not inspect system file")
            .is_dir()
        {
            collect_files(root, &path, files);
        } else {
            files.insert(path);
        }
    }
}

struct GuestMatrix {
    root: PathBuf,
    build_dir: PathBuf,
    log_dir: PathBuf,
}

impl GuestMatrix {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let log_root = env::var_os("MINIX_SMOKE_LOG_DIR")
            .map_or_else(|| root.join("logs"), |dir| root.join(dir));
        let log_dir = log_root.join(format!("integration-{}", std::process::id()));
        let build_dir = env::var_os("MINIX_BUILD_DIR").map_or_else(
            || root.join("build"),
            |dir| env::current_dir().expect("no current directory").join(dir),
        );
        Self {
            root,
            build_dir,
            log_dir,
        }
    }

    fn require_images(&self, media: &str, fixtures: bool) {
        let (images, build) = if fixtures {
            (
                self.build_dir.join("smoke"),
                "SMOKE_FIXTURES=1 bash build.sh all",
            )
        } else {
            (self.build_dir.clone(), "bash build.sh all")
        };
        let image = if media == "disk" {
            "image.img"
        } else {
            "image.iso"
        };
        for arch in ARCHES {
            let path = images.join(arch).join(image);
            assert!(
                path.is_file(),
                "missing {}; run {build} first",
                path.display()
            );
        }
    }

    fn verify_system_files(&self, images: &Path) {
        let mut baseline = None;
        for (arch, boot_file) in ARCHES.into_iter().zip(BOOT_FILES) {
            let mut files = BTreeSet::new();
            collect_files(&images.join(arch).join("system"), Path::new(""), &mut files);
            let boot_file = Path::new("EFI/BOOT").join(boot_file);
            assert!(
                files.remove(&boot_file),
                "{arch} missing {}",
                boot_file.display()
            );
            if let Some(x86_files) = &baseline {
                assert!(
                    files == *x86_files,
                    "{arch} staged-file mismatch: missing={:?}, extra={:?}",
                    x86_files.difference(&files).collect::<Vec<_>>(),
                    files.difference(x86_files).collect::<Vec<_>>()
                );
            } else {
                baseline = Some(files);
            }
        }
    }

    fn run(&self, script: &str, arch: &str, media: &str, options: &[&str]) {
        let status = Command::new("python3")
            .current_dir(&self.root)
            .env("MINIX_BUILD_DIR", &self.build_dir)
            .args([script, arch, "--media", media, "--log-dir"])
            .arg(&self.log_dir)
            .args(options)
            .status()
            .expect("could not start QEMU test runner");
        assert!(
            status.success(),
            "{script} {arch} {media} {options:?} failed; see {}",
            self.log_dir.display()
        );
    }
}

fn smoke_matrix(media: &str) {
    let matrix = GuestMatrix::new();
    matrix.require_images(media, true);
    matrix.verify_system_files(&matrix.build_dir.join("smoke"));
    for arch in ARCHES {
        let mut options = vec!["--timeout", "145", "--display"];
        if arch != "x86_64" {
            options.push("--compare-x86");
        }
        matrix.run("tools/qemu/smoke.py", arch, media, &options);
    }
}

fn firmware_matrix(media: &str) {
    let matrix = GuestMatrix::new();
    matrix.require_images(media, false);
    matrix.verify_system_files(&matrix.build_dir);
    for arch in ARCHES {
        let mut options = vec!["--firmware-boot-picker"];
        if media == "disk" {
            options.push("--select-firmware-entry");
        }
        matrix.run("tools/qemu/uefi-menu.py", arch, media, &options);
        if matches!(arch, "aarch64" | "riscv64") {
            matrix.run("tools/qemu/uefi-menu.py", arch, media, &["--compact-logo"]);
        }
    }
}

#[test]
#[ignore = "requires four ordinary and four fixture system trees"]
fn staged_files_match_x86_64() {
    let matrix = GuestMatrix::new();
    matrix.verify_system_files(&matrix.build_dir);
    matrix.verify_system_files(&matrix.build_dir.join("smoke"));
}

#[test]
#[ignore = "requires QEMU, UEFI firmware, and four guest images built with SMOKE_FIXTURES=1"]
fn boot_disk_and_run_guest_workload() {
    smoke_matrix("disk");
}

#[test]
#[ignore = "requires QEMU, UEFI firmware, and four guest images built with SMOKE_FIXTURES=1"]
fn boot_iso_and_run_guest_workload() {
    smoke_matrix("iso");
}

#[test]
#[ignore = "requires QEMU, UEFI firmware, and four ordinary boot images"]
fn boot_disk_through_native_firmware_menu() {
    firmware_matrix("disk");
}

#[test]
#[ignore = "requires QEMU, UEFI firmware, and four ordinary boot images"]
fn boot_iso_through_native_firmware_menu() {
    firmware_matrix("iso");
}
