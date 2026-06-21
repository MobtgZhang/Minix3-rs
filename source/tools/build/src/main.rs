//! Build orchestrator helper for the host build process.
//!
//! This binary is invoked by `build.sh` to perform the host-side piece
//! of the build (image generation). All actual `cargo` invocations are
//! done by `build.sh`.

use std::env;
use std::process::{Command, exit};

fn main() {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    match cmd.as_str() {
        "iso" => iso(args.collect()),
        "img" => img(args.collect()),
        other => {
            eprintln!("unknown build subcommand: {}", other);
            exit(1);
        }
    }
}

fn iso(args: Vec<String>) {
    let status = Command::new("cargo")
        .args(["run", "--release", "--bin", "isoimage", "--"])
        .args(&args)
        .status();
    if let Ok(s) = status {
        if !s.success() {
            exit(1);
        }
    } else {
        exit(1);
    }
}

fn img(args: Vec<String>) {
    iso(args);
}
