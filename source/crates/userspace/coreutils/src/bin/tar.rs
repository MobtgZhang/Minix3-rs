//! Create, list, and extract uncompressed ustar archives.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::{format, string::String};
use core::ops::Range;
use ulib::oflag;

const BLOCK: usize = 512;
const NAME: Range<usize> = 0..100;
const MODE: Range<usize> = 100..108;
const UID: Range<usize> = 108..116;
const GID: Range<usize> = 116..124;
const SIZE: Range<usize> = 124..136;
const MTIME: Range<usize> = 136..148;
const CHECKSUM: Range<usize> = 148..156;
const TYPE: usize = 156;
const MAGIC: Range<usize> = 257..263;
const PREFIX: Range<usize> = 345..500;

type TarResult<T> = Result<T, String>;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    diagnostic(&format!("{info}"));
    ulib::exit(134)
}

fn diagnostic(message: &str) {
    let _ = ulib::write(2, format!("tar: {message}\n").as_bytes());
}

struct File(i32);

impl File {
    fn open(path: &str, flags: u64) -> TarResult<Self> {
        let base = if path.starts_with('/') {
            0
        } else {
            ulib::getcwd().trim_end_matches('/').len() + 1
        };
        if path.is_empty() || base + path.len() > 63 {
            return Err(format!("invalid path length: {path}"));
        }
        let fd = ulib::open(path, flags);
        if fd < 0 {
            return Err(format!("cannot open {path}: {fd}"));
        }
        Ok(Self(fd))
    }
}

impl Drop for File {
    fn drop(&mut self) {
        ulib::close(self.0);
    }
}

fn read_exact(fd: i32, mut bytes: &mut [u8]) -> TarResult<()> {
    while !bytes.is_empty() {
        let read = ulib::read(fd, bytes);
        if read <= 0 {
            return Err(if read == 0 {
                "unexpected end of file".into()
            } else {
                format!("read failed: {read}")
            });
        }
        bytes = &mut bytes[read as usize..];
    }
    Ok(())
}

