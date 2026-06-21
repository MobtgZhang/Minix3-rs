//! KDB Built-in Kernel Debugger
//!
//! KDB is a built-in kernel debugger that allows debugging
//! directly on the console without requiring a remote debugger.
//!
//! # Features
//!
//! - Register examination and modification
//! - Memory examination and modification
//! - Stack trace (backtrace)
//! - Process listing
//! - Breakpoint management
//! - Kernel log examination

#![allow(dead_code)]

pub mod commands;
pub mod console;
pub mod breakpoint;

use core::fmt::Write;
use spin::RwLock;

/// KDB state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KdbState {
    /// KDB is not active
    Inactive,
    /// KDB is active and waiting for command
    Waiting,
    /// Processing a command
    Processing,
    /// Stepping through code
    Stepping,
}

impl Default for KdbState {
    fn default() -> Self {
        Self::Inactive
    }
}

/// KDB global state
static KDB_STATE: RwLock<KdbState> = RwLock::new(KdbState::Inactive);

/// Check if KDB is active
pub fn is_active() -> bool {
    *KDB_STATE.read() != KdbState::Inactive
}

/// Enter KDB from an exception
pub fn enter(reason: &str) {
    enter_with_registers(reason, core::ptr::null());
}

/// Enter KDB with register state
pub fn enter_with_registers(reason: &str, regs: *const ()) {
    if !is_active() {
        return;
    }

    // Print banner
    let mut console = console::KdbConsole::new();
    let _ = writeln!(console, "");
    let _ = writeln!(console, "KGDB: {}", reason);
    let _ = writeln!(console, "Type 'help' for available commands.");
    let _ = writeln!(console, "");

    // Enter main loop
    main_loop(&mut console, regs);
}

/// KDB main loop
fn main_loop(console: &mut console::KdbConsole, regs: *const ()) {
    *KDB_STATE.write() = KdbState::Waiting;

    let mut command_buf = [0u8; 256];
    let mut command_len = 0;

    loop {
        // Print prompt
        let _ = console.write_str("kdb> ");

        // Read a line
        command_len = 0;
        loop {
            if let Some(c) = console.read_char() {
                if c == b'\n' || c == b'\r' {
                    let _ = console.write_char(b'\n');
                    break;
                }
                if c == b'\x7f' || c == 8 {
                    // Backspace
                    if command_len > 0 {
                        command_len -= 1;
                        let _ = console.write_str("\x08 \x08");
                    }
                } else if c >= 0x20 && c < 0x7f {
                    if command_len < command_buf.len() - 1 {
                        command_buf[command_len] = c;
                        command_len += 1;
                        let _ = console.write_char(c);
                    }
                }
            }
        }

        // Parse and execute command
        let command = core::str::from_utf8(&command_buf[..command_len]).unwrap_or("");

        if command.is_empty() {
            continue;
        }

        let should_exit = commands::execute(console, command.trim(), regs);

        if should_exit {
            break;
        }
    }

    *KDB_STATE.write() = KdbState::Inactive;
}

/// Initialize KDB
pub fn init() -> Result<(), &'static str> {
    info!("KDB: Initializing built-in debugger");

    // Initialize breakpoint subsystem
    breakpoint::init()?;

    info!("KDB: Built-in debugger initialized");
    info!("KDB: Press SysRq-B or break on debugger to enter");

    Ok(())
}

/// Trigger a breakpoint exception to enter KDB
pub fn breakpoint() {
    unsafe {
        core::arch::asm!(
            "int 3",
            options(noreturn)
        );
    }
}

/// Immediate breakpoint (works even if KDB not initialized)
pub fn immediate_breakpoint() {
    unsafe {
        // Use ud2 instruction which is guaranteed to cause an exception
        core::arch::asm!(
            ".byte 0x0f, 0x0b",
            options(noreturn)
        );
    }
}
