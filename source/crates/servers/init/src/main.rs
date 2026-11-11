//! Init server (the first user-mode process; module number 12).
//!
//! This implements the real rc-runner: it opens `/etc/rc` via VFS, parses
//! each line, forks a child via PM_FORK, and execs the binary via PM_EXEC.
//! It also waits for children with PM_WAIT4 and respawns getty on tty0
//! when a child exits.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

/// Well-known endpoints.
const PM: Endpoint = Endpoint::new(0x12);
const VFS: Endpoint = Endpoint::new(0x14);

/// Open flags (O_RDONLY = 0).
const O_RDONLY: u32 = 0;
/// Open flags (O_RDWR).
const O_RDWR: u32 = 2;

/// Maximum line length in /etc/rc.
const RC_LINE_MAX: usize = 256;

/// Path to the rc script.
const RC_PATH: &str = "/etc/rc";

/// Maximum number of tracked child processes.
const MAX_CHILDREN: usize = 32;

/// Tracked child entry.
struct Child {
    pid: u32,
    exited: bool,
}

static mut CHILDREN: [Child; MAX_CHILDREN] = {
    const E: Child = Child { pid: 0, exited: false };
    [E; MAX_CHILDREN]
};

/// Add a child to the tracked list.
fn add_child(pid: u32) {
    unsafe {
        for c in CHILDREN.iter_mut() {
            if c.pid == 0 {
                c.pid = pid;
                c.exited = false;
                return;
            }
        }
    }
}

/// Mark a child as exited by PID.
fn mark_child_exited(pid: u32) {
    unsafe {
        for c in CHILDREN.iter_mut() {
            if c.pid == pid {
                c.exited = true;
                c.pid = 0;
                return;
            }
        }
    }
}

/// Check if any child has exited; if so, mark it and return true.
fn has_exited_child() -> bool {
    unsafe {
        for c in CHILDREN.iter() {
            if c.exited {
                return true;
            }
        }
    }
    false
}

/// Open a file via VFS and return the file descriptor.
fn vfs_open(path: &str, flags: u32) -> Option<u32> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_OPEN);
    // Pack the path (null-terminated) into the message starting at offset 16.
    let mut buf = [0u8; 48];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(48, flags); // O_RDONLY
    msg.set_u32(52, 0o755); // mode: rwxr-xr-x

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    let result = msg.get_u32(4);
    if result >= 0x8000_0000 {
        return None; // error
    }
    Some(result)
}

/// Read from a VFS fd into a buffer. Returns bytes read.
fn vfs_read(fd: u32, buf: &mut [u8]) -> Option<usize> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_READ);
    msg.set_u32(4, fd);
    // buf address (placeholder – in real kernel this would be a physical addr)
    // We use a simpler protocol: read up to 256 bytes and return inline.
    let count = buf.len().min(256) as u32;
    msg.set_u32(8, count);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    let result = msg.get_u32(4) as i32;
    if result < 0 {
        return None;
    }
    // In the scaffold VFS, read returns 0. Real impl would copy data.
    let n = result as usize;
    if n > 0 {
        msg.read_bytes(8, &mut buf[..n]);
    }
    Some(n)
}

/// Close a VFS fd.
fn vfs_close(fd: u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_CLOSE);
    msg.set_u32(4, fd);
    let _ = libsys::ipc::sendrec(VFS, &mut msg);
}

/// Fork via PM_FORK. Returns (error, child_pid) where child_pid=0 on error.
fn pm_fork() -> (i32, u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_FORK);
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return (Error::Io.errno(), 0);
    }
    let err = msg.get_u32(4) as i32;
    let child_ep = msg.get_u32(8);
    (err, child_ep)
}

/// Exec a binary via PM_EXEC. Takes a null-terminated path and optional args.
fn pm_exec(path: &str, _args: &[&str]) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_EXEC);
    msg.set_u32(4, 0); // stack pointer
    msg.set_u32(8, 0); // stack size
    msg.set_u32(12, 0); // arg count

    // Pack path into message at offset 16.
    let mut buf = [0u8; 48];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);

    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return Error::Io.errno();
    }
    msg.get_u32(4) as i32
}

/// Wait for any child with PM_WAIT4. Returns (pid, status).
fn pm_wait4() -> (u32, u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_WAIT4);
    msg.set_u32(4, 0);   // pid = 0 (wait any)
    msg.set_u32(8, 0);   // options = 0
    // rusage at offset 12 (skip for now)
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return (0, 0);
    }
    let w_pid = msg.get_u32(12);
    let w_status = msg.get_u32(8);
    (w_pid, w_status)
}

