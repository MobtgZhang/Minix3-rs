//! ush – the Minix3-Rust shell (busybox style).
//!
//! Reads commands from fd 0 (raw kernel console queue) with a full line
//! editor: echo, backspace, Ctrl-C / Ctrl-U, and tab completion of command
//! names (builtins + /sbin + /bin) and file paths. Runs builtins directly
//! and everything else via fork+exec of /sbin or /bin applets.

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;

mod logo;

use alloc::string::String;
use alloc::vec::Vec;
use ulib::{print, println, print_i64};

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    ulib::print("panic: ");
    if let Some(loc) = info.location() {
        ulib::print(loc.file());
        ulib::print(":");
        ulib::print_u64(loc.line() as u64);
    }
    ulib::print("\n");
    ulib::exit(134);
}

const LINE_MAX: usize = 512;

/// Builtins offered to tab completion (keep in sync with `help`).
const BUILTINS: &[&str] = &[
    "echo", "cd", "pwd", "help", "exit", "clear", "export", "unset", "set", "read", "true",
    "false",
];

/// `core::fmt::Write` adapter over the raw console (for the boot logo).
struct FmtConsole;

impl core::fmt::Write for FmtConsole {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        print(s);
        Ok(())
    }
}

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    // Boot logo, then the first prompt.
    logo::print_logo(&mut FmtConsole).ok();
    println!("");

    let mut line = String::new();
    loop {
        // Prompt shows the effective user and the absolute cwd:
        // `zhang:/>` at root as zhang, `root:/EFI>` as root.
        let euid = ulib::geteuid();
        let username = ulib::getpwuid(euid).unwrap_or_else(|| alloc::format!("uid-{}", euid));
        let cwd = ulib::getcwd();
        let prompt = alloc::format!("{}:{}> ", username, cwd);
        line.clear();
        readline(&prompt, &mut line);
        let cmd = line.trim();
        if cmd.is_empty() {
            continue;
        }
        if !run(cmd) {
            break; // exit
        }
    }
    0
}

// ---------------------------------------------------------------------------
// Line editor
// ---------------------------------------------------------------------------

/// Read one input line with echo and editing. The kernel queues raw key
/// bytes; we echo printable chars ourselves, so backspace only erases what
/// this line typed and can never eat the prompt.
///
/// Editing keys:
///   - Backspace / Del: erase the last typed character
///   - Tab: complete command names (first word) or file paths (arguments)
///   - Ctrl-C: discard the current line
///   - Ctrl-U: erase the whole line
///   - Ctrl-L: clear the screen and repaint the prompt + input
fn readline(prompt: &str, out: &mut String) {
    print(prompt);
    let mut buf: Vec<u8> = Vec::new();
    let mut one = [0u8; 1];
    loop {
        let n = ulib::read(0, &mut one);
        if n <= 0 {
            continue;
        }
        let ch = one[0];
        match ch {
            b'\n' | b'\r' => {
                print("\n");
                break;
            }
            0x08 | 0x7f => {
                // Backspace: erase one typed character. Never past the
                // start of the input line (the prompt stays intact).
                if buf.pop().is_some() {
                    print("\x08");
                }
            }
            b'\t' => complete(&mut buf),
            0x03 => {
                // Ctrl-C: discard the line.
                print("^C\n");
                buf.clear();
                break;
            }
            0x0c => {
                // Ctrl-L: clear screen, repaint prompt + current input.
                print("\x0c");
                print(prompt);
                print(&String::from_utf8_lossy(&buf));
            }
            0x15 => {
                // Ctrl-U: erase the whole input line.
                while buf.pop().is_some() {
                    print("\x08");
                }
            }
            ch if ch >= 0x20 => {
                // Printable or multi-byte UTF-8 lead/continuation byte:
                // push and echo. The kernel's incremental UTF-8 decoder
                // assembles multi-byte sequences across writes.
                if buf.len() < LINE_MAX {
                    buf.push(ch);
                    ulib::write(1, &[ch]);
                }
            }
            _ => {} // other control bytes are ignored
        }
    }
    *out = String::from_utf8_lossy(&buf).into_owned();
}

