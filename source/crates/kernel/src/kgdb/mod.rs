//! KGDB Remote Debugging Support
//!
//! This module provides KGDB (Kernel GDB) remote debugging support,
//! allowing a host debugger to connect to the kernel via a serial port
//! and debug it in real-time.
//!
//! # Reference
//!
//! KGDB protocol is documented in the Linux kernel source:
//! `Documentation/dev-tools/gdb-kernel-debugging.rst`
//!
//! Serial configuration follows the standard GDB remote protocol.

#![allow(dead_code)]

pub mod protocol;
pub mod gdbstub;
pub mod arch;

use core::sync::atomic::{AtomicBool, Ordering};

/// KGDB state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KgdbState {
    /// KGDB is not initialized
    Uninitialized,
    /// Waiting for debugger connection
    WaitingForConnection,
    /// Connected and ready for commands
    Connected,
    /// Exception occurred, waiting for debugger
    InException,
    /// Processing a command
    Processing,
    /// Stepping instruction
    Stepping,
    /// Kernel panic, waiting for debugger
    Panicked,
}

impl Default for KgdbState {
    fn default() -> Self {
        Self::Uninitialized
    }
}

/// KGDB global state
static KGDB_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Check if KGDB is active
pub fn is_active() -> bool {
    KGDB_ACTIVE.load(Ordering::SeqCst)
}

/// KGDB initialization
pub fn init() -> Result<(), &'static str> {
    if KGDB_ACTIVE.swap(true, Ordering::SeqCst) {
        return Err("KGDB already initialized");
    }

    info!("KGDB: Initializing remote debugging support");

    // Initialize architecture-specific support
    arch::init()?;

    info!("KGDB: Remote debugging enabled");
    info!("KGDB: Connect with 'target remote /dev/ttyS0' or 'target remote :1234'");

    Ok(())
}

/// KGDB shutdown
pub fn shutdown() {
    KGDB_ACTIVE.store(false, Ordering::SeqCst);
    info!("KGDB: Remote debugging disabled");
}

/// Handle an exception
pub fn handle_exception(regs: &arch::Registers) {
    if !is_active() {
        return;
    }

    // Send exception notification to debugger
    gdbstub::notify_exception(regs);

    // Enter the KGDB main loop
    kgdb_loop(regs);
}

/// KGDB main loop
fn kgdb_loop(regs: &mut arch::Registers) {
    use protocol::GdbPacket;

    info!("KGDB: Entering debug mode");

    loop {
        // Wait for a command packet
        match gdbstub::recv_packet() {
            Ok(packet) => {
                let response = process_command(&packet, regs);

                // Send response
                if let Err(e) = gdbstub::send_packet(&response) {
                    error!("KGDB: Failed to send response: {:?}", e);
                    break;
                }

                // Check if we should exit debug mode
                if should_exit_debug_mode(&response) {
                    info!("KGDB: Resuming execution");
                    break;
                }
            }
            Err(e) => {
                error!("KGDB: Failed to receive packet: {:?}", e);
                break;
            }
        }
    }
}

