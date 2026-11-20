//! Minimal shell (`ush`) for Minix3-Rust.
//!
//! Features:
//! - Pipes: `cmd1 | cmd2` – fork, create pipe, child writes to pipe, parent reads
//! - Redirection: `>`, `<`, `>>` via VFS_OPEN before exec
//! - Builtins: `cd`, `pwd`, `echo $VAR`, `export VAR=value`, `read VAR`
//! - External commands: fork + PM_EXEC as usual
//! - Basic line editing with backspace support

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    idle()
}

fn idle() -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::info;

const PM: Endpoint = Endpoint::new(0x12);
const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const O_RDONLY: u32 = 0;
const O_WRONLY: u32 = 1;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o200;
const O_APPEND: u32 = 0o400;

const MAX_ARGS: usize = 16;
const MAX_ENV: usize = 16;
const MAX_LINE: usize = 256;
const MAX_PIPELINE: usize = 8;

// ─── Environment ─────────────────────────────────────────────────────────────

struct EnvVar {
    name: [u8; 24],
    name_len: u8,
    value: [u8; 48],
    value_len: u8,
}

impl EnvVar {
    const fn empty() -> Self {
        Self {
            name: [0u8; 24],
            value: [0u8; 48],
            name_len: 0,
            value_len: 0,
        }
    }
}

fn env_set(env: &mut [EnvVar], name: &str, value: &str) -> bool {
    let name_bytes = name.as_bytes();
    let value_bytes = value.as_bytes();
    let name_len = name_bytes.len();
    let value_len = value_bytes.len();
    if name_len == 0 || name_len > 24 || value_len > 48 {
        return false;
    }
    let slot = env.iter().position(|entry| &entry.name[..entry.name_len as usize] == name_bytes)
        .or_else(|| env.iter().position(|entry| entry.name_len == 0));
    let Some(slot) = slot else {
        return false;
    };
    let entry = &mut env[slot];
    entry.name[..name_len].copy_from_slice(name_bytes);
    entry.name_len = name_len as u8;
    entry.value[..value_len].copy_from_slice(value_bytes);
    entry.value_len = value_len as u8;
    true
}

// ─── IPC helpers ─────────────────────────────────────────────────────────────

fn pm_exit(status: i32) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::PM_EXIT);
    m.set_u32(4, status as u32);
    if libsys::ipc::sendrec(PM, &mut m).is_err() {
        return -5;
    }
    m.get_u32(4) as i32
}

fn send_vfs(call: u32, a1: u32, a2: u32, a3: u32, a4: u32, a5: u32, a6: u32) -> i32 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(call);
    m.set_u32(4, a1);
    m.set_u32(8, a2);
    m.set_u32(12, a3);
    m.set_u32(16, a4);
    m.set_u32(20, a5);
    m.set_u32(24, a6);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return -5;
    }
    m.get_u32(4) as i32
}

fn vfs_open(path: &str, flags: u32, mode: u32) -> Option<u32> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_OPEN);
    let mut buf = [0u8; 48];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(48, flags);
    msg.set_u32(52, mode);
    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    let result = msg.get_u32(4) as i32;
    if result < 0 {
        return None;
    }
    Some(result as u32)
}

fn vfs_close(fd: u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_CLOSE);
    msg.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut msg);
}

fn vfs_pipe(fds: &mut [u32; 2]) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_PIPE2);
    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return false;
    }
    fds[0] = msg.get_u32(4);
    fds[1] = msg.get_u32(8);
    true
}

// ─── TTY helpers ─────────────────────────────────────────────────────────────

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 0);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = libsys::ipc::sendrec(TTY, &mut m);
}

fn write_str(s: &str) {
    for byte in s.bytes() {
        write_byte(byte);
    }
}

fn read_byte() -> u8 {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0003);
    m.set_u32(4, 0);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    if libsys::ipc::sendrec(TTY, &mut m).is_ok() {
        m.get_u8(16)
    } else {
        0
    }
}

// ─── PM syscall wrappers ────────────────────────────────────────────────────

fn pm_fork() -> (i32, u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_FORK);
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return (-5, 0);
    }
    let err = msg.get_u32(4) as i32;
    let child_ep = msg.get_u32(8);
    (err, child_ep)
}