// ---------------------------------------------------------------------------
// Tab completion
// ---------------------------------------------------------------------------

/// Tab completion. First word (no space typed yet): complete against the
/// builtin list and the executables in /sbin and /bin. Later words:
/// complete file paths — the word is split at the last `/` into a
/// directory prefix and a name prefix; entries come from getdents on that
/// directory. Multiple matches complete to their longest common prefix; a
/// single directory match gains a trailing `/`.
fn complete(buf: &mut Vec<u8>) {
    let s = match core::str::from_utf8(buf) {
        Ok(s) => s,
        Err(_) => return,
    };
    if s.contains('\t') {
        return; // stale tab byte; should not happen
    }
    // Split the line at the last space: (already-typed prefix, word).
    let (before, word) = match s.rfind(' ') {
        Some(p) => (&s[..=p], &s[p + 1..]),
        None => ("", s),
    };
    let completing_cmd = before.is_empty();
    // Split the word at the last `/`: (directory, name prefix).
    let (dir, base) = match word.rfind('/') {
        Some(p) => (&word[..=p], &word[p + 1..]),
        None => ("", word),
    };

    // Candidates as (name, is_dir).
    let mut cands: Vec<(String, bool)> = Vec::new();
    if completing_cmd {
        for b in BUILTINS {
            if b.starts_with(base) {
                cands.push((String::from(*b), false));
            }
        }
        for prefix in ["/sbin/", "/bin/"] {
            scan_dir(prefix, base, &mut cands);
        }
    } else {
        // Directory to list: "" -> the cwd, otherwise the typed prefix
        // ("EFI/", "/sbin/" — the kernel normalizes trailing slashes).
        let dirpath: alloc::string::String = if dir.is_empty() {
            ulib::getcwd()
        } else {
            String::from(dir)
        };
        scan_dir(&dirpath, base, &mut cands);
    }
    if cands.is_empty() {
        return;
    }
    cands.sort();
    cands.dedup();

    // Replacement for the typed name prefix.
    let repl: alloc::string::String = if cands.len() == 1 {
        let (name, is_dir) = &cands[0];
        let mut r = String::from(name.as_str());
        if *is_dir && !r.ends_with('/') {
            r.push('/');
        } else if !*is_dir && completing_cmd {
            r.push(' '); // command: ready for the arguments
        }
        r
    } else {
        // Longest common prefix across all candidates; if it does not
        // extend what was typed, there is nothing to complete.
        let mut lcp = String::from(&cands[0].0);
        for (name, _) in &cands[1..] {
            let common = name
                .bytes()
                .zip(lcp.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            lcp.truncate(common);
        }
        if lcp.len() <= base.len() {
            return;
        }
        lcp
    };

    // Rebuild the line: typed prefix + directory + replacement name.
    let newline = alloc::format!("{}{}{}", before, dir, repl);
    // Repaint: erase the displayed input (one cell per byte for the ASCII
    // path/command names completion works on), then print the new line.
    let erased = buf.len();
    buf.clear();
    buf.extend_from_slice(newline.as_bytes());
    for _ in 0..erased {
        print("\x08");
    }
    ulib::write(1, buf);
}

/// Append the entries of `dir` that start with `base` to `cands`.
fn scan_dir(dir: &str, base: &str, cands: &mut Vec<(String, bool)>) {
    let fd = ulib::open(dir, ulib::oflag::RDONLY);
    if fd < 0 {
        return;
    }
    let mut dbuf = [0u8; ulib::DIRENT_SIZE * 32];
    let cap = dbuf.len();
    loop {
        let n = ulib::getdents(fd, &mut dbuf, cap);
        if n == 0 {
            break;
        }
        for i in 0..n {
            let rec = &dbuf[i * ulib::DIRENT_SIZE..(i + 1) * ulib::DIRENT_SIZE];
            let (is_dir, name) = ulib::dirent_name(rec);
            if name.is_empty() || !name.starts_with(base) {
                continue;
            }
            cands.push((name, is_dir));
        }
    }
    ulib::close(fd);
}

/// Split into whitespace-separated words.
fn words(cmd: &str) -> Vec<&str> {
    cmd.split_whitespace().collect()
}

/// Extract stdout redirection (>> or >) from args. Returns (filtered_args, redir).
/// redir = Some((append, filename))
fn extract_redir<'a>(args: &'a [&'a str]) -> (Vec<&'a str>, Option<(bool, &'a str)>) {
    let mut out: Vec<&'a str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == ">>" && i + 1 < args.len() {
            return (out, Some((true, args[i + 1])));
        } else if args[i] == ">" && i + 1 < args.len() {
            return (out, Some((false, args[i + 1])));
        } else {
            out.push(args[i]);
        }
        i += 1;
    }
    (out, None)
}

