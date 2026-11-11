//! Kernel Debugging Support
//!
//! This module provides debugging capabilities for the kernel,
//! including:
//! - Kernel panic handler
//! - Kernel logging
//! - Debug output (serial, VGA, etc.)
//! - Stack trace
//! - Memory dump
//! - Kernel tracing

#![no_std]

use alloc::vec::Vec;

// ─── Debug Levels ─────────────────────────────────────────────────────

/// Debug/log level
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Critical,
    None,
}

impl LogLevel {
    pub fn from_str(s: &str) -> Self {
        match s {
            "trace" => LogLevel::Trace,
            "debug" => LogLevel::Debug,
            "info" => LogLevel::Info,
            "warn" => LogLevel::Warn,
            "error" => LogLevel::Error,
            "critical" => LogLevel::Critical,
            _ => LogLevel::Info,
        }
    }

    pub fn to_str(&self) -> &'static str {
        match self {
            LogLevel::Trace => "TRACE",
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
            LogLevel::Critical => "CRITICAL",
            LogLevel::None => "",
        }
    }

    pub fn color(&self) -> u8 {
        match self {
            LogLevel::Trace => 0x08, // Gray
            LogLevel::Debug => 0x07, // White
            LogLevel::Info => 0x0F, // Bright white
            LogLevel::Warn => 0x0E, // Yellow
            LogLevel::Error => 0x0C, // Light red
            LogLevel::Critical => 0x04, // Red
            LogLevel::None => 0x07,
        }
    }
}

// ─── Serial Port ────────────────────────────────────────────────────────

/// Serial port debug output
pub mod serial {
    use super::*;

    const COM1: u16 = 0x3F8;
    const COM2: u16 = 0x2F8;

    /// Initialize serial port
    pub fn init(port: u16) {
        // Disable interrupts
        outb(port + 1, 0x00);
        
        // Set baud rate (115200 / 9600 = 12)
        outb(port + 3, 0x80);
        outb(port + 0, 12);
        outb(port + 1, 0x00);
        
        // 8 bits, no parity, one stop bit
        outb(port + 3, 0x03);
        
        // Enable FIFO, clear with 14-byte threshold
        outb(port + 2, 0xC7);
        
        // IRQs enabled, RTS/DSR set
        outb(port + 4, 0x0F);
        
        // Loopback mode
        outb(port + 4, 0x1E);
        
        // Test serial chip
        outb(port, 0xAE);
        if inb(port) != 0xAE {
            // Serial chip not found
            return;
        }
        
        // Normal mode
        outb(port + 4, 0x0F);
        
        // Enable interrupts
        outb(port + 1, 0x01);
    }

    /// Check if serial port has data
    pub fn received(port: u16) -> bool {
        inb(port + 5) & 1 != 0
    }

    /// Read from serial port
    pub fn readb(port: u16) -> u8 {
        while !received(port) {}
        inb(port)
    }

    /// Check if serial port is ready to transmit
    pub fn is_transmit_empty(port: u16) -> bool {
        inb(port + 5) & 0x20 != 0
    }

    /// Write byte to serial port
    pub fn writeb(port: u16, b: u8) {
        while !is_transmit_empty(port) {}
        outb(port, b);
    }

    /// Write string to serial port
    pub fn write_str(port: u16, s: &str) {
        for b in s.bytes() {
            writeb(port, b);
        }
    }

    #[inline(always)]
    fn inb(port: u16) -> u8 {
        let value: u8;
        unsafe {
            core::arch::asm!(
                "inb %dx, %al",
                out("al") value,
                in("dx") port,
                options(att_syntax, nomem, nostack, preserves_flags)
            );
        }
        value
    }

    #[inline(always)]
    fn outb(port: u16, value: u8) {
        unsafe {
            core::arch::asm!(
                "outb %al, %dx",
                in("dx") port,
                in("al") value,
                options(att_syntax, nomem, nostack, preserves_flags)
            );
        }
    }
}

// ─── VGA Text Mode ────────────────────────────────────────────────────

/// VGA text mode debug output
pub mod vga {
    use super::*;

    const VGA_MEMORY: usize = 0xB8000;
    const VGA_WIDTH: usize = 80;
    const VGA_HEIGHT: usize = 25;

    /// VGA color
    #[derive(Debug, Clone, Copy)]
    pub enum Color {
        Black = 0,
        Blue = 1,
        Green = 2,
        Cyan = 3,
        Red = 4,
        Magenta = 5,
        Brown = 6,
        LightGray = 7,
        DarkGray = 8,
        LightBlue = 9,
        LightGreen = 10,
        LightCyan = 11,
        LightRed = 12,
        Pink = 13,
        Yellow = 14,
        White = 15,
    }

