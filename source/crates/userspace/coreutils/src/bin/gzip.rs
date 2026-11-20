//! Compress and decompress gzip files via the ring-3 file ABI.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "../gzip.rs"]
mod gzip;

use alloc::{format, string::String, vec::Vec};
use gzip::{CodecResult, Sizes};
use ulib::oflag;

const USAGE: &str = "usage: gzip [-123456789cdftklv] [--] [FILE ...]\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Compress,
    Decompress,
    Test,
    List,
}

struct Options {
    mode: Mode,
    level: u8,
    stdout: bool,
    keep: bool,
    force: bool,
    verbose: bool,
}

impl Options {
    fn parse(args: &[String]) -> CodecResult<Option<(Self, Vec<&str>)>> {
        let mut options = Self {
            mode: Mode::Compress,
            level: 6,
            stdout: false,
            keep: false,
            force: false,
            verbose: false,
        };
        let mut files = Vec::new();
        let mut end = false;
        for arg in args {
            match arg.as_str() {
                "--" if !end => end = true,
                "-" => files.push("-"),
                _ if end || !arg.starts_with('-') => files.push(arg.as_str()),
                "--help" => return Ok(None),
                "--stdout" => options.stdout = true,
                "--compress" => options.mode = Mode::Compress,
                "--decompress" => options.mode = Mode::Decompress,
                "--test" => options.mode = Mode::Test,
                "--list" => options.mode = Mode::List,
                "--force" => options.force = true,
                "--keep" => options.keep = true,
                "--verbose" => options.verbose = true,
                _ => {
                    for flag in arg.bytes().skip(1) {
                        match flag {
                            b'h' | b'H' => return Ok(None),
                            b'c' => options.stdout = true,
                            b'd' => options.mode = Mode::Decompress,
                            b't' => options.mode = Mode::Test,
                            b'l' => options.mode = Mode::List,
                            b'f' => options.force = true,
                            b'k' => options.keep = true,
                            b'v' => options.verbose = true,
                            b'1'..=b'9' => options.level = flag - b'0',
                            _ => return Err("unknown option"),
                        }
                    }
                }
            }
        }
        if files.is_empty() {
            files.push("-");
        }
        Ok(Some((options, files)))
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    let _ = write_all(2, format!("gzip: {info}\n").as_bytes());
    ulib::exit(134);
}

struct File(i32);

fn check_path(path: &str) -> CodecResult<()> {
    let prefix = if path.starts_with('/') {
        0
    } else {
        ulib::getcwd().trim_end_matches('/').len() + 1
    };
    if path.is_empty() || prefix + path.len() > 63 {
        return Err("invalid path length");
    }
    Ok(())
}

impl File {
    fn open(path: &str, flags: u64) -> CodecResult<Self> {
        check_path(path)?;
        let fd = ulib::open(path, flags);
        if fd < 0 {
            Err("cannot open file")
        } else {
            Ok(Self(fd))
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        ulib::close(self.0);
    }
}

fn write_all(fd: i32, mut bytes: &[u8]) -> CodecResult<()> {
    while !bytes.is_empty() {
        let written = ulib::write(fd, bytes);
        if written <= 0 {
            return Err("write failed");
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

fn convert(options: &Options, input: i32, output: Option<i32>) -> CodecResult<Sizes> {
    let read =
        |bytes: &mut [u8]| usize::try_from(ulib::read(input, bytes)).map_err(|_| "read failed");
    let write = |bytes: &[u8]| match output {
        Some(fd) => write_all(fd, bytes),
        None => Ok(()),
    };
    match options.mode {
        Mode::Compress => gzip::compress(options.level, read, write),
        _ => gzip::decompress(read, write),
    }
}

fn convert_file(options: &Options, input: i32, path: &str) -> CodecResult<Sizes> {
    let name = if options.mode == Mode::Compress {
        format!("{path}.gz")
    } else {
        String::from(
            path.strip_suffix(".gz")
                .filter(|name| !name.is_empty())
                .ok_or("expected .gz suffix")?,
        )
    };
    check_path(&name)?;
    if let Some(info) = ulib::stat(&name) {
        if !options.force || info.is_dir {
            return Err("output already exists");
        }
    }
    let directory = name
        .rsplit_once('/')
        .map_or("", |(dir, _)| &name[..=dir.len()]);
    let temporary = (0..16)
        .map(|attempt| format!("{directory}.gzip-{}-{attempt}", ulib::getpid()))
        .find(|candidate| ulib::stat(candidate).is_none())
        .ok_or("cannot allocate temporary path")?;
    let output = File::open(&temporary, oflag::WRONLY | oflag::CREAT | oflag::TRUNC)?;
    let result = convert(options, input, Some(output.0));
    drop(output);
    let result = result.and_then(|sizes| {
        if let Some(info) = ulib::stat(&name) {
            if !options.force || info.is_dir || ulib::unlink(&name) != 0 {
                return Err("cannot replace output");
            }
        }
        if ulib::rename(&temporary, &name) != 0 {
            return Err("cannot install output");
        }
        Ok(sizes)
    });
    if result.is_err() {
        ulib::unlink(&temporary);
    } else if !options.keep && ulib::unlink(path) != 0 {
        return Err("cannot remove input");
    }
    result
}

fn run(options: &Options, path: &str) -> CodecResult<()> {
    let input = if path == "-" {
        None
    } else {
        Some(File::open(path, oflag::RDONLY)?)
    };
    let fd = input.as_ref().map_or(0, |file| file.0);
    let sizes = match options.mode {
        Mode::Test | Mode::List => convert(options, fd, None)?,
        _ if options.stdout || path == "-" => convert(options, fd, Some(1))?,
        _ => convert_file(options, fd, path)?,
    };
    if options.mode == Mode::List {
        write_all(
            1,
            format!("{} {} {path}\n", sizes.compressed, sizes.uncompressed).as_bytes(),
        )?;
    }
    if options.verbose {
        write_all(
            2,
            format!(
                "{path}: {} uncompressed bytes, {} compressed bytes\n",
                sizes.uncompressed, sizes.compressed
            )
            .as_bytes(),
        )?;
    }
    Ok(())
}

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    match Options::parse(args.get(1..).unwrap_or_default()) {
        Ok(Some((options, files))) => {
            let mut failed = false;
            for path in files {
                if let Err(error) = run(&options, path) {
                    let _ = write_all(2, format!("gzip: {path}: {error}\n").as_bytes());
                    failed = true;
                }
            }
            i32::from(failed)
        }
        Ok(None) => i32::from(write_all(1, USAGE.as_bytes()).is_err()),
        Err(error) => {
            let _ = write_all(2, format!("gzip: {error}\n{USAGE}").as_bytes());
            1
        }
    }
}