/// Execute one command line. Returns false when the shell should exit.
fn run(cmd: &str) -> bool {
    let w = words(cmd);
    let Some(prog) = w.first() else { return true };
    let args: Vec<&str> = w[1..].to_vec();

    match *prog {
        "exit" => {
            println("bye");
            return false;
        }
        "help" => {
            println!("builtins: echo cd pwd help exit clear export unset set read true false");
            println!("applets:  ls cat cp mv chmod touch stat ln mkdir rmdir rm head tail wc");
            println!("          ps kill uname uptime sleep echo pwd");
            println!("syntax:   cmd [args...]   (fork + execve, POSIX errno)");
            println!("editing:  tab completes commands and paths, ctrl-u erases the line");
        }
        "echo" => {
            let (eargs, redir) = extract_redir(&args);
            let mut nl = true;
            let mut i = 0;
            if eargs.first().copied() == Some("-n") {
                nl = false;
                i = 1;
            }
            let msg = eargs[i..].join(" ");
            let expanded = expand_vars(&msg);
            let mut out = String::from(&expanded);
            if nl {
                out.push('\n');
            }
            if let Some((append, file)) = redir {
                let mut flags = ulib::oflag::WRONLY | ulib::oflag::CREAT;
                if append {
                    flags |= ulib::oflag::APPEND;
                } else {
                    flags |= ulib::oflag::TRUNC;
                }
                let fd = ulib::open(file, flags);
                if fd >= 0 {
                    ulib::write(fd, out.as_bytes());
                    ulib::close(fd);
                } else {
                    println!("echo: cannot open {}", file);
                }
            } else {
                ulib::print(&out);
            }
        }
        "pwd" => {
            println(&ulib::getcwd());
        }
        "cd" => {
            let dir = args.first().copied().unwrap_or("/");
            if ulib::chdir(dir) < 0 {
                println!("cd: no such directory");
            }
        }
        "clear" => {
            // Form feed: the framebuffer console clears and homes.
            print("\x0c");
        }
        "export" => {
            for a in &args {
                if let Some(eq) = a.find('=') {
                    let name = &a[..eq];
                    let value = &a[eq + 1..];
                    if !name.is_empty() {
                        env_set(name, value);
                    }
                } else if !a.is_empty() {
                    // `export NAME` prints the current value.
                    match env_get(a) {
                        Some(v) => println(&alloc::format!("{}={}", a, v)),
                        None => println("unset"),
                    }
                }
            }
        }
        "unset" => {
            for a in &args {
                env_unset(a);
            }
        }
        "set" => {
            if args.is_empty() {
                for (k, v) in env_list() {
                    println(&alloc::format!("{}={}", k, v));
                }
            } else {
                // `set VAR value` form.
                if let Some(name) = args.first() {
                    let value = args.get(1).copied().unwrap_or("");
                    env_set(name, value);
                }
            }
        }
        "read" => {
            let var = args.first().copied().unwrap_or("REPLY");
            let mut line = String::new();
            readline("", &mut line);
            if !line.is_empty() {
                env_set(var, line.trim());
            }
        }
        "true" => {}
        "false" => {
            // Non-zero exit of the shell itself is not modelled; this is
            // a no-op placeholder so scripts read naturally.
        }
        other => {
            let (eargs, redir) = extract_redir(&args);
            if !spawn(other, &eargs, redir) {
                println!("ush: fork failed");
            }
        }
    }
    true
}