const EXEC_PATH_OFFSET: usize = 16;
const EXEC_PATH_CAPACITY: usize = common::consts::MSG_SIZE - 4 - EXEC_PATH_OFFSET;

fn pm_exec(path: &str) -> i32 {
    if path.len() >= EXEC_PATH_CAPACITY {
        return -Error::Msgsize.errno();
    }
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_EXEC);
    msg.write_bytes(EXEC_PATH_OFFSET, path.as_bytes());
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return -5;
    }
    msg.get_u32(4) as i32
}

fn pm_wait4(pid: u32) -> (u32, u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_WAIT4);
    msg.set_u32(4, pid);
    msg.set_u32(8, 0);
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return (0, 0);
    }
    let w_pid = msg.get_u32(12);
    let w_status = msg.get_u32(8);
    (w_pid, w_status)
}

// ─── Tokenizer ──────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, Copy, Clone)]
enum Token<'a> {
    Word(&'a [u8]),
    Pipe,
    RedirectIn,
    RedirectOut,
    RedirectAppend,
}

fn tokenize(line: &[u8]) -> [Option<Token<'_>>; MAX_LINE] {
    let mut tokens = [None; MAX_LINE];
    let mut count = 0;
    let mut i = 0;

    while i < line.len() && count < MAX_LINE {
        match line[i] {
            b' ' | b'\t' | b'\r' => { i += 1; }
            b'|' => { tokens[count] = Some(Token::Pipe); count += 1; i += 1; }
            b'<' => { tokens[count] = Some(Token::RedirectIn); count += 1; i += 1; }
            b'>' => {
                if i + 1 < line.len() && line[i + 1] == b'>' {
                    tokens[count] = Some(Token::RedirectAppend);
                    i += 2;
                } else {
                    tokens[count] = Some(Token::RedirectOut);
                    i += 1;
                }
                count += 1;
            }
            _ => {
                let start = i;
                while i < line.len()
                    && line[i] != b' '
                    && line[i] != b'\t'
                    && line[i] != b'\r'
                    && line[i] != b'|'
                    && line[i] != b'<'
                    && line[i] != b'>'
                {
                    i += 1;
                }
                tokens[count] = Some(Token::Word(&line[start..i]));
                count += 1;
            }
        }
    }
    tokens
}

/// Count how many non-None tokens are in the array.
fn token_count(tokens: &[Option<Token<'_>>; MAX_LINE]) -> usize {
    let mut count = 0;
    for t in tokens.iter() {
        if t.is_some() {
            count += 1;
        } else {
            break;
        }
    }
    count
}

// ─── Builtins ────────────────────────────────────────────────────────────────

fn builtin_cd(args: &[&[u8]]) {
    let dir = if args.is_empty() || args[0].is_empty() {
        "/"
    } else {
        core::str::from_utf8(args[0]).unwrap_or("/")
    };
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_CHDIR);
    let mut buf = [0u8; 48];
    let n = dir.as_bytes().len().min(47);
    buf[..n].copy_from_slice(&dir.as_bytes()[..n]);
    msg.write_bytes(0, &buf);
    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        write_str("cd: I/O error\n");
        return;
    }
    let err = msg.get_u32(4) as i32;
    if err < 0 {
        write_str("cd: ");
        write_str(dir);
        write_str(": no such directory\n");
    }
}

fn builtin_pwd() {
    // Query VFS for the current working directory via VFS_GETCWD.
    // msg[4] = buffer pointer, msg[8] = buffer size; reply:
    // msg[4] = status, msg[8] = actual length, msg[12] = errno.
    // ERANGE (errno 34) means the buffer was too small; grow and retry.
    let buf = [0u8; 1024];
    let mut size: usize = 256;
    let mut tried_large = false;

    loop {
        let mut msg = RawMessage::zeroed();
        msg.set_m_type(callnr::VFS_GETCWD);
        msg.set_u32(4, buf.as_ptr() as u32);
        msg.set_u32(8, size as u32);

        if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
            write_str("pwd: I/O error\n");
            return;
        }

        let status = msg.get_u32(4) as i32;
        let errno = msg.get_u32(12) as i32;
        if status < 0 || errno != 0 {
            if errno == Error::Range.errno() && !tried_large && size < buf.len() {
                // ERANGE: buffer too small – retry with the full buffer.
                size = buf.len();
                tried_large = true;
                continue;
            }
            write_str("/\n");
            return;
        }

        let len = msg.get_u32(8) as usize;
        let len = len.min(size);
        // In a full implementation the path was copied into `buf`.  The
        // current VFS stub always reports the root cwd, so fall back to "/"
        // when no usable path was returned.
        let end = buf[..len].iter().position(|&b| b == 0).unwrap_or(0);
        if end > 0 {
            if let Ok(s) = core::str::from_utf8(&buf[..end]) {
                write_str(s);
                write_byte(b'\n');
                return;
            }
        }
        write_str("/\n");
        return;
    }
}

