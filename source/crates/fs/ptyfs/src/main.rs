//! Pseudo-terminal File System (PTYFS)
//!
//! This file system implements BSD-style pseudo-terminals (PTYs).
//! PTYs provide a pair of virtual serial ports (master and slave)
//! that allow processes to communicate as if they were connected
//! by a physical serial cable.
//!
//! # Architecture
//!
//! - Each PTY consists of a master device and a slave device
//! - Data written to the master is read from the slave and vice versa
//! - The slave device appears as a terminal device to the application
//!
//! # PTY naming convention
//!
//! PTYs are named as /dev/ptyXX (master) and /dev/ttyXX (slave)
//! where XX is a number (0-15) for the PTY number

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

mod pty;
mod pty_master;
mod pty_slave;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use pty::{MAX_PTYS, Pty};

/// PTYFS endpoint - matches SYSTEM_TASK + 0x50
pub const PTYFS_ENDPOINT: Endpoint = Endpoint::new(0x50);

/// Maximum number of PTY sessions
const MAX_SESSIONS: usize = 16;

/// PTY session - links master and slave file descriptors
#[derive(Debug, Clone, Copy)]
struct PtySession {
    /// PTY index
    pty_index: usize,
    /// Master file descriptor (in PTYFS context)
    master_fd: Option<u32>,
    /// Slave file descriptor (in PTYFS context)
    slave_fd: Option<u32>,
    /// Session leader PID
    session_leader: u32,
    /// Foreground process group
    foreground_pgrp: u32,
    /// Window size (rows, cols)
    window_size: (u16, u16),
    /// PTY state
    state: PtyState,
}

/// PTY session states
#[derive(Debug, Clone, Copy, PartialEq)]
enum PtyState {
    /// Session not allocated
    Free,
    /// Master and slave open, session active
    Active,
    /// Master closed, waiting for slave to close
    Orphaned,
    /// Fully closed
    Closed,
}

/// Global PTY state
static mut PTY_SESSIONS: [PtySession; MAX_SESSIONS] = [PtySession {
    pty_index: 0,
    master_fd: None,
    slave_fd: None,
    session_leader: 0,
    foreground_pgrp: 0,
    window_size: (24, 80),
    state: PtyState::Free,
}; MAX_SESSIONS];

/// Global PTY array
static mut PTYS: [Pty; MAX_PTYS] = [Pty::new(0); MAX_PTYS];

/// Initialize PTYFS
fn init() {
    info!("ptyfs: pseudo-terminal file system initializing");
    
    unsafe {
        // Initialize all sessions to free
        for session in PTY_SESSIONS.iter_mut() {
            session.state = PtyState::Free;
        }
        
        // Initialize all PTYs
        for (i, pty) in PTYS.iter_mut().enumerate() {
            *pty = Pty::new(i);
        }
    }
    
    info!("ptyfs: {} PTYs available", MAX_PTYS);
}

/// Find a free PTY session
fn alloc_session() -> Option<usize> {
    unsafe {
        for (i, session) in PTY_SESSIONS.iter().enumerate() {
            if session.state == PtyState::Free {
                return Some(i);
            }
        }
    }
    None
}

/// Find a free PTY index
fn alloc_pty() -> Option<usize> {
    unsafe {
        for (i, pty) in PTYS.iter().enumerate() {
            if !pty.is_allocated() {
                return Some(i);
            }
        }
    }
    None
}

/// Allocate a new PTY pair
fn pty_alloc() -> Option<(usize, usize)> {
    let session_idx = alloc_session()?;
    let pty_idx = alloc_pty()?;
    
    unsafe {
        let session = &mut PTY_SESSIONS[session_idx];
        session.pty_index = pty_idx;
        session.master_fd = None;
        session.slave_fd = None;
        session.session_leader = 0;
        session.foreground_pgrp = 0;
        session.window_size = (24, 80);
        session.state = PtyState::Active;
        
        // Initialize the PTY
        PTYS[pty_idx].allocate();
    }
    
    Some((session_idx, pty_idx))
}

/// Release a PTY session
fn release_session(session_idx: usize) {
    if session_idx >= MAX_SESSIONS {
        return;
    }
    
    unsafe {
        let session = &mut PTY_SESSIONS[session_idx];
        if session.state != PtyState::Free {
            let pty_idx = session.pty_index;
            if pty_idx < MAX_PTYS {
                PTYS[pty_idx].release();
            }
            session.state = PtyState::Free;
            session.master_fd = None;
            session.slave_fd = None;
        }
    }
}

