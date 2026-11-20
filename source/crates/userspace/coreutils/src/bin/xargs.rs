//! `xargs` command implementation
//!
//! Build and execute command lines from standard input.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use core::ffi::CStr;

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::{vec::Vec, format};

use common::message::callnr;
use common::{Endpoint, RawMessage};

const TTY: Endpoint = Endpoint::new(0x32);

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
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

fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 24];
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

/// Read from stdin (fd 0) via VFS_READ.
fn vfs_read(fd: i32, buf: &mut [u8]) -> Result<usize, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_READ);
    m.set_u32(4, fd as u32);
    m.set_u32(8, buf.len() as u32);
    if libsys::ipc::sendrec(Endpoint::new(0x14), &mut m).is_err() {
        return Err(-5);
    }
    let n = m.get_u32(4) as i32;
    if n < 0 { Err(n) } else { Ok(n as usize) }
}

fn exit(code: i32) -> ! {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::PM_EXIT);
    m.set_u32(4, code as u32);
    let _ = libsys::ipc::sendrec(Endpoint::new(0x12), &mut m);
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

const MAX_ARGS: usize = 256;

/// xargs options
#[derive(Debug)]
struct XargsOptions {
    /// Maximum arguments per command
    max_args: usize,
    /// Maximum combined command line size
    max_chars: usize,
    /// Replace occurrences of replace-str in initial arguments
    replace_str: Option<Vec<u8>>,
    /// Exit on first error
    exit_on_error: bool,
    /// Prompt before execution
    prompt: bool,
    /// Null-terminated input
    null_terminated: bool,
    /// No-run-if-empty
    no_run_if_empty: bool,
}

impl XargsOptions {
    pub fn new() -> Self {
        Self {
            max_args: MAX_ARGS,
            max_chars: 0, // 0 means unlimited
            replace_str: None,
            exit_on_error: false,
            prompt: false,
            null_terminated: false,
            no_run_if_empty: true,
        }
    }
}

/// Tokenize input line
fn tokenize_line(line: &[u8], options: &XargsOptions) -> Vec<Vec<u8>> {
    if options.null_terminated {
        return alloc::vec![line.to_vec()];
    }

    let mut tokens = Vec::new();
    let mut current = Vec::new();
    let mut in_quote = false;
    let mut quote_char = b'"';
    
    for &byte in line {
        if in_quote {
            if byte == quote_char {
                in_quote = false;
            } else if byte == b'\\' && current.len() + 1 < line.len() {
                // Handle escape
                // Skip for now
            } else {
                current.push(byte);
            }
        } else if byte == b'"' || byte == b'\'' {
            in_quote = true;
            quote_char = byte;
        } else if byte == b' ' || byte == b'\t' {
            if !current.is_empty() {
                tokens.push(current.clone());
                current.clear();
            }
        } else {
            current.push(byte);
        }
    }
    
    if !current.is_empty() {
        tokens.push(current);
    }
    
    tokens
}

/// Build command arguments
fn build_command(
    initial_args: &[Vec<u8>],
    options: &XargsOptions,
) -> Vec<Vec<u8>> {
    let mut cmd_args = Vec::new();
    
    for arg in initial_args {
        if let Some(ref replace) = options.replace_str {
            let mut expanded = Vec::new();
            for &byte in arg {
                if byte == b'{' && !replace.is_empty() {
                    expanded.extend_from_slice(replace);
                } else {
                    expanded.push(byte);
                }
            }
            cmd_args.push(expanded);
        } else {
            cmd_args.push(arg.clone());
        }
    }
    
    cmd_args
}

/// Execute a command with arguments
fn execute_command(args: &[Vec<u8>]) -> i32 {
    if args.is_empty() {
        return 0;
    }
    
    // For now, just print what would be executed
    write_str("xargs: executing: ");
    for arg in args {
        let s = unsafe { core::str::from_utf8_unchecked(arg) };
        write_str(&format!("{} ", s));
    }
    write_line("");
    
    // In a full implementation, this would:
    // 1. Fork a child process
    // 2. Set up argument vector
    // 3. Execute the command
    
    0
}