fn builtin_echo(args: &[&[u8]]) {
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            write_byte(b' ');
        }
        // Simple echo: just print the raw bytes (no $ expansion).
        for &b in *arg {
            write_byte(b);
        }
    }
    write_byte(b'\n');
}

fn builtin_export(env: &mut [EnvVar], args: &[&[u8]]) {
    if args.is_empty() {
        for e in env.iter() {
            if e.name_len > 0 {
                for &b in &e.name[..e.name_len as usize] {
                    write_byte(b);
                }
                write_byte(b'=');
                for &b in &e.value[..e.value_len as usize] {
                    write_byte(b);
                }
                write_byte(b'\n');
            }
        }
        return;
    }
    for arg in args {
        let s = core::str::from_utf8(arg).ok();
        if let Some(s) = s {
            if let Some(eq) = s.find('=') {
                let name = &s[..eq];
                let value = &s[eq + 1..];
                if !env_set(env, name, value) {
                    write_str("export: invalid or full environment\n");
                }
            } else {
                write_str("export: missing '=': ");
                for &b in *arg {
                    write_byte(b);
                }
                write_byte(b'\n');
            }
        }
    }
}

fn builtin_read(env: &mut [EnvVar], args: &[&[u8]]) {
    if args.is_empty() {
        return;
    }
    let var_name = core::str::from_utf8(args[0]).unwrap_or("");
    let mut line = [0u8; 128];
    let mut n = 0;
    loop {
        let b = read_byte();
        if b == b'\n' || b == b'\r' {
            break;
        }
        if n < line.len() - 1 {
            line[n] = b;
            n += 1;
        }
    }
    let value = core::str::from_utf8(&line[..n]).unwrap_or("");
    if !env_set(env, var_name, value) {
        write_str("read: invalid or full environment\n");
    }
}

fn builtin_exit(args: &[&[u8]]) {
    let status = match args.first() {
        None => 0,
        Some(arg) => {
            let Some(status) = core::str::from_utf8(arg).ok().and_then(|arg| arg.parse().ok()) else {
                write_str("exit: invalid status\n");
                return;
            };
            status
        }
    };
    write_str("exit\n");
    if pm_exit(status) != 0 {
        write_str("exit: PM_EXIT failed\n");
        return;
    }
    idle()
}

fn is_builtin_name(cmd: &str) -> bool {
    cmd == "cd" || cmd == "pwd" || cmd == "echo" || cmd == "export"
        || cmd == "read" || cmd == "exit" || cmd == "set"
}

fn run_builtin(env: &mut [EnvVar], name: &str, args: &[&[u8]]) {
    match name {
        "cd" => builtin_cd(args),
        "pwd" => builtin_pwd(),
        "echo" => builtin_echo(args),
        "export" | "set" => builtin_export(env, args),
        "read" => builtin_read(env, args),
        "exit" => builtin_exit(args),
        _ => {
            write_str("ush: unknown builtin: ");
            write_str(name);
            write_byte(b'\n');
        }
    }
}

// ─── Pipeline execution ─────────────────────────────────────────────────────

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = 0;
    while n > 0 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