/// Set window size for a PTY
fn set_window_size(session_idx: usize, rows: u16, cols: u16) -> bool {
    if session_idx >= MAX_SESSIONS {
        return false;
    }
    
    unsafe {
        let session = &mut PTY_SESSIONS[session_idx];
        if session.state != PtyState::Free {
            session.window_size = (rows, cols);
            let pty_idx = session.pty_index;
            if pty_idx < MAX_PTYS {
                PTYS[pty_idx].set_window_size(rows, cols);
            }
            return true;
        }
    }
    false
}

/// Get window size for a PTY
fn get_window_size(session_idx: usize) -> Option<(u16, u16)> {
    if session_idx >= MAX_SESSIONS {
        return None;
    }
    
    unsafe {
        let session = &mut PTY_SESSIONS[session_idx];
        if session.state != PtyState::Free {
            return Some(session.window_size);
        }
    }
    None
}

/// Get PTY name (e.g., "pty0" or "tty0")
fn get_pty_name(session_idx: usize, is_master: bool) -> Option<[u8; 32]> {
    if session_idx >= MAX_SESSIONS {
        return None;
    }
    
    unsafe {
        let session = &mut PTY_SESSIONS[session_idx];
        if session.state == PtyState::Free {
            return None;
        }
        
        let pty_idx = session.pty_index;
        let prefix = if is_master { "pty" } else { "tty" };
        let mut name = [0u8; 32];
        
        // Copy prefix
        for (i, &b) in prefix.bytes().enumerate() {
            name[i] = b;
        }
        
        // Convert index to string
        let idx_str = pty_idx.to_string();
        for (i, &b) in idx_str.bytes().enumerate() {
            name[3 + i] = b;
        }
        
        Some(name)
    }
}