/// Process a GDB command
fn process_command(packet: &protocol::GdbPacket, regs: &mut arch::Registers) -> protocol::GdbPacket {
    use protocol::GdbCommand;

    match packet.command() {
        GdbCommand::GetRegisters => {
            // Return all registers
            let data = arch::pack_registers(regs);
            protocol::GdbPacket::Response(data)
        }

        GdbCommand::SetRegisters(data) => {
            // Set all registers
            if let Ok(()) = arch::unpack_registers(&data, regs) {
                protocol::GdbPacket::Ok
            } else {
                protocol::GdbPacket::Error(b'E')
            }
        }

        GdbCommand::ReadMemory(addr, len) => {
            // Read memory
            let mut data = Vec::with_capacity(len);
            for i in 0..len {
                if let Some(byte) = arch::read_memory_byte(addr + i) {
                    data.push(byte);
                } else {
                    // Memory read failed
                    return protocol::GdbPacket::Error(b'E');
                }
            }
            protocol::GdbPacket::Response(data)
        }

        GdbCommand::WriteMemory(addr, data) => {
            // Write memory
            for (i, &byte) in data.iter().enumerate() {
                if arch::write_memory_byte(addr + i, byte).is_err() {
                    return protocol::GdbPacket::Error(b'E');
                }
            }
            protocol::GdbPacket::Ok
        }

        GdbCommand::WriteMemoryBinary(addr, data) => {
            // Write memory (binary data)
            for (i, &byte) in data.iter().enumerate() {
                if arch::write_memory_byte(addr + i, byte).is_err() {
                    return protocol::GdbPacket::Error(b'E');
                }
            }
            protocol::GdbPacket::Ok
        }

        GdbCommand::Continue => {
            // Continue execution
            protocol::GdbPacket::Ok
        }

        GdbCommand::Step => {
            // Single step
            arch::enable_singlestep(regs);
            protocol::GdbPacket::Ok
        }

        GdbCommand::SetThread(threads) => {
            // For single-threaded kernel, just acknowledge
            if threads.is_empty() || threads[0] == 1 {
                protocol::GdbPacket::Ok
            } else {
                protocol::GdbPacket::Error(b'E')
            }
        }

        GdbCommand::QuerySupported(features) => {
            // Report supported features
            let supported = "PacketSize=4096;qXfer:features:read+;multiprocess+";
            protocol::GdbPacket::Response(supported.as_bytes().to_vec())
        }

        GdbCommand::QueryXferFeatures(read) => {
            // Return target description XML
            if read {
                let target_xml = arch::get_target_description();
                protocol::GdbPacket::Response(target_xml)
            } else {
                protocol::GdbPacket::Error(b'E')
            }
        }

        GdbCommand::QueryThreadInfo => {
            // Single thread: just return 1
            protocol::GdbPacket::Response(b"l".to_vec())
        }

        GdbCommand::QueryCurrentThread => {
            // Return current thread (1)
            protocol::GdbPacket::Response(b"l".to_vec())
        }

        GdbCommand::QueryC -> {
            // Return current thread ID
            protocol::GdbPacket::Response(b"l".to_vec())
        }

        GdbCommand::QueryAttached => {
            // Always attached to kernel
            protocol::GdbPacket::Response(b"1".to_vec())
        }

        GdbCommand::QueryStatus => {
            // Kernel is running
            protocol::GdbPacket::Response(b"T".to_vec())
        }

        GdbCommand::Breakpoint(breakpoint_type, addr) => {
            match breakpoint_type {
                0 => {
                    // Memory breakpoint (watchpoint)
                    arch::set_watchpoint(addr, 1).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                1 => {
                    // Hardware breakpoint
                    arch::set_breakpoint(addr).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                2 => {
                    // Write watchpoint
                    arch::set_watchpoint(addr, 2).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                3 => {
                    // Read watchpoint
                    arch::set_watchpoint(addr, 1).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                4 => {
                    // Access watchpoint
                    arch::set_watchpoint(addr, 3).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                _ => protocol::GdbPacket::Error(b'E'),
            }
        }

        GdbCommand::RemoveBreakpoint(breakpoint_type, addr) => {
            match breakpoint_type {
                0 => {
                    // Memory breakpoint (watchpoint)
                    arch::clear_watchpoint(addr).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                1 => {
                    // Hardware breakpoint
                    arch::clear_breakpoint(addr).map(|_| protocol::GdbPacket::Ok)
                        .unwrap_or(protocol::GdbPacket::Error(b'E'))
                }
                _ => protocol::GdbPacket::Error(b'E'),
            }
        }

        GdbCommand::Restart => {
            // For kernel, this would trigger a reboot
            protocol::GdbPacket::Ok
        }

        GdbCommand::Detach => {
            // Resume and detach
            protocol::GdbPacket::Ok
        }

        GdbCommand::Unknown(cmd) => {
            warn!("KGDB: Unknown command: {:02x}", cmd);
            // Return empty response for unknown commands
            protocol::GdbPacket::Empty
        }
    }
}

/// Check if we should exit debug mode
fn should_exit_debug_mode(response: &protocol::GdbPacket) -> bool {
    match response {
        protocol::GdbPacket::Ok => true,
        _ => false,
    }
}
