//! `sed` command implementation
//!
//! Stream editor for filtering and transforming text.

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
use log::info;

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::{vec::Vec, string::String, format};
use alloc::string::ToString;

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const O_RDONLY: u32 = 0;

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

fn vfs_open(path: &[u8], flags: u32, mode: u32) -> Result<i32, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_OPEN);
    let mut buf = [0u8; 48];
    let n = path.len().min(47);
    buf[..n].copy_from_slice(&path[..n]);
    m.write_bytes(0, &buf);
    m.set_u32(48, flags);
    m.set_u32(52, mode);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let r = m.get_u32(4) as i32;
    if r < 0 { Err(r) } else { Ok(r) }
}

fn vfs_close(fd: i32) -> Result<(), i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_CLOSE);
    m.set_u32(4, fd as u32);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    Ok(())
}

fn vfs_read(fd: i32, buf: &mut [u8]) -> Result<usize, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_READ);
    m.set_u32(4, fd as u32);
    m.set_u32(8, buf.len() as u32);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let n = m.get_u32(4) as i32;
    if n < 0 { Err(n) } else { Ok(n as usize) }
}

fn vfs_write(fd: i32, data: &[u8]) -> Result<usize, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_WRITE);
    m.set_u32(4, fd as u32);
    m.set_u32(8, data.len() as u32);
    m.write_bytes(12, data);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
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

const MAX_PATTERN: usize = 4096;
const MAX_BUFFER: usize = 8192;

/// sed command type
#[derive(Debug, Clone, Copy)]
enum SedCommand {
    /// Substitute
    Sub,
    /// Delete
    Delete,
    /// Print
    Print,
    /// Quit
    Quit,
    /// Read file
    Read,
    /// Write file
    Write,
    /// Insert text
    Insert,
    /// Append text
    Append,
}

/// sed modifier flags
#[derive(Debug, Clone, Copy)]
struct SedFlags {
    /// Global (all matches)
    global: bool,
    /// Case insensitive
    ignore_case: bool,
    /// Print only on match
    print_only: bool,
    /// In-place edit
    in_place: bool,
}

impl SedFlags {
    pub fn new() -> Self {
        Self {
            global: false,
            ignore_case: false,
            print_only: false,
            in_place: false,
        }
    }
}

/// sed substitution command
#[derive(Debug)]
struct SedSubCommand {
    /// Regular expression
    pattern: Vec<u8>,
    /// Replacement string
    replacement: Vec<u8>,
    /// Flags
    flags: SedFlags,
}

impl SedSubCommand {
    pub fn new(pattern: &[u8], replacement: &[u8], flags: SedFlags) -> Self {
        Self {
            pattern: pattern.to_vec(),
            replacement: replacement.to_vec(),
            flags,
        }
    }
}

/// sed command
#[derive(Debug)]
struct SedExpr {
    /// Line number (0 = all)
    line_num: usize,
    /// Address pattern
    address: Option<Vec<u8>>,
    /// Command type
    command: SedCommand,
    /// For substitute
    sub: Option<SedSubCommand>,
    /// For read/write
    file: Option<Vec<u8>>,
    /// For insert/append
    text: Option<Vec<u8>>,
}

impl SedExpr {
    pub fn new() -> Self {
        Self {
            line_num: 0,
            address: None,
            command: SedCommand::Print,
            sub: None,
            file: None,
            text: None,
        }
    }
}

/// sed state
struct SedState {
    /// Commands to execute
    commands: Vec<SedExpr>,
    /// Current line number
    line_num: usize,
    /// Hold buffer
    hold_buffer: Vec<u8>,
    /// Pattern space
    pattern_space: Vec<u8>,
}

