use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use ulib::{oflag, println};

#[derive(Clone, Copy)]
enum Lines {
    Last(usize),
    From(usize),
}

fn parse_count(text: &str) -> Option<Lines> {
    let (digits, from_start) = if let Some(digits) = text.strip_prefix('+') {
        (digits, true)
    } else {
        (text.strip_prefix('-').unwrap_or(text), false)
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let count = digits.parse::<usize>().ok()?;
    Some(if from_start {
        Lines::From(count.saturating_sub(1))
    } else {
        Lines::Last(count)
    })
}

fn parse_args(args: &[String]) -> Option<(Lines, Vec<&str>)> {
    let mut lines = Lines::Last(10);
    let mut files = Vec::new();
    let mut options = true;
    let mut args = args.iter().skip(1).map(String::as_str);
    while let Some(arg) = args.next() {
        if !options || arg == "-" || !arg.starts_with('-') {
            files.push(arg);
        } else if arg == "--" {
            options = false;
        } else if arg == "-n" || arg == "--lines" {
            lines = parse_count(args.next()?)?;
        } else if let Some(count) = arg
            .strip_prefix("--lines=")
            .or_else(|| arg.strip_prefix("-n"))
        {
            lines = parse_count(count)?;
        } else {
            lines = parse_count(arg)?;
        }
    }
    Some((lines, files))
}

fn write_all(mut bytes: &[u8]) -> Result<(), &'static str> {
    while !bytes.is_empty() {
        let written = ulib::write(1, bytes);
        if written <= 0 || written as usize > bytes.len() {
            return Err("write failed");
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

fn tail(fd: i32, lines: Lines) -> Result<(), &'static str> {
    if matches!(lines, Lines::Last(0)) {
        return Ok(());
    }
    let mut pending = Vec::new();
    let mut window = VecDeque::new();
    let mut lines = lines;
    let mut buffer = [0; 512];
    loop {
        let read = ulib::read(fd, &mut buffer);
        if read < 0 || read as usize > buffer.len() {
            return Err("read failed");
        }
        if read == 0 {
            break;
        }
        let mut chunk = &buffer[..read as usize];
        match &mut lines {
            Lines::From(skip) => {
                while *skip > 0 && !chunk.is_empty() {
                    if let Some(end) = chunk.iter().position(|&byte| byte == b'\n') {
                        *skip -= 1;
                        chunk = &chunk[end + 1..];
                    } else {
                        chunk = &[];
                    }
                }
                write_all(chunk)?;
            }
            Lines::Last(count) => {
                for part in chunk.split_inclusive(|&byte| byte == b'\n') {
                    pending.extend_from_slice(part);
                    if part.ends_with(b"\n") {
                        if window.len() == *count {
                            window.pop_front();
                        }
                        window.push_back(core::mem::take(&mut pending));
                    }
                }
            }
        }
    }
    if let Lines::Last(count) = lines {
        if !pending.is_empty() && window.len() == count {
            window.pop_front();
        }
        for line in window {
            write_all(&line)?;
        }
        write_all(&pending)?;
    }
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    let Some((lines, mut files)) = parse_args(args) else {
        println!("usage: tail [-n [+]N] [FILE ...]");
        return 1;
    };
    if files.is_empty() {
        files.push("-");
    }
    let mut status = 0;
    let mut header_written = false;
    for file in &files {
        let fd = if *file == "-" {
            0
        } else {
            ulib::open(file, oflag::RDONLY)
        };
        if fd < 0 {
            println!("tail: cannot open {}", *file);
            status = 1;
            continue;
        }
        if files.len() > 1 {
            if header_written {
                println!();
            }
            println!(
                "==> {} <==",
                if *file == "-" {
                    "standard input"
                } else {
                    *file
                }
            );
            header_written = true;
        }
        if let Err(error) = tail(fd, lines) {
            println!("tail: {}: {}", *file, error);
            status = 1;
        }
        if *file != "-" {
            ulib::close(fd);
        }
    }
    status
}