/// Run xargs processing
fn run_xargs(
    options: &XargsOptions,
    initial_args: &[Vec<u8>],
) -> i32 {
    let mut all_args: Vec<Vec<u8>> = Vec::new();
    let mut line_buf = Vec::new();
    let mut exit_code = 0;
    let mut has_input = false;
    
    // Read from stdin (fd 0)
    let fd = 0;
    let mut buf = [0u8; 1024];
    
    loop {
        let len = match vfs_read(fd, &mut buf) {
            Ok(l) => l,
            Err(e) => {
                write_str("xargs: read error: ");
                write_dec(e as u64);
                write_byte(b'\n');
                return 1;
            }
        };
        
        if len == 0 {
            break;
        }
        
        has_input = true;
        
        for &byte in &buf[..len] {
            let delimiter = if options.null_terminated {
                b'\0'
            } else {
                b'\n'
            };
            
            if byte == delimiter {
                // Process accumulated line
                if options.null_terminated || !line_buf.is_empty() {
                    let tokens = tokenize_line(&line_buf, options);
                    all_args.extend(tokens);
                    line_buf.clear();
                }
            } else if options.null_terminated || byte != b'\r' {
                line_buf.push(byte);
            }
        }
    }

    if !line_buf.is_empty() {
        all_args.extend(tokenize_line(&line_buf, options));
    }
    
    // Check if there's anything to execute
    if !has_input && options.no_run_if_empty {
        return 0;
    }
    
    // Build commands and execute
    let mut cmd_args = build_command(initial_args, options);
    let initial_count = cmd_args.len();
    
    for arg in all_args {
        // Check max args limit
        if cmd_args.len() >= initial_count + options.max_args {
            // Execute current command
            if execute_command(&cmd_args) != 0 && options.exit_on_error {
                exit_code = 1;
                break;
            }
            
            // Reset for next command
            cmd_args = build_command(initial_args, options);
        }
        
        cmd_args.push(arg);
    }
    
    // Execute remaining arguments
    if cmd_args.len() > initial_count {
        if execute_command(&cmd_args) != 0 && options.exit_on_error {
            exit_code = 1;
        }
    }
    
    exit_code
}

/// Show usage information
fn show_usage() {
    write_line("xargs: usage: xargs [options] [command [initial-arguments]]");
    write_line("");
    write_line("Options:");
    write_line("  -n N         Use at most N arguments per command");
    write_line("  -s N         Use at most N characters per command line");
    write_line("  -e EOF       Set EOF string");
    write_line("  -p           Prompt before execution");
    write_line("  -t           Print commands to stderr");
    write_line("  -x           Exit if command line exceeds maximum");
    write_line("  -0           Input items are separated by null character");
    write_line("  -r           Don't run command if input is empty");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (XargsOptions, Vec<Vec<u8>>) {
    let mut options = XargsOptions::new();
    let mut initial_args = Vec::new();
    let mut i = 0;
    
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        if arg_bytes[0] == b'-' && arg_bytes.len() > 1 {
            // Parse option
            match arg_bytes[1] as char {
                'n' => {
                    if arg_bytes.len() > 2 {
                        if let Ok(n) = core::str::from_utf8(&arg_bytes[2..]).unwrap().parse() {
                            options.max_args = n;
                        }
                    } else if i + 1 < args.len() {
                        let next = unsafe { CStr::from_ptr(args[i + 1] as *const core::ffi::c_char) };
                        if let Ok(n) = core::str::from_utf8(next.to_bytes()).unwrap().parse() {
                            options.max_args = n;
                        }
                        i += 1;
                    }
                }
                's' => {
                    if arg_bytes.len() > 2 {
                        if let Ok(n) = core::str::from_utf8(&arg_bytes[2..]).unwrap().parse() {
                            options.max_chars = n;
                        }
                    } else if i + 1 < args.len() {
                        let next = unsafe { CStr::from_ptr(args[i + 1] as *const core::ffi::c_char) };
                        if let Ok(n) = core::str::from_utf8(next.to_bytes()).unwrap().parse() {
                            options.max_chars = n;
                        }
                        i += 1;
                    }
                }
                'p' => {
                    options.prompt = true;
                }
                't' => {
                    // Trace mode
                }
                'x' => {
                    options.exit_on_error = true;
                }
                '0' => {
                    options.null_terminated = true;
                }
                'r' => {
                    options.no_run_if_empty = true;
                }
                'e' => {
                    // EOF string (simplified)
                }
                'h' | '-' => {
                    show_usage();
                }
                _ => {}
            }
        } else {
            // This is the command
            initial_args.push(arg_bytes.to_vec());
            
            // Collect remaining args as command args
            i += 1;
            while i < args.len() {
                let next = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
                initial_args.push(next.to_bytes().to_vec());
                i += 1;
            }
            break;
        }
        
        i += 1;
    }
    
    (options, initial_args)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    // Skip argv[0]
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (options, initial_args) = parse_args(args);
    
    let exit_code = run_xargs(&options, &initial_args);
    
    exit(exit_code)
}