    /// VGA character attribute
    #[derive(Debug, Clone, Copy)]
    pub struct Attribute(Color, Color);

    impl Attribute {
        pub fn new(fg: Color, bg: Color) -> Self {
            Self(fg, bg)
        }

        pub fn to_u8(&self) -> u8 {
            (self.1 as u8) << 4 | (self.0 as u8)
        }
    }

    /// VGA cursor position
    static mut CURSOR_X: usize = 0;
    static mut CURSOR_Y: usize = 0;

    /// Clear screen
    pub fn clear() {
        unsafe {
            CURSOR_X = 0;
            CURSOR_Y = 0;
        }
        
        let attr = Attribute::new(Color::Black, Color::Black).to_u8();
        for i in 0..VGA_WIDTH * VGA_HEIGHT {
            let ptr = (VGA_MEMORY + i * 2) as *mut u16;
            unsafe {
                core::ptr::write_volatile(ptr, (attr as u16) << 8);
            }
        }
    }

    /// Scroll screen up by one line
    fn scroll() {
        unsafe {
            if CURSOR_Y >= VGA_HEIGHT {
                // Move lines up
                let start = VGA_MEMORY as *mut u16;
                for i in 0..(VGA_HEIGHT - 1) * VGA_WIDTH {
                    let src = start.add((i + VGA_WIDTH) as usize);
                    let dst = start.add(i as usize);
                    unsafe {
                        core::ptr::copy_nonoverlapping(src, dst, 1);
                    }
                }
                
                // Clear last line
                let attr = Attribute::new(Color::Black, Color::Black).to_u8();
                for i in 0..VGA_WIDTH {
                    let ptr = start.add((VGA_HEIGHT - 1) * VGA_WIDTH + i);
                    unsafe {
                        core::ptr::write_volatile(ptr, (attr as u16) << 8);
                    }
                }
                
                CURSOR_Y = VGA_HEIGHT - 1;
            }
        }
    }

    /// Move cursor
    fn move_cursor(x: usize, y: usize) {
        unsafe {
            CURSOR_X = x;
            CURSOR_Y = y;
        }
        
        let pos = y * VGA_WIDTH + x;
        
        // Set cursor low byte
        outb(0x3D4, 0x0F);
        outb(0x3D5, (pos & 0xFF) as u8);
        
        // Set cursor high byte
        outb(0x3D4, 0x0E);
        outb(0x3D5, ((pos >> 8) & 0xFF) as u8);
    }

    /// Put character at current position
    fn put_char(c: u8, attr: Attribute) {
        unsafe {
            if CURSOR_X >= VGA_WIDTH {
                CURSOR_X = 0;
                CURSOR_Y += 1;
            }
            
            if CURSOR_Y >= VGA_HEIGHT {
                scroll();
            }
            
            let pos = CURSOR_Y * VGA_WIDTH + CURSOR_X;
            let ptr = (VGA_MEMORY + pos * 2) as *mut u16;
            
            unsafe {
                core::ptr::write_volatile(ptr, ((attr.to_u8() as u16) << 8) | (c as u16));
            }
            
            CURSOR_X += 1;
            move_cursor(CURSOR_X, CURSOR_Y);
        }
    }

    /// Write string to VGA
    pub fn write_str(s: &str) {
        let attr = Attribute::new(Color::LightGray, Color::Black);
        for c in s.bytes() {
            match c {
                b'\n' => unsafe {
                    CURSOR_X = 0;
                    CURSOR_Y += 1;
                    scroll();
                    move_cursor(CURSOR_X, CURSOR_Y);
                },
                _ => put_char(c, attr),
            }
        }
    }

    /// Write formatted string to VGA
    pub fn write_formatted(fmt: &str, args: &[u64]) {
        let mut arg_idx = 0;
        let mut i = 0;
        
        while i < fmt.len() {
            if fmt.as_bytes()[i] == b'%' {
                i += 1;
                if i < fmt.len() {
                    match fmt.as_bytes()[i] {
                        b'd' | b'x' | b'p' => {
                            if arg_idx < args.len() {
                                let n = args[arg_idx];
                                arg_idx += 1;
                                let s = if fmt.as_bytes()[i] == b'x' || fmt.as_bytes()[i] == b'p' {
                                    format_hex(n)
                                } else {
                                    format_decimal(n)
                                };
                                write_str(&s);
                            }
                        }
                        b's' => {
                            // String argument not supported in this simple impl
                        }
                        b'%' => put_char(b'%', Attribute::new(Color::LightGray, Color::Black)),
                        _ => {}
                    }
                }
            } else {
                put_char(fmt.as_bytes()[i], Attribute::new(Color::LightGray, Color::Black));
            }
            i += 1;
        }
    }

