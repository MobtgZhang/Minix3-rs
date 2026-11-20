//! IPC-based init server prototype. The running system currently boots uinit.
//!
//! The rc runner opens `/etc/rc` via VFS, parses
//! each line, forks a child via PM_FORK, and execs the binary via PM_EXEC.
//! It also waits for children with PM_WAIT4 and respawns getty
//! when a child exits.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    idle()
}

fn idle() -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

use common::consts::{MSG_SIZE, NOTIFY_MESSAGE};
use common::error::Error;
use common::info;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use servers_common::run_server;

/// Well-known endpoints.
const PM: Endpoint = Endpoint::new(0x12);
const VFS: Endpoint = Endpoint::new(0x14);

/// Open flags (O_RDONLY = 0).
const O_RDONLY: u32 = 0;

/// Maximum line length in /etc/rc.
const RC_LINE_MAX: usize = 256;

/// Path to the rc script.
const RC_PATH: &str = "/etc/rc";

/// Maximum number of tracked child processes.
const MAX_CHILDREN: usize = 32;

/// Tracked child entry.
#[derive(Clone, Copy)]
struct Child {
    pid: u32,
    getty: bool,
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut children = [None; MAX_CHILDREN];
    run_server(|msg| handle(&mut children, msg))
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
    // The prototype expects inline data in the response.
    const DATA_OFFSET: usize = 8;
    let count = buf.len().min(MSG_SIZE - 4 - DATA_OFFSET);
    msg.set_u32(8, count as u32);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    let result = msg.get_u32(4) as i32;
    if result < 0 || result as usize > count {
        return None;
    }
    // In the scaffold VFS, read returns 0. Real impl would copy data.
    let n = result as usize;
    if n > 0 {
        msg.read_bytes(DATA_OFFSET, &mut buf[..n]);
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
    let child_pid = msg.get_u32(8);
    (err, child_pid)
}

/// Exec a binary via PM_EXEC. Takes a null-terminated path and optional args.
fn pm_exec(path: &str) -> i32 {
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
    msg.write_bytes(16, &buf[..44]);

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
    msg.set_u32(8, 1);   // WNOHANG
    if libsys::ipc::sendrec(PM, &mut msg).is_err() || msg.get_u32(4) != 0 {
        return (0, 0);
    }
    let w_pid = msg.get_u32(12);
    let w_status = msg.get_u32(8);
    (w_pid, w_status)
}

/// Execute a single rc script line: fork, then exec the binary.
fn exec_rc_line(children: &mut [Option<Child>], bytes: &[u8]) {
    let Ok(line) = core::str::from_utf8(bytes) else {
        return;
    };
    let Some(path) = line.split_ascii_whitespace().next() else {
        return;
    };
    if path.starts_with('#') {
        return;
    }
    let getty = matches!(path, "/bin/getty" | "/sbin/getty" | "/sbin/ugetty");
    spawn(children, if getty { "/sbin/ugetty" } else { path }, getty);
}

fn spawn(children: &mut [Option<Child>], path: &str, getty: bool) {
    let Some(slot) = children.iter_mut().find(|slot| slot.is_none()) else {
        info!("init: child table full, cannot spawn {}", path);
        return;
    };
    let (err, child_pid) = pm_fork();
    if err != 0 {
        info!("init: fork failed for {} (err={})", path, err);
        return;
    }

    if child_pid != 0 {
        // Parent: track the child.
        *slot = Some(Child { pid: child_pid, getty });
        info!("init: spawned {} -> pid={}", path, child_pid);
    } else {
        // Child: exec the binary.
        let exec_err = pm_exec(path);
        // If exec returns (shouldn't happen in normal fork+exec), exit.
        info!("init: exec {} returned {} (child)", path, exec_err);
        idle()
    }
}

/// Parse and run /etc/rc line by line.
fn run_rc_script(children: &mut [Option<Child>]) {
    let fd = match vfs_open(RC_PATH, O_RDONLY) {
        Some(fd) => fd,
        None => {
            info!("init: could not open {}", RC_PATH);
            return;
        }
    };
    info!("init: opened {} fd={}", RC_PATH, fd);

    let mut line_buf = [0u8; RC_LINE_MAX];
    let mut chunk = [0u8; RC_LINE_MAX];
    let mut line_len = 0;
    let mut truncated = false;

    loop {
        let Some(n) = vfs_read(fd, &mut chunk) else {
            info!("init: could not read {}", RC_PATH);
            break;
        };
        if n == 0 {
            if !truncated {
                exec_rc_line(children, &line_buf[..line_len]);
            }
            break;
        }

        for &byte in &chunk[..n] {
            if byte == b'\n' {
                if !truncated {
                    exec_rc_line(children, &line_buf[..line_len]);
                }
                line_len = 0;
                truncated = false;
            } else if line_len < line_buf.len() {
                line_buf[line_len] = byte;
                line_len += 1;
            } else {
                truncated = true;
            }
        }
    }

    vfs_close(fd);
    info!("init: rc script done");
}

/// SIGCHLD-equivalent: try to reap children via PM_WAIT4 and handle exits.
fn reap_children(children: &mut [Option<Child>]) {
    for _ in 0..children.len() {
        let (w_pid, _w_status) = pm_wait4();
        if w_pid == 0 {
            // No more children to reap.
            break;
        }
        info!("init: reaped child pid={}", w_pid);
        if let Some(slot) = children.iter_mut().find(|slot| slot.is_some_and(|c| c.pid == w_pid)) {
            if slot.take().is_some_and(|child| child.getty) {
                spawn(children, "/sbin/ugetty", true);
            }
        }
    }
}

fn handle(children: &mut [Option<Child>], msg: &RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();

    match call {
        0x0001 => {
            // Boot sequence requested: run /etc/rc.
            info!("init: boot sequence requested, running rc script");
            run_rc_script(children);
            reap_children(children);
            Some(reply)
        }
        NOTIFY_MESSAGE => {
            if msg.get_u32(0) == PM.0 {
                reap_children(children);
            }
            None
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
