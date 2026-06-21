//! `xargs` command implementation
//!
//! Build and execute command lines from standard input.

use core::ffi::CStr;
use libsys::error::Errno;
use libsys::{close, read, write, fork, execve, waitpid};
use libsys::SYS_OPEN;
use log::info;

const MAX_ARGS: usize = 256;
const MAX_LINE: usize = 4096;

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
    /// Run command once with all arguments
    max_replaced: usize,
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
            max_replaced: 5,
            prompt: false,
            null_terminated: false,
            no_run_if_empty: true,
        }
    }
}

/// Tokenize input line
fn tokenize_line(line: &[u8], options: &XargsOptions) -> Vec<Vec<u8>> {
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
    print!("xargs: executing: ");
    for arg in args {
        let s = unsafe { core::str::from_utf8_unchecked(arg) };
        print!("{} ", s);
    }
    println!();
    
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
        let len = match read(fd, &mut buf) {
            Ok(l) => l,
            Err(Errno::EBADF) => break, // stdin not available
            Err(e) => {
                eprintln!("xargs: read error: {:?}", e);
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
                if !line_buf.is_empty() {
                    let tokens = tokenize_line(&line_buf, options);
                    all_args.extend(tokens);
                    line_buf.clear();
                }
            } else if byte != b'\r' {
                line_buf.push(byte);
            }
        }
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
    println!("xargs: usage: xargs [options] [command [initial-arguments]]");
    println!("");
    println!("Options:");
    println!("  -n N         Use at most N arguments per command");
    println!("  -s N         Use at most N characters per command line");
    println!("  -e EOF       Set EOF string");
    println!("  -p           Prompt before execution");
    println!("  -t           Print commands to stderr");
    println!("  -x           Exit if command line exceeds maximum");
    println!("  -0           Input items are separated by null character");
    println!("  -r           Don't run command if input is empty");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (XargsOptions, Vec<Vec<u8>>) {
    let mut options = XargsOptions::new();
    let mut initial_args = Vec::new();
    let mut i = 0;
    
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const i8) };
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
                        let next = unsafe { CStr::from_ptr(args[i + 1] as *const i8) };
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
                        let next = unsafe { CStr::from_ptr(args[i + 1] as *const i8) };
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
                let next = unsafe { CStr::from_ptr(args[i] as *const i8) };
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
    
    unsafe { libc::exit(exit_code) }
}
