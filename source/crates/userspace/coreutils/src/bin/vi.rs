//! `vi` – simple line editor.
//!
//! A minimal line-based text editor inspired by vi.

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

use common::{Endpoint, RawMessage};

const TTY: Endpoint = Endpoint::new(0x32);
const VFS: Endpoint = Endpoint::new(0x14);
const PM: Endpoint = Endpoint::new(0x12);

const VFS_OPEN: u32 = 0x0003;
const VFS_CLOSE: u32 = 0x0004;
const VFS_READ: u32 = 0x0005;
const VFS_WRITE: u32 = 0x0006;

const MAX_LINES: usize = 100;
const MAX_LINE_LEN: usize = 256;

/// Simple text buffer
struct Buffer {
    lines: [[u8; MAX_LINE_LEN]; MAX_LINES],
    lengths: [usize; MAX_LINES],
    count: usize,
    modified: bool,
}

impl Buffer {
    fn new() -> Self {
        Self {
            lines: [[0u8; MAX_LINE_LEN]; MAX_LINES],
            lengths: [0usize; MAX_LINES],
            count: 0,
            modified: false,
        }
    }

    fn add_line(&mut self, content: &[u8]) {
        if self.count < MAX_LINES {
            let len = content.len().min(MAX_LINE_LEN - 1);
            self.lines[self.count][..len].copy_from_slice(&content[..len]);
            self.lengths[self.count] = len;
            self.count += 1;
            self.modified = true;
        }
    }

    fn insert_line(&mut self, line_num: usize, content: &[u8]) {
        if self.count >= MAX_LINES {
            return;
        }
        
        // Shift lines down
        for i in (line_num..self.count).rev() {
            self.lines[i + 1] = self.lines[i];
            self.lengths[i + 1] = self.lengths[i];
        }
        
        // Insert new line
        let len = content.len().min(MAX_LINE_LEN - 1);
        self.lines[line_num][..len].copy_from_slice(&content[..len]);
        self.lengths[line_num] = len;
        self.count += 1;
        self.modified = true;
    }

    fn delete_line(&mut self, line_num: usize) {
        if line_num >= self.count {
            return;
        }
        
        // Shift lines up
        for i in line_num..self.count - 1 {
            self.lines[i] = self.lines[i + 1];
            self.lengths[i] = self.lengths[i + 1];
        }
        
        self.count -= 1;
        self.modified = true;
    }

    fn get_line(&self, line_num: usize) -> Option<&[u8]> {
        if line_num >= self.count {
            return None;
        }
        Some(&self.lines[line_num][..self.lengths[line_num]])
    }
}

/// Editor state
struct Editor {
    buffer: Buffer,
    cursor_line: usize,
    cursor_col: usize,
    filename: Option<[u8; 64]>,
}

impl Editor {
    fn new() -> Self {
        Self {
            buffer: Buffer::new(),
            cursor_line: 0,
            cursor_col: 0,
            filename: None,
        }
    }
}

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

fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut i = digits.len();
    while n > 0 {
        i -= 1;
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    write_str(core::str::from_utf8(&digits[i..]).unwrap_or(""));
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

fn clear_screen() {
    // ANSI escape code to clear screen
    write_str("\x1b[2J");
    write_str("\x1b[H");
}

fn show_status(filename: &[u8; 64], line: usize, modified: bool) {
    // Move to bottom line
    write_str("\x1b[");
    write_dec(24);
    write_str(";0H");
    
    // Clear line
    write_str("\x1b[2K");
    
    // Show status
    write_str("\"");
    let name_len = filename.iter().position(|&b| b == 0).unwrap_or(64);
    for &b in &filename[..name_len] {
        write_byte(b);
    }
    write_str("\" ");
    
    if modified {
        write_str("[Modified]");
    }
    
    write_str(" | Line ");
    write_dec((line + 1) as u64);
    
    // Move back to cursor position
    write_str("\x1b[1;0H");
}

fn show_help() {
    clear_screen();
    write_line("Vi-like Editor - Simple Line Editor");
    write_line("====================================");
    write_line("");
    write_line("Commands:");
    write_line("  :w          - Write (save) file");
    write_line("  :q          - Quit");
    write_line("  :wq         - Write and quit");
    write_line("  :i          - Enter insert mode");
    write_line("  :d          - Delete current line");
    write_line("  :p          - Print all lines");
    write_line("  :n          - Go to line n");
    write_line("  :h          - Show this help");
    write_line("");
    write_line("Insert mode:");
    write_line("  Enter      - Add line");
    write_line("  Ctrl+D     - Exit insert mode");
    write_line("");
    write_line("Press any key to continue...");
    let _ = read_byte();
}

fn read_line(buf: &mut [u8]) -> usize {
    let mut len = 0;
    loop {
        let c = read_byte();
        match c {
            0x1b => {
                // ESC - cancel
                break;
            }
            8 | 127 => {
                // Backspace
                if len > 0 {
                    len -= 1;
                    write_str("\x08 \x08");
                }
            }
            b'\n' | b'\r' => {
                write_byte(b'\n');
                break;
            }
            c if c >= 32 && c < 127 => {
                if len < buf.len() - 1 {
                    buf[len] = c;
                    len += 1;
                    write_byte(c);
                }
            }
            _ => {}
        }
    }
    buf[len] = 0;
    len
}

fn open_file(filename: &str, editor: &mut Editor) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(VFS_OPEN);
    let mut buf = [0u8; 48];
    let path_bytes = filename.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(48, 0);
    msg.set_u32(52, 0);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return false;
    }

    let result = msg.get_u32(4) as i32;
    if result < 0 {
        return false;
    }

    let fd = result as u32;

    // Read file contents
    let mut read_buf = [0u8; MAX_LINE_LEN];
    let mut line_start = 0;
    let mut line_len = 0;

    loop {
        let mut read_msg = RawMessage::zeroed();
        read_msg.set_m_type(VFS_READ);
        read_msg.set_u32(4, fd);
        read_msg.set_u32(8, read_buf.len() as u32);

        if libsys::ipc::sendrec(VFS, &mut read_msg).is_err() {
            break;
        }

        let n = read_msg.get_u32(4) as usize;
        if n == 0 {
            break;
        }

        // Add remaining line if any
        if line_len > 0 && line_start + line_len < n {
            editor.buffer.add_line(&read_buf[line_start..line_start + line_len]);
            line_len = 0;
        }
    }

    // Add last line if it doesn't end with newline
    if line_len > 0 {
        editor.buffer.add_line(&read_buf[..line_len]);
    }

    // Close file
    let mut close_msg = RawMessage::zeroed();
    close_msg.set_m_type(VFS_CLOSE);
    close_msg.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut close_msg);

    true
}

fn save_file(filename: &str, editor: &mut Editor) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(VFS_OPEN);
    let mut buf = [0u8; 48];
    let path_bytes = filename.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(48, 0o100 | 0o200 | 0o1); // O_CREAT | O_WRONLY | O_TRUNC
    msg.set_u32(52, 0o644);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return false;
    }

    let result = msg.get_u32(4) as i32;
    if result < 0 {
        return false;
    }

    let fd = result as u32;

    // Write each line
    for i in 0..editor.buffer.count {
        let line = editor.buffer.get_line(i).unwrap_or(&[]);
        let mut line_buf = [0u8; MAX_LINE_LEN];
        line_buf[..line.len()].copy_from_slice(line);
        line_buf[line.len()] = b'\n';

        let mut write_msg = RawMessage::zeroed();
        write_msg.set_m_type(VFS_WRITE);
        write_msg.set_u32(4, fd);
        write_msg.set_u32(8, 0);
        write_msg.set_u32(12, (line.len() + 1) as u32);
        write_msg.write_bytes(16, &line_buf[..line.len() + 1]);

        if libsys::ipc::sendrec(VFS, &mut write_msg).is_err() {
            break;
        }
    }

    // Close file
    let mut close_msg = RawMessage::zeroed();
    close_msg.set_m_type(VFS_CLOSE);
    close_msg.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut close_msg);

    editor.buffer.modified = false;
    true
}