/// PTY operations
const PTY_ALLOC: u32 = 0x0001;
const PTY_RELEASE: u32 = 0x0002;
const PTY_WRITE: u32 = 0x0003;
const PTY_READ: u32 = 0x0004;
const PTY_GET_NAME: u32 = 0x0005;
const PTY_SET_WINDOW_SIZE: u32 = 0x0006;
const PTY_GET_WINDOW_SIZE: u32 = 0x0007;
const PTY_OPEN_MASTER: u32 = 0x0008;
const PTY_OPEN_SLAVE: u32 = 0x0009;
const PTY_HUP: u32 = 0x000A;

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    match call {
        PTY_ALLOC => {
            // Allocate a new PTY pair
            match pty_alloc() {
                Some((session_idx, _pty_idx)) => {
                    reply.set_m_type(PTY_ALLOC);
                    reply.set_u32(4, session_idx as u32);
                    reply.set_u32(8, 0); // Success
                }
                None => {
                    reply.set_m_type(PTY_ALLOC);
                    reply.set_u32(4, 0xFFFFFFFF); // Error
                    reply.set_u32(8, Error::NoMem.errno() as u32);
                }
            }
        }
        
        PTY_RELEASE => {
            // Release a PTY session
            let session_idx = msg.get_u32(4) as usize;
            release_session(session_idx);
            reply.set_m_type(PTY_RELEASE);
            reply.set_u32(4, 0);
        }
        
        PTY_WRITE => {
            // Write to PTY master (data goes to slave)
            let session_idx = msg.get_u32(4) as usize;
            let count = msg.get_u32(8) as usize;
            let buf_ptr = msg.get_u32(12) as usize;
            
            if session_idx >= MAX_SESSIONS {
                reply.set_m_type(PTY_WRITE);
                reply.set_u32(4, Error::BadAddr.errno() as u32);
                return Some(reply);
            }
            
            unsafe {
                let session = &mut PTY_SESSIONS[session_idx];
                if session.state == PtyState::Free {
                    reply.set_m_type(PTY_WRITE);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                    return Some(reply);
                }
                
                let pty_idx = session.pty_index;
                if pty_idx < MAX_PTYS {
                    let data = core::slice::from_raw_parts(buf_ptr as *const u8, count);
                    let written = PTYS[pty_idx].write_to_slave(data);
                    reply.set_m_type(PTY_WRITE);
                    reply.set_u32(4, written as u32);
                } else {
                    reply.set_m_type(PTY_WRITE);
                    reply.set_u32(4, Error::Io.errno() as u32);
                }
            }
        }
        
        PTY_READ => {
            // Read from PTY master (data from slave)
            let session_idx = msg.get_u32(4) as usize;
            let count = msg.get_u32(8) as usize;
            let buf_ptr = msg.get_u32(12) as usize;
            
            if session_idx >= MAX_SESSIONS {
                reply.set_m_type(PTY_READ);
                reply.set_u32(4, Error::BadAddr.errno() as u32);
                return Some(reply);
            }
            
            unsafe {
                let session = &mut PTY_SESSIONS[session_idx];
                if session.state == PtyState::Free {
                    reply.set_m_type(PTY_READ);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                    return Some(reply);
                }
                
                let pty_idx = session.pty_index;
                if pty_idx < MAX_PTYS {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, count);
                    let read = PTYS[pty_idx].read_from_slave(buf);
                    reply.set_m_type(PTY_READ);
                    reply.set_u32(4, read as u32);
                } else {
                    reply.set_m_type(PTY_READ);
                    reply.set_u32(4, Error::Io.errno() as u32);
                }
            }
        }
        
        PTY_GET_NAME => {
            // Get PTY name (master or slave)
            let session_idx = msg.get_u32(4) as usize;
            let is_master = msg.get_u32(8) != 0;
            let name_ptr = msg.get_u32(12) as usize;
            
            if let Some(name) = get_pty_name(session_idx, is_master) {
                unsafe {
                    core::ptr::copy_nonoverlapping(name.as_ptr(), name_ptr as *mut u8, 32);
                }
                reply.set_m_type(PTY_GET_NAME);
                reply.set_u32(4, 0);
            } else {
                reply.set_m_type(PTY_GET_NAME);
                reply.set_u32(4, Error::NoEnt.errno() as u32);
            }
        }
        
        PTY_SET_WINDOW_SIZE => {
            // Set window size
            let session_idx = msg.get_u32(4) as usize;
            let rows = msg.get_u32(8) as u16;
            let cols = msg.get_u32(12) as u16;
            
            if set_window_size(session_idx, rows, cols) {
                reply.set_m_type(PTY_SET_WINDOW_SIZE);
                reply.set_u32(4, 0);
            } else {
                reply.set_m_type(PTY_SET_WINDOW_SIZE);
                reply.set_u32(4, Error::NoEnt.errno() as u32);
            }
        }
        
        PTY_GET_WINDOW_SIZE => {
            // Get window size
            let session_idx = msg.get_u32(4) as usize;
            
            if let Some((rows, cols)) = get_window_size(session_idx) {
                reply.set_m_type(PTY_GET_WINDOW_SIZE);
                reply.set_u32(4, 0);
                reply.set_u32(8, rows as u32);
                reply.set_u32(12, cols as u32);
            } else {
                reply.set_m_type(PTY_GET_WINDOW_SIZE);
                reply.set_u32(4, Error::NoEnt.errno() as u32);
            }
        }
        
        PTY_OPEN_MASTER => {
            // Open master side
            let session_idx = msg.get_u32(4) as usize;
            
            if session_idx >= MAX_SESSIONS {
                reply.set_m_type(PTY_OPEN_MASTER);
                reply.set_u32(4, Error::BadAddr.errno() as u32);
                return Some(reply);
            }
            
            unsafe {
                let session = &mut PTY_SESSIONS[session_idx];
                if session.state == PtyState::Free {
                    reply.set_m_type(PTY_OPEN_MASTER);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                    return Some(reply);
                }
                
                session.master_fd = Some(session_idx as u32);
                reply.set_m_type(PTY_OPEN_MASTER);
                reply.set_u32(4, 0);
            }
        }
        
        PTY_OPEN_SLAVE => {
            // Open slave side
            let session_idx = msg.get_u32(4) as usize;
            
            if session_idx >= MAX_SESSIONS {
                reply.set_m_type(PTY_OPEN_SLAVE);
                reply.set_u32(4, Error::BadAddr.errno() as u32);
                return Some(reply);
            }
            
            unsafe {
                let session = &mut PTY_SESSIONS[session_idx];
                if session.state == PtyState::Free {
                    reply.set_m_type(PTY_OPEN_SLAVE);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                    return Some(reply);
                }
                
                session.slave_fd = Some(session_idx as u32);
                reply.set_m_type(PTY_OPEN_SLAVE);
                reply.set_u32(4, 0);
            }
        }
        
        PTY_HUP => {
            // Hang up - check if both ends are closed
            let session_idx = msg.get_u32(4) as usize;
            
            if session_idx >= MAX_SESSIONS {
                reply.set_m_type(PTY_HUP);
                reply.set_u32(4, 0);
                return Some(reply);
            }
            
            unsafe {
                let session = &mut PTY_SESSIONS[session_idx];
                let is_hup = session.master_fd.is_none() && session.slave_fd.is_none();
                reply.set_m_type(PTY_HUP);
                reply.set_u32(4, if is_hup { 1 } else { 0 });
            }
        }
        
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    
    Some(reply)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ptyfs: pseudo-terminal file system starting (endpoint {:?})", PTYFS_ENDPOINT);
    init();
    run_server(handle)
}
