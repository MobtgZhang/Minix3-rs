use alloc::{format, string::String, vec::Vec};

#[derive(Clone, Copy)]
struct Clause {
    who: u32,
    op: u8,
    bits: u32,
}

enum Mode {
    Octal(u32),
    Symbolic(Vec<Clause>),
}

impl Mode {
    fn parse(text: &str) -> Option<Self> {
        if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
            let mode = u32::from_str_radix(text, 8).ok()?;
            return (mode <= 0o7777).then_some(Self::Octal(mode));
        }
        let clauses = text
            .split(',')
            .map(|clause| {
                let mut bytes = clause.bytes();
                let mut who = 0;
                let op = loop {
                    match bytes.next()? {
                        b'u' => who |= 0o4700,
                        b'g' => who |= 0o2070,
                        b'o' => who |= 0o1007,
                        b'a' => who |= 0o7777,
                        op @ (b'+' | b'-' | b'=') => break op,
                        _ => return None,
                    }
                };
                if who == 0 {
                    who = 0o7777;
                }
                let mut bits = 0;
                for byte in bytes {
                    bits |= match byte {
                        b'r' => 0o444,
                        b'w' => 0o222,
                        b'x' => 0o111,
                        b's' => 0o6000,
                        b't' => 0o1000,
                        _ => return None,
                    };
                }
                Some(Clause {
                    who,
                    op,
                    bits: bits & who,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self::Symbolic(clauses))
    }

    fn apply(&self, current: u32) -> u32 {
        match self {
            Self::Octal(mode) => *mode,
            Self::Symbolic(clauses) => {
                clauses
                    .iter()
                    .fold(current & 0o7777, |mode, clause| match clause.op {
                        b'+' => mode | clause.bits,
                        b'-' => mode & !clause.bits,
                        _ => (mode & !clause.who) | clause.bits,
                    })
            }
        }
    }
}

fn append_children(path: &str, pending: &mut Vec<String>) -> bool {
    let fd = ulib::open(path, ulib::oflag::RDONLY);
    if fd < 0 {
        return false;
    }
    let mut buf = [0; ulib::DIRENT_SIZE * 8];
    let read_ok = loop {
        let result = unsafe {
            ulib::syscall(
                ulib::nr::GETDENTS,
                fd as u64,
                buf.as_mut_ptr() as u64,
                buf.len() as u64,
            )
        };
        if result <= 0 {
            break result == 0;
        }
        let count = result as usize;
        if count > buf.len() / ulib::DIRENT_SIZE {
            break false;
        }
        for record in buf[..count * ulib::DIRENT_SIZE].chunks_exact(ulib::DIRENT_SIZE) {
            let (_, name) = ulib::dirent_name(record);
            if !matches!(name.as_str(), "" | "." | "..") {
                pending.push(format!("{}/{}", path.trim_end_matches('/'), name));
            }
        }
    };
    ulib::close(fd);
    read_ok
}

pub fn run(args: &[String]) -> i32 {
    let mut operands = args.iter().skip(1).peekable();
    let mut recursive = false;
    while let Some(option) = operands.peek() {
        match option.as_str() {
            "-R" | "--recursive" => recursive = true,
            "--" => {
                operands.next();
                break;
            }
            _ => break,
        }
        operands.next();
    }
    let Some(text) = operands.next().filter(|_| operands.peek().is_some()) else {
        ulib::println!("usage: chmod [-R] MODE FILE...");
        return 1;
    };
    let Some(mode) = Mode::parse(text) else {
        ulib::println!("chmod: invalid mode {}", text);
        return 1;
    };

    let mut pending: Vec<_> = operands.rev().cloned().collect();
    let mut failed = false;
    while let Some(path) = pending.pop() {
        let stat = (path.len() < 256 && !path.is_empty())
            .then(|| ulib::stat(&path))
            .flatten();
        let Some(stat) = stat else {
            ulib::println!("chmod: cannot access {}", path);
            failed = true;
            continue;
        };
        if recursive && stat.is_dir && !append_children(&path, &mut pending) {
            ulib::println!("chmod: cannot read directory {}", path);
            failed = true;
        }
        if ulib::chmod(&path, mode.apply(stat.mode)) < 0 {
            ulib::println!("chmod: cannot chmod {}", path);
            failed = true;
        }
    }
    i32::from(failed)
}