/// Expand `$NAME` occurrences against the shell environment.
fn expand_vars(s: &str) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
            {
                end += 1;
            }
            if end > start {
                let name = core::str::from_utf8(&bytes[start..end]).unwrap_or("");
                if let Some(v) = env_get(name) {
                    out.push_str(&v);
                }
                i = end;
                continue;
            }
        }
        // Copy one UTF-8 code point (ASCII fast path).
        let ch_len = utf8_len(bytes[i]);
        let end = (i + ch_len).min(bytes.len());
        if let Some(ch) = s.get(i..end) {
            out.push_str(ch);
        }
        i = end;
    }
    out
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

// ─── Shell environment ───────────────────────────────────────────────────────
//
// The shell is single-threaded; a plain static table (the codebase's
// established `static mut` pattern) is sufficient and avoids TLS
// requirements on the freestanding target.

static mut ENV_TABLE: Option<Vec<(String, String)>> = None;

fn env_slot() -> &'static mut Vec<(String, String)> {
    // Single-threaded shell: the lazy table is only touched from main().
    let slot = unsafe { &mut *core::ptr::addr_of_mut!(ENV_TABLE) };
    if slot.is_none() {
        *slot = Some(Vec::new());
    }
    slot.as_mut().unwrap()
}

fn env_set(name: &str, value: &str) {
    let table = env_slot();
    if let Some(pos) = table.iter().position(|(k, _)| k == name) {
        table[pos].1 = String::from(value);
    } else {
        table.push((String::from(name), String::from(value)));
    }
}

fn env_unset(name: &str) {
    env_slot().retain(|(k, _)| k != name);
}

fn env_get(name: &str) -> Option<String> {
    env_slot().iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
}

fn env_list() -> Vec<(String, String)> {
    env_slot().clone()
}

/// fork + execve an applet from /sbin or /bin; wait for it. Returns false
/// if fork itself failed.
fn spawn(prog: &str, args: &[&str], redir: Option<(bool, &str)>) -> bool {
    // Path resolution: absolute/relative as-is, else search /sbin then /bin.
    let path = if prog.contains('/') {
        String::from(prog)
    } else {
        // Search both directories for an executable file.
        let mut found = String::new();
        for prefix in ["/sbin/", "/bin/"] {
            let cand = alloc::format!("{}{}", prefix, prog);
            if ulib::file_exists(&cand) {
                found = cand;
                break;
            }
        }
        if found.is_empty() {
            println!("ush: command not found: {}", prog);
            return true;
        }
        found
    };

    let pid = ulib::fork();
    if pid < 0 {
        return false;
    }
    if pid == 0 {
        // Apply stdout redirection if requested (> trunc, >> append).
        if let Some((append, file)) = redir {
            let mut flags = ulib::oflag::WRONLY | ulib::oflag::CREAT;
            if append {
                flags |= ulib::oflag::APPEND;
            } else {
                flags |= ulib::oflag::TRUNC;
            }
            let fd = ulib::open(file, flags);
            if fd < 0 {
                let _ = ulib::write(2, b"ush: redirect: cannot open file\n");
                ulib::exit(1);
            }
            if ulib::dup2(fd, 1) < 0 {
                let _ = ulib::write(2, b"ush: redirect: dup2 failed\n");
                ulib::exit(1);
            }
            if fd != 1 {
                ulib::close(fd);
            }
        }
        // Child: build NUL-terminated argv and a NULL-terminated pointer array.
        let mut strs: Vec<Vec<u8>> = Vec::new();
        let mut a0 = prog.as_bytes().to_vec();
        a0.push(0);
        strs.push(a0);
        for a in args {
            let mut v = (*a).as_bytes().to_vec();
            v.push(0);
            strs.push(v);
        }
        let mut ptrs: Vec<*const u8> = strs.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(core::ptr::null());
        let _ = ulib::execve(&path, &ptrs);
        // execve failed.
        let _ = ulib::write(2, b"ush: exec failed\n");
        ulib::exit(127);
    }
    // Parent: wait and report abnormal exits.
    let r = ulib::wait();
    let (_wpid, code) = ulib::wait_status(r);
    if code != 0 && code != 127 {
        print("[");
        print(prog);
        print(" exited with status ");
        print_i64(code as i64);
        println("]");
    }
    true
}