fn write_all(fd: i32, mut bytes: &[u8]) -> TarResult<()> {
    while !bytes.is_empty() {
        let written = ulib::write(fd, bytes);
        if written <= 0 {
            return Err(format!("write failed: {written}"));
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

fn transfer(src: i32, dst: Option<i32>, mut bytes: u64) -> TarResult<()> {
    let mut buffer = [0; BLOCK];
    while bytes != 0 {
        let count = bytes.min(BLOCK as u64) as usize;
        read_exact(src, &mut buffer[..count])?;
        if let Some(fd) = dst {
            write_all(fd, &buffer[..count])?;
        }
        bytes -= count as u64;
    }
    Ok(())
}

fn padding(size: u64) -> usize {
    (BLOCK - (size % BLOCK as u64) as usize) % BLOCK
}

fn octal(bytes: &[u8]) -> TarResult<u64> {
    let text = core::str::from_utf8(bytes).map_err(|_| "invalid octal field")?;
    u64::from_str_radix(
        text.trim_end_matches(['\0', ' ']).trim_start_matches(' '),
        8,
    )
    .map_err(|_| "invalid octal field".into())
}

fn set_octal(field: &mut [u8], value: u64) -> TarResult<()> {
    let width = field.len() - 1;
    let digits = format!("{value:0width$o}");
    if digits.len() != width {
        return Err("number does not fit ustar header".into());
    }
    field[..width].copy_from_slice(digits.as_bytes());
    Ok(())
}

fn checksum(header: &[u8; BLOCK]) -> u64 {
    header[..CHECKSUM.start]
        .iter()
        .chain(&header[CHECKSUM.end..])
        .map(|byte| u64::from(*byte))
        .sum::<u64>()
        + 8 * u64::from(b' ')
}

fn create(archive: i32, files: &[String], verbose: bool) -> TarResult<()> {
    for file in files {
        let path = file.trim_end_matches('/');
        let name = path.trim_start_matches('/');
        if name.is_empty() || name.len() > NAME.len() || name.split('/').any(|part| part == "..") {
            return Err(format!("invalid archive member: {file}"));
        }
        let stat = ulib::stat(path).ok_or_else(|| format!("cannot stat {path}"))?;
        let (source, size, kind) = if stat.is_dir {
            (None, 0, b'5')
        } else {
            (Some(File::open(path, oflag::RDONLY)?), stat.size, b'0')
        };
        let mut header = [0; BLOCK];
        header[..name.len()].copy_from_slice(name.as_bytes());
        set_octal(&mut header[MODE], u64::from(stat.mode & 0o7777))?;
        set_octal(&mut header[UID], u64::from(stat.uid))?;
        set_octal(&mut header[GID], u64::from(stat.gid))?;
        set_octal(&mut header[SIZE], size)?;
        set_octal(&mut header[MTIME], 0)?;
        header[TYPE] = kind;
        header[MAGIC].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let sum = checksum(&header);
        set_octal(&mut header[CHECKSUM.start..CHECKSUM.end - 1], sum)?;
        header[CHECKSUM.end - 1] = b' ';
        write_all(archive, &header)?;
        if let Some(source) = source {
            transfer(source.0, Some(archive), size)?;
            write_all(archive, &[0; BLOCK][..padding(size)])?;
        }
        if verbose {
            write_all(2, format!("{name}\n").as_bytes())?;
        }
    }
    write_all(archive, &[0; BLOCK * 2])
}

fn header_text(field: &[u8]) -> TarResult<&str> {
    let len = field
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(field.len());
    core::str::from_utf8(&field[..len]).map_err(|_| "non-UTF-8 member name".into())
}

fn read_archive(archive: i32, extraction: bool, verbose: bool) -> TarResult<()> {
    loop {
        let mut header = [0; BLOCK];
        read_exact(archive, &mut header)?;
        if header.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        if octal(&header[CHECKSUM])? != checksum(&header) {
            return Err("checksum mismatch".into());
        }
        let name = header_text(&header[NAME])?;
        let prefix = if &header[MAGIC] == b"ustar\0" {
            header_text(&header[PREFIX])?
        } else {
            ""
        };
        let path = if prefix.is_empty() {
            name.into()
        } else {
            format!("{prefix}/{name}")
        };
        let size = octal(&header[SIZE])?;
        let kind = header[TYPE];
        if extraction {
            let path = path.trim_end_matches('/');
            if path.is_empty() || path.starts_with('/') || path.split('/').any(|part| part == "..")
            {
                return Err(format!("unsafe archive member: {path}"));
            }
            match kind {
                0 | b'0' => {
                    let fd = File::open(path, oflag::WRONLY | oflag::CREAT | oflag::TRUNC)?;
                    transfer(archive, Some(fd.0), size)?;
                }
                b'5' if size == 0 => {
                    if !ulib::stat(path).is_some_and(|stat| stat.is_dir) && ulib::mkdir(path) < 0 {
                        return Err(format!("cannot create directory: {path}"));
                    }
                }
                _ => return Err(format!("unsupported archive member type: {path}")),
            }
            if verbose {
                ulib::println(path);
            }
        } else {
            if verbose {
                ulib::print(&format!(
                    "{}{:04o} {}/{} {:>11} {} ",
                    if kind == b'5' { 'd' } else { '-' },
                    octal(&header[MODE])?,
                    octal(&header[UID])?,
                    octal(&header[GID])?,
                    size,
                    octal(&header[MTIME])?
                ));
            }
            ulib::println(&path);
            transfer(archive, None, size)?;
        }
        transfer(archive, None, padding(size) as u64)?;
    }
}

fn run(args: &[String]) -> TarResult<()> {
    let mut mode = None;
    let mut verbose = false;
    let mut archive = None;
    let mut files = alloc::vec::Vec::new();
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        let flags = match arg.as_str() {
            "--help" | "-h" => {
                ulib::println("usage: tar -c|-t|-x [-v] [-f archive] [file ...]\nDirectories are stored as entries; specify their contents explicitly.");
                return Ok(());
            }
            "--create" => "c",
            "--list" => "t",
            "--extract" | "--get" => "x",
            "--verbose" => "v",
            "--file" => "f",
            arg if arg.starts_with("--file=") => {
                archive = Some(&arg[7..]);
                continue;
            }
            arg if arg.starts_with('-') && !arg.starts_with("--") => &arg[1..],
            arg if arg.starts_with("--") => return Err(format!("unsupported option: {arg}")),
            _ => {
                files.push(arg.clone());
                continue;
            }
        };
        for flag in flags.chars() {
            match flag {
                'c' | 't' | 'x' => {
                    if mode.replace(flag).is_some() {
                        return Err("specify exactly one operation".into());
                    }
                }
                'v' => verbose = true,
                'f' => archive = Some(args.next().ok_or("missing archive name")?.as_str()),
                _ => return Err(format!("unsupported option: -{flag}")),
            }
        }
    }
    let mode = mode.ok_or("specify -c, -t, or -x")?;
    if mode != 'c' && !files.is_empty() {
        return Err("member selection is not supported".into());
    }
    if mode == 'c' && archive.is_some_and(|path| files.iter().any(|file| file == path)) {
        return Err("archive output is also an input file".into());
    }
    let flags = if mode == 'c' {
        oflag::WRONLY | oflag::CREAT | oflag::TRUNC
    } else {
        oflag::RDONLY
    };
    let backing = archive
        .filter(|path| *path != "-")
        .map(|path| File::open(path, flags))
        .transpose()?;
    let fd = backing
        .as_ref()
        .map_or(i32::from(mode == 'c'), |file| file.0);
    match mode {
        'c' => create(fd, &files, verbose),
        _ => read_archive(fd, mode == 'x', verbose),
    }
}

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    match run(&ulib::argv_strs(argc, argv)) {
        Ok(()) => 0,
        Err(message) => {
            diagnostic(&message);
            1
        }
    }
}