/// Spawn a getty on the given tty name.
fn spawn_getty(tty_name: &str) {
    // /sbin/getty takes the tty device as argument.
    // Path is null-terminated for the PM_EXEC message format.
    let _ = pm_exec("/sbin/getty", &[]);
}

/// Execute a single rc script line: fork, then exec the binary.
fn exec_rc_line(line: &str) {
    // Find the first whitespace-separated word (the executable path).
    let path_bytes = line.as_bytes();
    let mut i = 0;
    while i < path_bytes.len()
        && path_bytes[i] != b' '
        && path_bytes[i] != b'\t'
        && path_bytes[i] != b'\r'
    {
        i += 1;
    }
    if i == 0 {
        return;
    }
    let path = core::str::from_utf8(&path_bytes[..i]).unwrap_or("/bin/sh");

    let (err, child_ep) = pm_fork();
    if err != 0 {
        info!("init: fork failed for {} (err={})", path, err);
        return;
    }

    if child_ep != 0 {
        // Parent: track the child.
        add_child(child_ep);
        info!("init: spawned {} -> ep={}", path, child_ep);
    } else {
        // Child: exec the binary.
        let exec_err = pm_exec(path, &[]);
        // If exec returns (shouldn't happen in normal fork+exec), exit.
        info!("init: exec {} returned {} (child)", path, exec_err);
        loop {
            #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
        }
    }
}

/// Parse and run /etc/rc line by line.
fn run_rc_script() {
    let fd = match vfs_open(RC_PATH, O_RDONLY) {
        Some(fd) => fd,
        None => {
            info!("init: could not open {}", RC_PATH);
            return;
        }
    };
    info!("init: opened {} fd={}", RC_PATH, fd);

    let mut line_buf = [0u8; RC_LINE_MAX];
    let mut line_start = 0;

    loop {
        let n = vfs_read(fd, &mut line_buf).unwrap_or(0);
        if n == 0 {
            break;
        }

        for i in 0..n {
            if line_buf[i] == b'\n' {
                let line_bytes = &line_buf[line_start..i];
                line_start = i + 1;

                // Skip empty lines and comment lines.
                if line_bytes.is_empty() || line_bytes[0] == b'#' {
                    continue;
                }

                // Trim trailing carriage return (for '\r\n' lines).
                let end = line_bytes.iter().rposition(|&b| b != b'\r').unwrap_or(0) + 1;
                if let Ok(line_str) = core::str::from_utf8(&line_bytes[..end]) {
                    let trimmed = line_str.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('#') {
                        exec_rc_line(trimmed);
                    }
                }
            }
        }
    }

    vfs_close(fd);
    info!("init: rc script done");
}

/// Handle a child exit: mark it and spawn a new getty on tty0.
fn handle_child_exit() {
    unsafe {
        for c in CHILDREN.iter_mut() {
            if c.exited {
                let pid = c.pid;
                c.pid = 0;
                c.exited = false;
                info!("init: child ep={} exited, respawning getty on tty0", pid);
                spawn_getty("tty0");
                break;
            }
        }
    }
}

/// SIGCHLD-equivalent: try to reap children via PM_WAIT4 and handle exits.
fn reap_children() {
    loop {
        let (w_pid, _w_status) = pm_wait4();
        if w_pid == 0 {
            // No more children to reap.
            break;
        }
        mark_child_exited(w_pid);
        info!("init: reaped child ep={}", w_pid);
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();

    match call {
        0x0001 => {
            // Boot sequence requested: run /etc/rc.
            info!("init: boot sequence requested, running rc script");
            run_rc_script();

            // Wait for children and handle exits.
            // In a real system this would be event-driven, but we do a
            // simple loop here: wait for any child, respawn getty, continue.
            loop {
                let (w_pid, _status) = pm_wait4();
                if w_pid != 0 {
                    mark_child_exited(w_pid);
                    info!("init: child ep={} exited", w_pid);
                    // When a child exits (likely a getty/login session),
                    // respawn a new getty on tty0.
                    spawn_getty("tty0");
                }
            }
        }
        0x0002 => {
            // Shutdown.
            info!("init: shutdown requested");
            reply.set_m_type(0);
            Some(reply)
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
            Some(reply)
        }
    }
}