impl SedState {
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
            line_num: 0,
            hold_buffer: Vec::new(),
            pattern_space: Vec::new(),
        }
    }
    
    /// Execute commands on a line
    fn process_line(&mut self, line: &[u8]) -> Vec<u8> {
        self.pattern_space = line.to_vec();
        self.line_num += 1;
        
        // Take the command list out so `self` can be borrowed mutably inside
        // the loop (execute_command mutates pattern_space); put it back after.
        let cmds = core::mem::take(&mut self.commands);
        let mut out: Option<Vec<u8>> = None;
        for cmd in &cmds {
            if let Some(result) = self.execute_command(cmd) {
                if !result.is_empty() {
                    out = Some(result.clone());
                    break;
                }
            }
        }
        self.commands = cmds;
        
        if let Some(r) = out {
            return r;
        }
        
        // Default: print if no delete
        self.pattern_space.clone()
    }
    
    /// Execute a single command
    fn execute_command(&mut self, cmd: &SedExpr) -> Option<Vec<u8>> {
        // Check line number filter
        if cmd.line_num > 0 && self.line_num != cmd.line_num {
            return None;
        }
        
        match cmd.command {
            SedCommand::Sub => {
                if let Some(ref sub) = cmd.sub {
                    let result = self.substitute(&sub.pattern, &sub.replacement, sub.flags.global);
                    if sub.flags.print_only && !result {
                        self.pattern_space.clear();
                    }
                }
            }
            SedCommand::Delete => {
                self.pattern_space.clear();
                return Some(Vec::new());
            }
            SedCommand::Print => {
                // Will print after all commands
            }
            SedCommand::Quit => {
                return Some(Vec::new());
            }
            SedCommand::Read => {
                if let Some(ref filename) = cmd.file {
                    if let Ok(data) = self.read_file(filename) {
                        self.pattern_space.extend_from_slice(&data);
                    }
                }
            }
            SedCommand::Write => {
                if let Some(ref filename) = cmd.file {
                    let _ = self.write_file(filename, &self.pattern_space);
                }
            }
            _ => {}
        }
        
        None
    }
    
    /// Perform substitution
    fn substitute(&mut self, pattern: &[u8], replacement: &[u8], global: bool) -> bool {
        if pattern.is_empty() {
            return false;
        }
        
        let line = core::str::from_utf8(&self.pattern_space)
            .unwrap_or("");
        
        let repl = core::str::from_utf8(replacement)
            .unwrap_or("");
        
        // Simple string replacement (not full regex)
        if let Some(pos) = line.find(core::str::from_utf8(pattern).unwrap_or("")) {
            // Replace first occurrence
            let mut new_line = line[..pos].to_string();
            new_line.push_str(repl);
            new_line.push_str(&line[pos + pattern.len()..]);
            
            self.pattern_space = new_line.into_bytes();
            return true;
        }
        
        false
    }
    
    /// Read from file
    fn read_file(&self, _filename: &[u8]) -> Result<Vec<u8>, i32> {
        Ok(Vec::new())
    }
    
    /// Write to file
    fn write_file(&self, _filename: &[u8], _data: &[u8]) -> Result<(), i32> {
        Ok(())
    }
}

/// Parse sed script
fn parse_script(script: &[u8]) -> Vec<SedExpr> {
    let mut commands = Vec::new();
    let mut i = 0;
    
    while i < script.len() {
        let cmd = parse_single_command(script, &mut i);
        if let Some(c) = cmd {
            commands.push(c);
        }
    }
    
    commands
}

/// Parse a single sed command
fn parse_single_command(script: &[u8], i: &mut usize) -> Option<SedExpr> {
    // Skip whitespace
    while *i < script.len() && (script[*i] == b' ' || script[*i] == b'\t') {
        *i += 1;
    }
    
    if *i >= script.len() {
        return None;
    }
    
    let mut expr = SedExpr::new();
    
    match script[*i] {
        b's' => {
            *i += 1;
            // Parse substitute: s/pattern/replacement/flags
            if let Some((pattern, replacement, flags)) = parse_substitute(script, i) {
                expr.command = SedCommand::Sub;
                expr.sub = Some(SedSubCommand::new(&pattern, &replacement, flags));
            }
        }
        b'd' => {
            *i += 1;
            expr.command = SedCommand::Delete;
        }
        b'p' => {
            *i += 1;
            expr.command = SedCommand::Print;
        }
        b'q' => {
            *i += 1;
            expr.command = SedCommand::Quit;
        }
        b'r' => {
            *i += 1;
            // Read file
            skip_ws(script, i);
            let file = parse_filename(script, i);
            expr.command = SedCommand::Read;
            expr.file = Some(file);
        }
        b'w' => {
            *i += 1;
            // Write file
            skip_ws(script, i);
            let file = parse_filename(script, i);
            expr.command = SedCommand::Write;
            expr.file = Some(file);
        }
        b'i' => {
            *i += 1;
            // Insert text
            skip_ws(script, i);
            let text = parse_text(script, i);
            expr.command = SedCommand::Insert;
            expr.text = Some(text);
        }
        b'a' => {
            *i += 1;
            // Append text
            skip_ws(script, i);
            let text = parse_text(script, i);
            expr.command = SedCommand::Append;
            expr.text = Some(text);
        }
        b'n' => {
            *i += 1;
            // Next line (simplified)
        }
        b'{' => {
            // Group start
            *i += 1;
        }
        b'}' => {
            // Group end
            *i += 1;
        }
        _ => {
            *i += 1;
        }
    }
    
    // Skip to end of line
    while *i < script.len() && script[*i] != b'\n' && script[*i] != b';' {
        *i += 1;
    }
    
    if *i < script.len() && (script[*i] == b'\n' || script[*i] == b';') {
        *i += 1;
    }
    
    Some(expr)
}