/// Execute an external command in a forked child.
fn exec_child(
    words: &[Option<Token<'_>>],
    pipe_in: Option<u32>,
    pipe_out: Option<u32>,
) {
    let mut cmd_bytes = None;
    let mut redirect_in: Option<&[u8]> = None;
    let mut redirect_out: Option<(&[u8], bool)> = None;
    let mut i = 0usize;

    while i < words.len() {
        match &words[i] {
            Some(Token::Word(w)) => {
                if cmd_bytes.is_none() {
                    cmd_bytes = Some(*w);
                }
                i += 1;
            }
            Some(Token::RedirectIn) => {
                if i + 1 < words.len() {
                    if let Some(Token::Word(w)) = &words[i + 1] {
                        redirect_in = Some(*w);
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
            Some(Token::RedirectOut) => {
                if i + 1 < words.len() {
                    if let Some(Token::Word(w)) = &words[i + 1] {
                        redirect_out = Some((*w, false));
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
            Some(Token::RedirectAppend) => {
                if i + 1 < words.len() {
                    if let Some(Token::Word(w)) = &words[i + 1] {
                        redirect_out = Some((*w, true));
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
            Some(Token::Pipe) => {
                i += 1;
            }
            None => { break; }
        }
    }

    // Connect stdin from pipe.
    if let Some(fd) = pipe_in {
        let _ = send_vfs(callnr::VFS_CLOSE, 0, 0, 0, 0, 0, 0);
        let _ = send_vfs(callnr::VFS_DUP3, fd, 0, 0, 0, 0, 0);
    }

    // Connect stdout to pipe.
    if let Some(fd) = pipe_out {
        let _ = send_vfs(callnr::VFS_CLOSE, 1, 0, 0, 0, 0, 0);
        let _ = send_vfs(callnr::VFS_DUP3, fd, 1, 0, 0, 0, 0);
    }

    // Apply redirections.
    if let Some(path) = redirect_in {
        let path_str = core::str::from_utf8(path).unwrap_or("");
        if let Some(fd) = vfs_open(path_str, O_RDONLY, 0) {
            let _ = send_vfs(callnr::VFS_CLOSE, 0, 0, 0, 0, 0, 0);
            let _ = send_vfs(callnr::VFS_DUP3, fd, 0, 0, 0, 0, 0);
            vfs_close(fd);
        } else {
            write_str("ush: cannot open ");
            for &b in path {
                write_byte(b);
            }
            write_str(" for reading\n");
        }
    }

    if let Some((path, append)) = redirect_out {
        let path_str = core::str::from_utf8(path).unwrap_or("");
        let flags = if append {
            O_WRONLY | O_CREAT | O_APPEND
        } else {
            O_WRONLY | O_CREAT | O_TRUNC
        };
        if let Some(fd) = vfs_open(path_str, flags, 0o644) {
            let _ = send_vfs(callnr::VFS_CLOSE, 1, 0, 0, 0, 0, 0);
            let _ = send_vfs(callnr::VFS_DUP3, fd, 1, 0, 0, 0, 0);
            vfs_close(fd);
        } else {
            write_str("ush: cannot open ");
            for &b in path {
                write_byte(b);
            }
            write_str(" for writing\n");
        }
    }

    let Some(cmd) = cmd_bytes.and_then(|bytes| core::str::from_utf8(bytes).ok()) else {
        write_str("ush: missing or invalid command\n");
        let _ = pm_exit(127);
        idle();
    };

    let mut path = [0u8; EXEC_PATH_CAPACITY];
    let exec_path = if cmd.starts_with('/') {
        cmd
    } else {
        let prefix = b"/bin/";
        let len = prefix.len() + cmd.len();
        if len >= path.len() {
            write_str("ush: command too long\n");
            let _ = pm_exit(126);
            idle();
        }
        path[..prefix.len()].copy_from_slice(prefix);
        path[prefix.len()..len].copy_from_slice(cmd.as_bytes());
        core::str::from_utf8(&path[..len]).unwrap_or(cmd)
    };

    let err = pm_exec(exec_path);
    write_str("ush: exec failed: ");
    write_str(exec_path);
    write_str(" (err=");
    write_dec(u64::from(err.unsigned_abs()));
    write_str(")\n");
    let _ = pm_exit(126);
    idle()
}

/// Execute a full command (may contain pipes).
fn exec_command(env: &mut [EnvVar], tokens: &[Option<Token<'_>>; MAX_LINE], token_cnt: usize) {
    if token_cnt == 0 {
        return;
    }

    // Count pipes to know number of stages.
    let mut pipe_count = 0usize;
    for i in 0..token_cnt {
        if let Some(Token::Pipe) = &tokens[i] {
            pipe_count += 1;
        }
    }
    if pipe_count >= MAX_PIPELINE {
        write_str("ush: too many pipeline stages\n");
        return;
    }

    // Collect stage boundaries.
    let mut stage_starts: [usize; MAX_PIPELINE] = [0; MAX_PIPELINE];
    let mut stage_ends: [usize; MAX_PIPELINE] = [0; MAX_PIPELINE];
    let mut stage_idx = 0usize;

    for i in 0..token_cnt {
        if let Some(Token::Pipe) = &tokens[i] {
            stage_ends[stage_idx] = i;
            stage_idx += 1;
            stage_starts[stage_idx] = i + 1;
        }
    }
    stage_ends[stage_idx] = token_cnt;
    let num_stages = stage_idx + 1;

    // Allocate pipes.
    let mut pipe_reads: [Option<u32>; MAX_PIPELINE] = [None; MAX_PIPELINE];
    let mut pipe_writes: [Option<u32>; MAX_PIPELINE] = [None; MAX_PIPELINE];

    for i in 0..pipe_count {
        let mut fds = [0u32, 0u32];
        if vfs_pipe(&mut fds) {
            pipe_reads[i] = Some(fds[0]);
            pipe_writes[i] = Some(fds[1]);
        }
    }

    // Fork and execute each stage.
    for stage_i in 0..num_stages {
        let start = stage_starts[stage_i];
        let end = stage_ends[stage_i];
        let stage_tokens = &tokens[start..end];
        let stage_cnt = end - start;

        let pipe_in = if stage_i == 0 { None } else { pipe_reads[stage_i - 1] };
        let pipe_out = if stage_i == num_stages - 1 { None } else { pipe_writes[stage_i] };

        // For builtins with no pipeline/redirect: run directly.
        if num_stages == 1 && stage_tokens.iter().all(|token| matches!(token, Some(Token::Word(_)))) {
            if stage_cnt > 0 {
                if let Some(Token::Word(w)) = stage_tokens[0] {
                    let cmd = core::str::from_utf8(w).unwrap_or("");
                    if is_builtin_name(cmd) {
                        let mut args: [&[u8]; MAX_ARGS] = [(&[]); MAX_ARGS];
                        let mut ac = 0usize;
                        for j in 1..stage_cnt.min(MAX_ARGS + 1) {
                            if let Some(Token::Word(aw)) = stage_tokens[j] {
                                args[ac] = aw;
                                ac += 1;
                            }
                        }
                        run_builtin(env, cmd, &args[..ac]);
                        return;
                    }
                }
            }
        }

        let (err, child_ep) = pm_fork();
        if err < 0 {
            write_str("ush: fork failed\n");
            return;
        }

        if child_ep == 0 {
            // Child.
            exec_child(stage_tokens, pipe_in, pipe_out);
            // Never returns.
        } else {
            info!("ush: forked child ep={}", child_ep);
            // Parent: close our ends.
        }
    }

    // Wait for all children.
    for _ in 0..num_stages {
        let (w_pid, _) = pm_wait4(0);
        if w_pid != 0 {
            info!("ush: child ep={} finished", w_pid);
        }
    }
}

// ─── REPL ────────────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ush: shell started");
    repl();
}

fn repl() -> ! {
    let mut env = [const { EnvVar::empty() }; MAX_ENV];
    let mut line = [0u8; MAX_LINE];
    let mut len = 0usize;
    write_str("$ ");
    loop {
        let b = read_byte();
        match b {
            b'\n' | b'\r' => {
                write_byte(b'\n');
                if len > 0 {
                    let cmd = &line[..len];
                    let tokens = tokenize(cmd);
                    let cnt = token_count(&tokens);
                    if cnt > 0 {
                        exec_command(&mut env, &tokens, cnt);
                    }
                }
                len = 0;
                write_str("$ ");
            }
            8 | 127 => {
                if len > 0 {
                    len -= 1;
                    line[len] = 0;
                    write_str("\x08 \x08");
                }
            }
            c if c >= 32 && c < 127 => {
                if len < MAX_LINE - 1 {
                    line[len] = c;
                    len += 1;
                    write_byte(c);
                }
            }
            _ => {}
        }
    }
}
