//! Minimal ESP (EFI System Partition) image builder.

use std::fs;
use std::io::Write;
use std::path::Path;

pub fn build_esp(arch: &str, system: &Path, out: &Path) -> std::io::Result<()> {
    let _ = arch;
    let _ = system;
    let _ = out;
    Ok(())
}