fn print_buffer(editor: &Editor) {
    for i in 0..editor.buffer.count {
        write_str("[");
        write_dec((i + 1) as u64);
        write_str("] ");
        if let Some(line) = editor.buffer.get_line(i) {
            write_str(core::str::from_utf8(line).unwrap_or("<binary>"));
        }
        write_byte(b'\n');
    }
}

fn run_editor(filename: Option<&str>) {
    let mut editor = Editor::new();

    // Store filename
    if let Some(name) = filename {
        let name_bytes = name.as_bytes();
        let len = name_bytes.len().min(63);
        editor.filename.as_mut().unwrap_or(&mut [0u8; 64])[..len].copy_from_slice(&name_bytes[..len]);
        
        // Try to open file
        if !open_file(name, &mut editor) {
            write_str("vi: new file: ");
            write_line(name);
        }
    }

    clear_screen();
    write_line("Vi-like Editor - Type :h for help");
    write_line("=================================");
    write_byte(b'\n');

    if editor.buffer.count == 0 {
        write_line("(empty file)");
    } else {
        print_buffer(&editor);
    }

    // Command processing loop
    let mut cmd_buf = [0u8; MAX_LINE_LEN];
    let mut should_quit = false;

    while !should_quit {
        write_str("\x1b[s"); // Save cursor position
        write_str("\x1b[25;0H"); // Move to line 25
        write_str("\x1b[2K"); // Clear line
        write_str(": ");
        
        let cmd_len = read_line(&mut cmd_buf);
        let cmd_str = core::str::from_utf8(&cmd_buf[..cmd_len]).unwrap_or("");

        match cmd_str.trim() {
            "q" | "quit" => {
                if editor.buffer.modified {
                    write_str("No write since last change. Quit anyway? (y/n): ");
                    let mut confirm = [0u8; 2];
                    let confirm_len = read_line(&mut confirm);
                    let confirm_str = core::str::from_utf8(&confirm[..confirm_len]).unwrap_or("");
                    if confirm_str.trim() == "y" || confirm_str.trim() == "Y" {
                        should_quit = true;
                    }
                } else {
                    should_quit = true;
                }
            }
            "w" | "write" => {
                let default_name = [0u8; 64];
                let fname = editor.filename.unwrap_or(default_name);
                let name = core::str::from_utf8(&fname).unwrap_or("a.txt");
                if save_file(name.trim_end_matches('\0'), &mut editor) {
                    write_line("File saved.");
                } else {
                    write_line("Error saving file.");
                }
            }
            "wq" | "x" => {
                let default_name = [0u8; 64];
                let fname = editor.filename.unwrap_or(default_name);
                let name = core::str::from_utf8(&fname).unwrap_or("a.txt");
                if save_file(name.trim_end_matches('\0'), &mut editor) {
                    write_line("File saved.");
                }
                should_quit = true;
            }
            "h" | "help" => {
                show_help();
            }
            "i" | "insert" => {
                write_str("Enter insert mode (Ctrl+D to exit):\n");
                loop {
                    write_str("> ");
                    let line_len = read_line(&mut cmd_buf);
                    if line_len == 1 && cmd_buf[0] == 4 {
                        // Ctrl+D
                        break;
                    }
                    editor.buffer.add_line(&cmd_buf[..line_len]);
                }
            }
            "d" | "delete" => {
                if editor.buffer.count > 0 {
                    editor.buffer.delete_line(editor.cursor_line.min(editor.buffer.count.saturating_sub(1)));
                }
            }
            "p" | "print" => {
                print_buffer(&editor);
            }
            cmd if cmd.starts_with("n ") => {
                // Go to line
                let line_num = cmd[2..].trim().parse::<usize>().unwrap_or(1);
                if line_num > 0 && line_num <= editor.buffer.count {
                    editor.cursor_line = line_num - 1;
                }
            }
            _ => {
                if !cmd_str.trim().is_empty() {
                    write_str("Unknown command: ");
                    write_line(cmd_str);
                }
            }
        }
    }

    clear_screen();
    write_line("Goodbye!");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    // Find filename in payload
    let end = payload.iter().position(|&b| b == 0).unwrap_or(payload.len());
    let filename = core::str::from_utf8(&payload[..end]).ok();

    show_help();
    run_editor(filename);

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