    fn format_hex(n: u64) -> String {
        const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
        let mut buf = [b'0', b'x', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0'];
        let mut i = 17;
        let mut n = n;
        
        if n == 0 {
            return "0x0".to_string();
        }
        
        while n > 0 && i > 2 {
            i -= 1;
            buf[i] = HEX_CHARS[(n & 0xF) as usize];
            n >>= 4;
        }
        
        let start = if buf[1] == b'0' { 1 } else { 0 };
        core::str::from_utf8(&buf[start..17]).unwrap_or("").to_string()
    }

    fn format_decimal(n: u64) -> String {
        if n == 0 {
            return "0".to_string();
        }
        
        let mut buf = [b'0'; 32];
        let mut i = 31;
        let mut n = n;
        
        while n > 0 && i > 0 {
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
            i -= 1;
        }
        
        let start = i + 1;
        core::str::from_utf8(&buf[start..32]).unwrap_or("").to_string()
    }

    #[inline(always)]
    fn outb(port: u16, value: u8) {
        unsafe {
            core::arch::asm!(
                "outb %al, %dx",
                in("dx") port,
                in("al") value,
                options(att_syntax, nomem, nostack, preserves_flags)
            );
        }
    }
}

// ─── Kernel Panic ─────────────────────────────────────────────────────

/// Kernel panic information
#[derive(Debug)]
pub struct PanicInfo {
    pub message: &'static str,
    pub file: &'static str,
    pub line: u32,
    pub column: u32,
    pub function: &'static str,
    pub registers: Option<Registers>,
    pub stack_trace: [u64; 16],
    pub stack_trace_len: usize,
}

/// CPU registers at panic
#[derive(Debug)]
pub struct Registers {
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub rsp: u64,
    pub rflags: u64,
    pub cs: u64,
    pub ss: u64,
}

/// Trigger a kernel panic
pub fn panic(info: &PanicInfo) -> ! {
    // Disable interrupts
    unsafe {
        core::arch::asm!("cli", options(nostack));
    }

    // Clear screen
    vga::clear();
    
    // Print panic message
    vga::write_str("\n\nKERNEL PANIC\n");
    vga::write_str("============\n\n");
    
    vga::write_str("Message: ");
    vga::write_str(info.message);
    vga::write_str("\n\n");
    
    vga::write_str("Location: ");
    vga::write_str(info.file);
    vga::write_str(":");
    vga::write_str(&info.line.to_string());
    vga::write_str("\n\n");
    
    if let Some(ref regs) = info.registers {
        vga::write_str("Registers:\n");
        vga::write_str("  RIP: "); vga::write_str(&format_hex(regs.rip)); vga::write_str("\n");
        vga::write_str("  RAX: "); vga::write_str(&format_hex(regs.rax)); vga::write_str("\n");
        vga::write_str("  RBX: "); vga::write_str(&format_hex(regs.rbx)); vga::write_str("\n");
        vga::write_str("  RCX: "); vga::write_str(&format_hex(regs.rcx)); vga::write_str("\n");
        vga::write_str("  RDX: "); vga::write_str(&format_hex(regs.rdx)); vga::write_str("\n");
        vga::write_str("  RSI: "); vga::write_str(&format_hex(regs.rsi)); vga::write_str("\n");
        vga::write_str("  RDI: "); vga::write_str(&format_hex(regs.rdi)); vga::write_str("\n");
        vga::write_str("  RBP: "); vga::write_str(&format_hex(regs.rbp)); vga::write_str("\n");
        vga::write_str("  RSP: "); vga::write_str(&format_hex(regs.rsp)); vga::write_str("\n");
        vga::write_str("  R8:  "); vga::write_str(&format_hex(regs.r8)); vga::write_str("\n");
        vga::write_str("  R9:  "); vga::write_str(&format_hex(regs.r9)); vga::write_str("\n");
        vga::write_str("  R10: "); vga::write_str(&format_hex(regs.r10)); vga::write_str("\n");
        vga::write_str("  R11: "); vga::write_str(&format_hex(regs.r11)); vga::write_str("\n");
        vga::write_str("  R12: "); vga::write_str(&format_hex(regs.r12)); vga::write_str("\n");
        vga::write_str("  R13: "); vga::write_str(&format_hex(regs.r13)); vga::write_str("\n");
        vga::write_str("  R14: "); vga::write_str(&format_hex(regs.r14)); vga::write_str("\n");
        vga::write_str("  R15: "); vga::write_str(&format_hex(regs.r15)); vga::write_str("\n");
        vga::write_str("  RFLAGS: "); vga::write_str(&format_hex(regs.rflags)); vga::write_str("\n");
        vga::write_str("  CS:  "); vga::write_str(&format_hex(regs.cs)); vga::write_str("\n");
        vga::write_str("  SS:  "); vga::write_str(&format_hex(regs.ss)); vga::write_str("\n");
    }
    
    vga::write_str("\nStack trace:\n");
    for i in 0..info.stack_trace_len {
        vga::write_str("  #");
        vga::write_str(&i.to_string());
        vga::write_str("  ");
        vga::write_str(&format_hex(info.stack_trace[i]));
        vga::write_str("\n");
    }
    
    vga::write_str("\n\nSystem halted. Press any key to reboot...\n");
    
    // Halt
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

fn format_hex(n: u64) -> String {
    const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
    let mut buf = [b'0', b'x', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0'];
    let mut i = 17;
    let mut n = n;
    
    if n == 0 {
        return "0x0".to_string();
    }
    
    while n > 0 && i > 2 {
        i -= 1;
        buf[i] = HEX_CHARS[(n & 0xF) as usize];
        n >>= 4;
    }
    
    let start = if buf[1] == b'0' { 1 } else { 0 };
    core::str::from_utf8(&buf[start..17]).unwrap_or("").to_string()
}

// ─── Kernel Tracing ───────────────────────────────────────────────────

/// Kernel trace event
#[derive(Debug)]
pub struct TraceEvent {
    pub timestamp: u64,
    pub event_type: TraceEventType,
    pub cpu_id: u32,
    pub data: [u64; 4],
}

#[derive(Debug, Clone, Copy)]
pub enum TraceEventType {
    Schedule,
    Interrupt,
    Syscall,
    PageFault,
    LockAcquire,
    LockRelease,
    ProcessCreate,
    ProcessExit,
    MemoryAlloc,
    MemoryFree,
    Custom(u32),
}

/// Kernel trace buffer
pub struct TraceBuffer {
    events: [Option<TraceEvent>; 1024],
    head: usize,
    count: usize,
}

impl TraceBuffer {
    pub fn new() -> Self {
        Self {
            events: [None; 1024],
            head: 0,
            count: 0,
        }
    }

    pub fn add_event(&mut self, event: TraceEvent) {
        self.events[self.head] = Some(event);
        self.head = (self.head + 1) % 1024;
        if self.count < 1024 {
            self.count += 1;
        }
    }

    pub fn get_events(&self) -> Vec<&TraceEvent> {
        let mut result = Vec::new();
        if self.count < 1024 {
            for i in 0..self.count {
                if let Some(ref e) = self.events[i] {
                    result.push(e);
                }
            }
        } else {
            for i in self.head..1024 {
                if let Some(ref e) = self.events[i] {
                    result.push(e);
                }
            }
            for i in 0..self.head {
                if let Some(ref e) = self.events[i] {
                    result.push(e);
                }
            }
        }
        result
    }
}

impl Default for TraceBuffer {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Memory Dump ─────────────────────────────────────────────────────

/// Dump memory in hex and ASCII format
pub fn dump_memory(addr: u64, len: usize) {
    vga::write_str("\nMemory dump at ");
    vga::write_str(&format_hex(addr));
    vga::write_str(":\n");
    
    let ptr = addr as *const u8;
    
    for i in 0..len {
        if i % 16 == 0 {
            vga::write_str(&format_hex((addr + i as u64) as u64));
            vga::write_str(": ");
        }
        
        let byte = unsafe { core::ptr::read_volatile(ptr.add(i)) };
        vga::write_str(&format!("{:02X} ", byte));
        
        if i % 16 == 15 || i == len - 1 {
            // Pad to 16 bytes
            for _ in 0..(15 - (i % 16)) {
                vga::write_str("   ");
            }
            vga::write_str(" |");
            
            // ASCII
            let start = if i >= 15 { i - 15 } else { 0 };
            for j in start..=i {
                let byte = unsafe { core::ptr::read_volatile(ptr.add(j)) };
                let c = if byte >= 32 && byte < 127 {
                    byte as char
                } else {
                    '.'
                };
                vga::write_str(&c.to_string());
            }
            vga::write_str("|\n");
        }
    }
}