/// Parse substitute command
fn parse_substitute(script: &[u8], i: &mut usize) -> Option<(Vec<u8>, Vec<u8>, SedFlags)> {
    let delimiter = if *i < script.len() { script[*i] } else { b'/' };
    *i += 1;
    
    // Find pattern
    let mut pattern = Vec::new();
    while *i < script.len() && script[*i] != delimiter && script[*i] != b'\n' {
        pattern.push(script[*i]);
        *i += 1;
    }
    
    if *i >= script.len() || script[*i] != delimiter {
        return None;
    }
    *i += 1;
    
    // Find replacement
    let mut replacement = Vec::new();
    while *i < script.len() && script[*i] != delimiter && script[*i] != b'\n' {
        replacement.push(script[*i]);
        *i += 1;
    }
    
    if *i < script.len() && script[*i] == delimiter {
        *i += 1;
    }
    
    // Parse flags
    let mut flags = SedFlags::new();
    while *i < script.len() && script[*i] != b'\n' && script[*i] != b';' {
        match script[*i] {
            b'g' => flags.global = true,
            b'I' | b'i' => flags.ignore_case = true,
            b'p' => flags.print_only = true,
            _ => {}
        }
        *i += 1;
    }
    
    Some((pattern, replacement, flags))
}

/// Parse filename
fn parse_filename(script: &[u8], i: &mut usize) -> Vec<u8> {
    skip_ws(script, i);
    
    let mut filename = Vec::new();
    while *i < script.len() && script[*i] != b'\n' && script[*i] != b';' {
        filename.push(script[*i]);
        *i += 1;
    }
    
    filename
}

/// Parse text (for insert/append)
fn parse_text(script: &[u8], i: &mut usize) -> Vec<u8> {
    skip_ws(script, i);
    
    let mut text = Vec::new();
    while *i < script.len() && script[*i] != b'\n' {
        text.push(script[*i]);
        *i += 1;
    }
    
    text
}

/// Skip whitespace
fn skip_ws(script: &[u8], i: &mut usize) {
    while *i < script.len() && (script[*i] == b' ' || script[*i] == b'\t') {
        *i += 1;
    }
}

/// Process input with sed
fn process_stream(input_fd: i32, output_fd: i32, state: &mut SedState) {
    let mut line_buf = Vec::new();
    let mut byte_buf = [0u8; 1024];
    
    loop {
        match vfs_read(input_fd, &mut byte_buf) {
            Ok(0) => {
                // Process last line
                if !line_buf.is_empty() {
                    let output = state.process_line(&line_buf);
                    if !output.is_empty() {
                        let _ = vfs_write(output_fd, &output);
                        let _ = vfs_write(output_fd, b"\n");
                    }
                    line_buf.clear();
                }
                break;
            }
            Ok(n) => {
                for &byte in &byte_buf[..n] {
                    if byte == b'\n' {
                        let output = state.process_line(&line_buf);
                        if !output.is_empty() {
                            let _ = vfs_write(output_fd, &output);
                            let _ = vfs_write(output_fd, b"\n");
                        }
                        line_buf.clear();
                    } else {
                        line_buf.push(byte);
                    }
                }
            }
            Err(_) => break,
        }
    }
}

/// Show usage information
fn show_usage() {
    write_line("sed: usage: sed [OPTIONS] [SCRIPT] [FILE]...");
    write_line("");
    write_line("Options:");
    write_line("  -n, --quiet        Suppress automatic printing");
    write_line("  -e SCRIPT          Add SCRIPT to commands");
    write_line("  -i                 Edit files in place");
    write_line("  -e EXPRESSION      Add EXPRESSION to commands");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (Vec<SedExpr>, Vec<Vec<u8>>, bool, bool) {
    let mut commands = Vec::new();
    let mut files = Vec::new();
    let mut quiet = false;
    let mut in_place = false;
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        if arg_bytes[0] == b'-' && arg_bytes.len() > 1 {
            match arg_bytes[1] as char {
                'n' => quiet = true,
                'i' => in_place = true,
                'e' => {
                    if arg_bytes.len() > 2 {
                        let script = &arg_bytes[2..];
                        commands.extend(parse_script(script));
                    } else if i + 1 < args.len() {
                        i += 1;
                        let next = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
                        commands.extend(parse_script(next.to_bytes()));
                    }
                }
                'h' | 'H' => {
                    show_usage();
                }
                _ => {}
            }
        } else {
            // Check if it looks like a script or filename
            if arg_bytes.contains(&b'=') || arg_bytes.contains(&b'/') {
                commands.extend(parse_script(arg_bytes));
            } else {
                files.push(arg_bytes.to_vec());
            }
        }
        
        i += 1;
    }
    
    (commands, files, quiet, in_place)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (commands, files, quiet, in_place) = parse_args(args);
    
    if commands.is_empty() {
        show_usage();
        exit(1);
    }
    
    let mut state = SedState::new();
    state.commands = commands;
    
    let output_fd = 1; // stdout
    
    if files.is_empty() {
        // Process stdin
        process_stream(0, output_fd, &mut state);
    } else {
        for file in files {
            let input_fd = if file == b"-" {
                0 // stdin
            } else {
                match vfs_open(&file, O_RDONLY, 0) {
                    Ok(fd) => fd,
                    Err(_) => continue,
                }
            };
            
            process_stream(input_fd, output_fd, &mut state);
            
            if input_fd != 0 {
                let _ = vfs_close(input_fd);
            }
        }
    }
    
    exit(0)
}
