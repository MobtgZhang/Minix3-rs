//! CLI wrapper around the `efiwrap` library: converts a statically
//! linked riscv64 / loongarch64 bootloader ELF into a PE32+ UEFI
//! application.
//!
//! Usage: efiwrap <arch> <input.elf> <output.pe>

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use efiwrap::{convert, machine_ids_for};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 || args[1].is_empty() {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "usage: {} <riscv64|loongarch64> <input.elf> <output.efi>", args[0]);
        return ExitCode::from(2);
    }
    let arch = &args[1];
    let input = PathBuf::from(&args[2]);
    let output = PathBuf::from(&args[3]);
    if let Err(error) = run(arch, &input, &output) {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "efiwrap: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(arch: &str, input: &Path, output: &Path) -> Result<(), String> {
    let ids = machine_ids_for(arch)
        .ok_or_else(|| format!("unsupported architecture: {arch}"))?;
    let elf = std::fs::read(input).map_err(|e| format!("cannot read {}: {e}", input.display()))?;
    let pe = convert(&elf, arch).map_err(|e| e.to_string())?;

    // Safety net against a mismatched input: the converter already
    // checked the ELF machine, but the produced PE must carry the
    // matching PE machine and EFI-application subsystem too.
    let pe_machine = u16::from_le_bytes(pe.get(0x84..0x86).ok_or("truncated PE")?.try_into().unwrap());
    // OptionalHeader starts at 0x98; Subsystem lives at +0x44.
    let subsystem =
        u16::from_le_bytes(pe.get(0xdc..0xde).ok_or("truncated PE")?.try_into().unwrap());
    if pe_machine != ids.pe_machine || subsystem != 0x000A {
        return Err(format!(
            "internal inconsistency: machine 0x{pe_machine:04x} subsystem {subsystem}"
        ));
    }

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::write(output, &pe).map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    println!(
        "efiwrap: {} ({}) -> {} ({} bytes, arch {})",
        input.display(),
        elf.len(),
        output.display(),
        pe.len(),
        arch
    );
    Ok(())
}
