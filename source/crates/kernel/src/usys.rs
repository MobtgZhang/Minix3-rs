//! User-mode system calls (ring 3 → ring 0).
//!
//! Entered through the DPL-3 `int 0x80` gate (`arch::usermode`): the CPU
//! switches to the process kernel stack (`TSS.rsp0`), the stub saves the
//! full register file and calls `user_syscall_dispatch(frame)`.
//!
//! Register frame layout (qword offsets from the frame pointer — must
//! match the stub in `arch/src/x86_64/usermode.rs`):
//! ```text
//!  0 r15   1 r14   2 r13   3 r12   4 rbp   5 rbx   6 r10   7 r9
//!  8 r8    9 rcx  10 rdx  11 rsi  12 rdi  13 rax
//! 14 rip  15 cs   16 rflags 17 rsp 18 ss     (CPU-pushed iret frame)
//! ```
//! Syscall ABI: nr = RAX, args = RDI RSI RDX RCX R8 R9, result in RAX.
//!
//! The handlers below are allowed to touch user pointers directly: the
//! faulting process's page table is the active CR3 while a syscall runs,
//! and `copy_from_user`-style access is guarded by the page-fault handler.


// This module deliberately performs raw user-pointer access inside
// `unsafe fn` handlers (edition-2021 implicit-unsafe bodies); the
// crate-wide deny would flag every volatile access here.
#![allow(unsafe_op_in_unsafe_fn)]

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::mm::pmap::{self};
use crate::mm::pmap::PteFlags;
use crate::proc::pcb::{Process, State, KSTACK_SIZE, free_kstack};
use crate::proc::schedule;
use crate::{exec, rootfs};

// ---------------------------------------------------------------------------
// Frame layout (x86 only)
// ---------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
const F_RAX: usize = 14;
#[cfg(target_arch = "x86_64")]
const F_RDI: usize = 13;
#[cfg(target_arch = "x86_64")]
const F_RSI: usize = 12;
#[cfg(target_arch = "x86_64")]
const F_RDX: usize = 11;
#[cfg(target_arch = "x86_64")]
const F_RCX: usize = 10;
#[cfg(target_arch = "x86_64")]
const F_R8: usize = 9;
#[cfg(target_arch = "x86_64")]
const F_R9: usize = 8;
/// Total frame qwords (15 register saves + 5 CPU-pushed iret qwords).
#[cfg(target_arch = "x86_64")]
const FRAME_QWORDS: usize = 20;

// ---------------------------------------------------------------------------
// Syscall numbers (Minix3-Rust user ABI)
// ---------------------------------------------------------------------------

pub mod nr {
    pub const EXIT: u64 = 1;
    pub const FORK: u64 = 2;
    pub const READ: u64 = 3;
    pub const WRITE: u64 = 4;
    pub const OPEN: u64 = 5;
    pub const CLOSE: u64 = 6;
    pub const EXECVE: u64 = 7;
    pub const GETPID: u64 = 8;
    pub const WAIT4: u64 = 9;
    pub const BRK: u64 = 10;
    pub const MKDIR: u64 = 11;
    pub const UNLINK: u64 = 12;
    pub const GETDENTS: u64 = 13;
    pub const CHDIR: u64 = 14;
    pub const GETCWD: u64 = 15;
    pub const YIELD: u64 = 16;
    pub const SLEEP: u64 = 17;
    pub const PSINFO: u64 = 18;
    pub const UPTIME: u64 = 19;
    pub const UNAME: u64 = 20;
    pub const STAT: u64 = 21;
    pub const RENAME: u64 = 22;
    pub const CHMOD: u64 = 23;
    pub const LINK: u64 = 24;
    pub const KILL: u64 = 25;
    pub const DUP2: u64 = 26;
    pub const GETUID: u64 = 27;
    pub const GETEUID: u64 = 28;
    pub const GETGID: u64 = 29;
    pub const GETEGID: u64 = 30;
    pub const SETUID: u64 = 31;
    pub const SETGID: u64 = 32;
    pub const CHOWN: u64 = 33;
    pub const CONSOLE_COLUMNS: u64 = 34;
}

/// open(2) flags (subset).
pub mod oflag {
    pub const RDONLY: u64 = 0;
    pub const WRONLY: u64 = 1;
    pub const RDWR: u64 = 2;
    pub const CREAT: u64 = 0o100;
    pub const TRUNC: u64 = 0o1000;
    pub const APPEND: u64 = 0o2000;
}

// errno
const ENOENT: i64 = 2;
const EBADF: i64 = 9;
const ECHILD: i64 = 10;
const ENOMEM: i64 = 12;
#[allow(dead_code)]
const EACCES: i64 = 13;
const EINVAL: i64 = 22;

// ---------------------------------------------------------------------------
// File descriptor table (per process slot)
// ---------------------------------------------------------------------------

const MAX_FDS: usize = 16;

#[derive(Copy, Clone, PartialEq)]
enum FdKind {
    Closed,
    ConsoleInput,
    ConsoleOutput,
    File,
    Dir,
}

#[derive(Copy, Clone)]
struct Fd {
    kind: FdKind,
    readable: bool,
    writable: bool,
    offset: u64,
    path: [u8; 64],
    path_len: u8,
}

impl Fd {
    const fn closed() -> Self {
        Self { kind: FdKind::Closed, readable: false, writable: false, offset: 0, path: [0; 64], path_len: 0 }
    }
    const fn console(kind: FdKind) -> Self {
        Self {
            kind,
            readable: matches!(kind, FdKind::ConsoleInput),
            writable: matches!(kind, FdKind::ConsoleOutput),
            ..Self::closed()
        }
    }
    fn path_str(&self) -> &str {
        match core::str::from_utf8(&self.path[..self.path_len as usize]) {
            Ok(s) => s,
            Err(_) => "",
        }
    }
}

static FDTABLE: spin::Mutex<[[Fd; MAX_FDS]; common::consts::NR_PROCS]> = spin::Mutex::new(
    [const { [Fd::closed(); MAX_FDS] }; common::consts::NR_PROCS],
);

/// Per-process working directory ("" = root).
static CWD: spin::Mutex<[Option<String>; common::consts::NR_PROCS]> =
    spin::Mutex::new([const { None }; common::consts::NR_PROCS]);

/// Per-process credentials.
#[derive(Copy, Clone)]
pub struct Cred {
    pub uid: u32,
    pub euid: u32,
    pub gid: u32,
    pub egid: u32,
}

static CRED: spin::Mutex<[Cred; common::consts::NR_PROCS]> =
    spin::Mutex::new([const {
        Cred { uid: 0, euid: 0, gid: 0, egid: 0 }
    }; common::consts::NR_PROCS]);

/// Credentials of `slot`.
pub fn cred_of(slot: usize) -> Cred {
    if slot >= common::consts::NR_PROCS {
        return Cred { uid: 0, euid: 0, gid: 0, egid: 0 };
    }
    CRED.lock()[slot]
}

/// Set credentials of `slot`. Returns false on invalid slot.
pub fn set_cred(slot: usize, uid: u32, euid: u32, gid: u32, egid: u32) -> bool {
    if slot >= common::consts::NR_PROCS {
        return false;
    }
    let mut c = CRED.lock();
    c[slot] = Cred { uid, euid, gid, egid };
    true
}

/// Per-process program break.
static BRK: spin::Mutex<[u64; common::consts::NR_PROCS]> =
    spin::Mutex::new([0; common::consts::NR_PROCS]);

/// Per-process program-break base (start of the brk region; demand-zero
/// page faults inside [base, brk) are satisfied by the fault handler).
static BRK_BASE: spin::Mutex<[u64; common::consts::NR_PROCS]> =
    spin::Mutex::new([0; common::consts::NR_PROCS]);

/// Current program break of `slot` (0 if none).
pub fn brk_of(slot: usize) -> u64 {
    if slot >= common::consts::NR_PROCS {
        return 0;
    }
    BRK.lock()[slot]
}

/// Base of the brk region of `slot` (0 if none).
pub fn brk_base_of(slot: usize) -> u64 {
    if slot >= common::consts::NR_PROCS {
        return 0;
    }
    BRK_BASE.lock()[slot]
}

pub fn mark_dead(table: &mut [Option<crate::proc::pcb::Process>], slot: usize, status: u32) -> bool {
    let Some(process) = &mut table[slot] else { return false };
    if process.state == State::Dead {
        return false;
    }
    process.state = State::Dead;
    process.ticks_used = status;
    let parent = process.parent_idx as usize;
    if let Some(Some(parent)) = table.get_mut(parent) {
        if parent.state == State::WaitChild {
            parent.state = State::Ready;
        }
    }
    let _ = CONSOLE_OWNER.compare_exchange(slot, 0, Ordering::Relaxed, Ordering::Relaxed);
    let _ = CONSOLE_WAITER.compare_exchange(slot, 0, Ordering::Relaxed, Ordering::Relaxed);
    true
}

/// Slot that owns the console input (0 = kernel console).
static CONSOLE_OWNER: AtomicUsize = AtomicUsize::new(0);
/// Slot waiting in read(0), or 0.
static CONSOLE_WAITER: AtomicUsize = AtomicUsize::new(0);
/// Keyboard input queue (characters).
static KB_QUEUE: spin::Mutex<heapless_u8::Queue64> = spin::Mutex::new(heapless_u8::Queue64::new());

mod heapless_u8 {
    /// Small lock-free-friendly ring buffer of u8 with a spin Mutex wrapper.
    pub struct Queue64 {
        buf: [u8; 64],
        head: usize,
        tail: usize,
        len: usize,
    }

    impl Queue64 {
        pub const fn new() -> Self {
            Self { buf: [0; 64], head: 0, tail: 0, len: 0 }
        }
        pub fn push(&mut self, b: u8) -> bool {
            if self.is_full() {
                return false;
            }
            self.buf[self.tail] = b;
            self.tail = (self.tail + 1) % 64;
            self.len += 1;
            true
        }
        pub fn is_full(&self) -> bool {
            self.len == self.buf.len()
        }
        pub fn pop(&mut self) -> Option<u8> {
            if self.len == 0 {
                return None;
            }
            let b = self.buf[self.head];
            self.head = (self.head + 1) % 64;
            self.len -= 1;
            Some(b)
        }
    }
}

/// Called from the IRQ1 hook when user mode owns the console. Queues the
/// raw character; the foreground shell performs echo and line editing
/// (backspace, tab completion), so control bytes never leak into command
/// lines and backspace can never erase past the prompt.
pub fn console_input(ch: u8) {
    // Never take the process-table lock here: IRQ context may nest on a
    // lock holder. Wake the waiter lazily via the pending flag.
    let _ = KB_QUEUE.lock().push(ch);
    CONSOLE_PENDING.store(true, Ordering::Relaxed);
}
/// Poll the UART without waiting on a queue held by interrupted code.
pub fn poll_serial_input() {
    if !console_user_mode() { return; }
    let Some(mut queue) = KB_QUEUE.try_lock() else { return; };
    while !queue.is_full() {
        match arch::current::serial::getc() {
            Some(ch) => {
                let _ = queue.push(if ch == b'\r' { b'\n' } else { ch });
                CONSOLE_PENDING.store(true, Ordering::Relaxed);
            }
            None => break,
        }
    }
}

static CONSOLE_PENDING: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// True when keyboard input is pending for a blocked console reader.
pub fn console_pending() -> bool {
    CONSOLE_PENDING.load(Ordering::Relaxed)
}

/// Called at the top of `schedule()`: if keyboard input arrived while the
/// waiter was blocked, make it runnable again.
pub fn wake_console_waiter() {
    if CONSOLE_PENDING.swap(false, Ordering::Relaxed) {
        let waiter = CONSOLE_WAITER.swap(0, Ordering::Relaxed);
        if waiter != 0 {
            let mut table = crate::proc::procs_lock();
            if let Some(p) = &mut table[waiter] {
                if p.state == State::ReceiveBlocked {
                    p.state = State::Ready;
                }
            }
        }
    }
}

/// True when a user process owns the console (kconsole must stay quiet).
pub fn console_user_mode() -> bool {
    CONSOLE_OWNER.load(Ordering::Relaxed) != 0
}

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

fn cwd_of(slot: usize) -> String {
    let cwd = CWD.lock();
    match &cwd[slot] {
        Some(s) => s.clone(),
        None => String::new(),
    }
}

/// Resolve `path` against the process cwd into an absolute, normalized path.
fn resolve(slot: usize, path: &str) -> String {
    if path.starts_with('/') {
        crate::rootfs::normalize_path(path)
    } else {
        let cwd = cwd_of(slot);
        let joined = if cwd.is_empty() {
            alloc::format!("/{}", path)
        } else {
            alloc::format!("{}/{}", cwd, path)
        };
        crate::rootfs::normalize_path(&joined)
    }
}

/// Copy a NUL-terminated string from user memory (max 256 bytes).
unsafe fn user_cstr(ptr: u64) -> Option<String> {
    if ptr == 0 {
        return None;
    }
    let mut buf = [0u8; 256];
    for (i, b) in buf.iter_mut().enumerate() {
        let c = unsafe { core::ptr::read_volatile((ptr as usize + i) as *const u8) };
        *b = c;
        if c == 0 {
            let len = i;
            return Some(String::from_utf8_lossy(&buf[..len]).into_owned());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

/// The int-0x80 entry point (resolved against the arch stub). x86 only.
#[cfg(target_arch = "x86_64")]
#[no_mangle]
pub extern "C" fn user_syscall_dispatch(frame: *const u64) {
    let nr = unsafe { *frame.add(F_RAX) };
    let a = |i: usize| -> u64 { unsafe { *frame.add(i) } };
    let arg1 = a(F_RDI);
    let arg2 = a(F_RSI);
    let arg3 = a(F_RDX);
    let arg4 = a(F_RCX);
    let arg5 = a(F_R8);
    let arg6 = a(F_R9);

    let ret = dispatch(nr, arg1, arg2, arg3, arg4, arg5, arg6, frame);
    unsafe {
        *(frame as *mut u64).add(F_RAX) = ret as u64;
    }
}

#[cfg(any(target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
#[no_mangle]
extern "C" fn portable_user_syscall(number: u64, args: *const u64, frame: *const u64) -> i64 {
    let [first, second, third] = unsafe { args.cast::<[u64; 3]>().read() };
    dispatch(number, first, second, third, 0, 0, 0, frame)
}

fn dispatch(
    nr: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    _a4: u64,
    _a5: u64,
    _a6: u64,
    frame: *const u64,
) -> i64 {
    let slot = schedule::current_idx();

    match nr {
        nr::EXIT => {
            do_exit(slot, a1 as i32);
        }
        nr::FORK => {
            return sys_fork(slot, frame);
        }
        nr::READ => unsafe { sys_read(slot, a1, a2, a3) },
        nr::WRITE => unsafe { sys_write(slot, a1, a2, a3) },
        nr::OPEN => sys_open(slot, a1, a2),
        nr::CLOSE => sys_close(slot, a1),
        nr::EXECVE => {
            return sys_execve(slot, a1, a2, a3);
        }
        nr::GETPID => slot as i64,
        nr::WAIT4 => return sys_wait4(slot, a2),
        nr::BRK => return sys_brk(slot, a1),
        nr::MKDIR => {
            let path = unsafe { user_cstr(a1) };
            match path {
                Some(p) => {
                    if rootfs::mkdir(&resolve(slot, &p)) {
                        0
                    } else {
                        -EACCES
                    }
                }
                None => -EINVAL,
            }
        }
        nr::UNLINK => {
            let path = unsafe { user_cstr(a1) };
            match path {
                Some(p) => {
                    if rootfs::unlink(&resolve(slot, &p)) {
                        0
                    } else {
                        -ENOENT
                    }
                }
                None => -EINVAL,
            }
        }
        nr::GETDENTS => unsafe { sys_getdents(slot, a1, a2, a3) },
        nr::CHDIR => {
            let path = unsafe { user_cstr(a1) };
            match path {
                Some(p) => {
                    let abs = resolve(slot, &p);
                    if rootfs::is_dir(&abs) {
                        let mut cwd = CWD.lock();
                        cwd[slot] = Some(abs);
                        0
                    } else {
                        -ENOENT
                    }
                }
                None => -EINVAL,
            }
        }
        nr::GETCWD => unsafe {
            let cwd = cwd_of(slot);
            // Absolute form with a leading '/': "" (root) -> "/", "EFI" ->
            // "/EFI". Userland treats the result as an absolute path when
            // building e.g. "dir/." for open(), so a bare relative form
            // would be re-resolved against the cwd a second time.
            let s: alloc::string::String = if cwd.is_empty() {
                "/".into()
            } else {
                alloc::format!("/{}", cwd)
            };
            let sb = s.as_bytes();
            let n = (a2 as usize).min(sb.len() + 1).min(256);
            if n == 0 {
                return -EINVAL;
            }
            let out = a1 as *mut u8;
            for (i, b) in sb.iter().take(n - 1).enumerate() {
                core::ptr::write_volatile(out.add(i), *b);
            }
            core::ptr::write_volatile(out.add(n - 1), 0);
            n as i64
        },
        nr::YIELD => {
            schedule::schedule();
            0
        }
        nr::SLEEP => {
            if a1 != 0 {
                let was_enabled = arch::disable_irqs();
                let target = crate::fault::ticks().saturating_add(a1.saturating_mul(100));
                if let Some(process) = &mut crate::proc::procs_lock()[slot] {
                    process.state = State::Sleeping(target);
                }
                schedule::schedule();
                arch::restore_irqs(was_enabled);
            }
            0
        }
        nr::PSINFO => unsafe { sys_psinfo(a1, a2) },
        nr::UPTIME => unsafe {
            let out = a1 as *mut u64;
            if out.is_null() {
                return -EINVAL;
            }
            core::ptr::write_volatile(out, crate::intr::tick_count());
            0
        },
        nr::UNAME => unsafe {
            let out = a1 as *mut u8;
            if out.is_null() {
                return -EINVAL;
            }
            let fields = ["Minix3-Rust", arch::name()];
            for (i, f) in fields.iter().enumerate() {
                for (j, b) in f.as_bytes().iter().chain(core::iter::once(&0)).enumerate() {
                    core::ptr::write_volatile(out.add(i * 64 + j), *b);
                }
            }
            0
        },
        nr::STAT => unsafe { sys_stat(slot, a1, a2) },
        nr::DUP2 => sys_dup2(slot, a1, a2),
        nr::CONSOLE_COLUMNS => {
            let fd = a1 as usize;
            if fd >= MAX_FDS || FDTABLE.lock()[slot][fd].kind != FdKind::ConsoleOutput {
                -EBADF
            } else {
                match (crate::fbcon::columns(), crate::gpu::columns()) {
                    (Some(fb), Some(gpu)) => fb.min(gpu) as i64,
                    (Some(cols), None) | (None, Some(cols)) => cols as i64,
                    (None, None) => 0,
                }
            }
        }
        nr::KILL => {
            // kill(slot): mark a user process Dead. Slots 0..=2 are the
            // idle task, the legacy system shell and uinit — refuse them.
            let target = a1 as usize;
            if target < 3 || target >= common::consts::NR_PROCS {
                -EINVAL
            } else {
                let mut table = crate::proc::procs_lock();
                if mark_dead(&mut table[..], target, 128 + 9) { 0 } else { -EINVAL }
            }
        }
        nr::RENAME => {
            let old = unsafe { user_cstr(a1) };
            let new = unsafe { user_cstr(a2) };
            match (old, new) {
                (Some(o), Some(n)) => {
                    if rootfs::rename(&resolve(slot, &o), &resolve(slot, &n)) {
                        0
                    } else {
                        -ENOENT
                    }
                }
                _ => -EINVAL,
            }
        }
        nr::CHMOD => {
            let path = unsafe { user_cstr(a1) };
            match path {
                Some(p) => {
                    if rootfs::chmod(&resolve(slot, &p), a2 as u32) {
                        0
                    } else {
                        -ENOENT
                    }
                }
                None => -EINVAL,
            }
        }
        nr::GETUID => cred_of(slot).uid as i64,
        nr::GETEUID => cred_of(slot).euid as i64,
        nr::GETGID => cred_of(slot).gid as i64,
        nr::GETEGID => cred_of(slot).egid as i64,
        nr::SETUID => {
            let c = cred_of(slot);
            if c.euid == 0 {
                set_cred(slot, a1 as u32, a1 as u32, c.gid, c.egid);
                0
            } else {
                -EACCES
            }
        }
        nr::SETGID => {
            let c = cred_of(slot);
            if c.euid == 0 {
                set_cred(slot, c.uid, c.euid, a1 as u32, a1 as u32);
                0
            } else {
                -EACCES
            }
        }
        nr::CHOWN => {
            let path = unsafe { user_cstr(a1) };
            let c = cred_of(slot);
            match path {
                Some(p) if c.euid == 0 => {
                    if rootfs::chown(&resolve(slot, &p), a2 as u32, a3 as u32) {
                        0
                    } else {
                        -ENOENT
                    }
                }
                Some(_) => -EACCES,
                None => -EINVAL,
            }
        }
        nr::LINK => {
            let old = unsafe { user_cstr(a1) };
            let new = unsafe { user_cstr(a2) };
            match (old, new) {
                (Some(o), Some(n)) => {
                    if rootfs::link(&resolve(slot, &o), &resolve(slot, &n)) {
                        0
                    } else {
                        -ENOENT
                    }
                }
                _ => -EINVAL,
            }
        }
        _ => {
            common::debug!("usys: unknown syscall nr={} slot={}", nr, slot);
            -1
        }
    }
}

// ---------------------------------------------------------------------------
// exit
// ---------------------------------------------------------------------------

/// Exit the calling process and switch away (never returns to the caller).
fn do_exit(slot: usize, status: i32) -> ! {
    common::info!("usys: slot {} exit({})", slot, status);
    {
        mark_dead(&mut crate::proc::procs_lock()[..], slot, status as u32);
    }
    // Switch away from this dead process. schedule_force() may return if
    // the scheduler picks the idle task and control somehow comes back;
    // in that case just park forever rather than panicking.
    schedule::schedule_force();
    loop {
        arch::idle();
    }
}

// ---------------------------------------------------------------------------
// fork
// ---------------------------------------------------------------------------

fn sys_fork(parent_slot: usize, frame: *const u64) -> i64 {
    common::info!("usys: sys_fork slot={}", parent_slot);
    let child_pt = pmap::fork_user_pt(parent_slot);
    if child_pt == 0 {
        return -ENOMEM;
    }

    let mut table = crate::proc::procs_lock();
    let child_slot = match (2..common::consts::NR_PROCS).find(|i| table[*i].is_none()) {
        Some(s) => s,
        None => return -ENOMEM,
    };

    // Copy only the fields needed from the parent. A full `Process` clone
    // would put ~17 KiB on the kernel stack; because each process's kernel
    // stack is itself only 16 KiB, that overflows into the neighbouring
    // process's stack and corrupts return addresses.
    let (parent_endpoint, parent_priority, parent_ruid, parent_euid, parent_pgid,
         parent_name, parent_name_len) = match table[parent_slot].as_ref() {
        Some(p) => (
            p.endpoint,
            p.priority,
            p.ruid,
            p.euid,
            p.pgid,
            p.name,
            p.name_len as usize,
        ),
        None => return -EINVAL,
    };

    let endpoint = common::Endpoint::new(
        (common::consts::SYSTEM_ENDPOINT as usize + 1 + child_slot) as u32,
    );

    // `Process` no longer carries an inline 16 KiB stack, so constructing it
    // in the table slot is cheap. Its kernel stack is allocated separately.
    table[child_slot] = Some(Process::new_user(
        child_slot,
        endpoint,
        parent_endpoint,
        &parent_name[..parent_name_len],
    ));
    if table[child_slot].as_ref().unwrap().kstack == 0 {
        table[child_slot] = None;
        return -ENOMEM;
    }
    {
        let child_ref = table[child_slot].as_mut().unwrap();
        child_ref.parent_idx = parent_slot as u16;
        child_ref.cr3 = child_pt;
        child_ref.state = State::Ready;
        child_ref.priority = parent_priority;
        child_ref.ruid = parent_ruid;
        child_ref.euid = parent_euid;
        child_ref.pgid = parent_pgid;
    }

    let child = table[child_slot].as_mut().unwrap();
    let top = (child.kstack as usize + KSTACK_SIZE) & !0xf;
    #[cfg(target_arch = "x86_64")]
    let child_frame = unsafe {
        let dst = (top - FRAME_QWORDS * 8) as *mut u64;
        core::ptr::copy_nonoverlapping(frame, dst, FRAME_QWORDS);
        dst.add(F_RAX).write(0);
        dst as u64
    };
    #[cfg(target_arch = "riscv64")]
    let child_frame = unsafe { arch::riscv64::usermode::fork_frame(top, frame) };
    #[cfg(target_arch = "aarch64")]
    let child_frame = unsafe { arch::aarch64::syscall::fork_frame(top, frame) };
    #[cfg(target_arch = "loongarch64")]
    let child_frame = unsafe { arch::loongarch64::usermode::fork_frame(top, frame) };
    arch::set_kernel_context(&mut child.context, arch::user_syscall_resume(), child_frame);
    drop(table);

    pmap::set_pt(child_slot, child_pt);

    // Inherit the fd table and cwd.
    {
        let mut fds = FDTABLE.lock();
        let row = fds[parent_slot];
        for fd in 0..MAX_FDS {
            fds[child_slot][fd] = row[fd];
        }
    }
    {
        let mut cwd = CWD.lock();
        cwd[child_slot] = cwd[parent_slot].clone();
    }
    {
        let mut brk = BRK.lock();
        brk[child_slot] = brk[parent_slot];
    }
    {
        let mut brk_base = BRK_BASE.lock();
        brk_base[child_slot] = brk_base[parent_slot];
    }

    common::info!(
        "usys: fork parent={} child={} pt={:#x}",
        parent_slot,
        child_slot,
        child_pt
    );
    child_slot as i64
}

// ---------------------------------------------------------------------------
// read / write / console
// ---------------------------------------------------------------------------

unsafe fn sys_read(slot: usize, fd: u64, buf: u64, len: u64) -> i64 {
    let fd = fd as usize;
    if fd >= MAX_FDS {
        return -EBADF;
    }
    let entry = FDTABLE.lock()[slot][fd];
    if !entry.readable {
        return -EBADF;
    }
    if len == 0 {
        return 0;
    }
    if buf == 0 {
        return -EINVAL;
    }
    match entry.kind {
        FdKind::ConsoleInput => {
            let out = buf as *mut u8;
            let mut n = 0usize;
            loop {
                let was_enabled = arch::disable_irqs();
                let mut queue = KB_QUEUE.lock();
                let next_char = queue.pop();
                if let Some(ch) = next_char {
                    drop(queue);
                    arch::restore_irqs(was_enabled);
                    unsafe { core::ptr::write_volatile(out.add(n), ch) };
                    n += 1;
                    if n >= len as usize {
                        break;
                    }
                    // Read one line at a time: stop at newline.
                    if ch == b'\n' {
                        break;
                    }
                    continue;
                }
                if n != 0 {
                    drop(queue);
                    arch::restore_irqs(was_enabled);
                    break;
                }
                if let Some(process) = &mut crate::proc::procs_lock()[slot] {
                    process.state = State::ReceiveBlocked;
                    CONSOLE_WAITER.store(slot, Ordering::Relaxed);
                }
                drop(queue);
                schedule::schedule();
                arch::restore_irqs(was_enabled);
            }
            n as i64
        }
        FdKind::File => {
            let path = entry.path_str().to_string();
            let out = core::slice::from_raw_parts_mut(buf as *mut u8, len as usize);
            let n = rootfs::read(&path, entry.offset, out);
            let mut fds = FDTABLE.lock();
            fds[slot][fd].offset += n as u64;
            n as i64
        }
        _ => -EBADF,
    }
}

unsafe fn sys_write(slot: usize, fd: u64, buf: u64, len: u64) -> i64 {
    let fd = fd as usize;
    if fd >= MAX_FDS {
        return -EBADF;
    }
    let entry = FDTABLE.lock()[slot][fd];
    if !entry.writable {
        return -EBADF;
    }
    if len == 0 {
        return 0;
    }
    if buf == 0 {
        return -EINVAL;
    }
    let src = core::slice::from_raw_parts(buf as *const u8, len as usize);
    match entry.kind {
        FdKind::ConsoleOutput => {
            for &byte in src {
                arch::current::console_putc(byte);
            }
            crate::fbcon::write_bytes(src);
            crate::gpu::write_bytes(src);
            len as i64
        }
        FdKind::File => {
            let path = entry.path_str().to_string();
            let n = rootfs::write(&path, entry.offset, src);
            let mut fds = FDTABLE.lock();
            fds[slot][fd].offset += n as u64;
            n as i64
        }
        _ => -EBADF,
    }
}

// ---------------------------------------------------------------------------
// open / close / getdents
// ---------------------------------------------------------------------------


fn sys_dup2(slot: usize, oldfd: u64, newfd: u64) -> i64 {
    let old = oldfd as usize;
    let new = newfd as usize;
    if old >= MAX_FDS || new >= MAX_FDS {
        return -EBADF;
    }
    if old == new {
        let fds = FDTABLE.lock();
        return if fds[slot][old].kind == FdKind::Closed { -EBADF } else { newfd as i64 };
    }
    let mut fds = FDTABLE.lock();
    let entry = fds[slot][old];
    if entry.kind == FdKind::Closed {
        return -EBADF;
    }
    fds[slot][new] = entry;
    newfd as i64
}

fn sys_open(slot: usize, path_ptr: u64, flags: u64) -> i64 {
    let path = match unsafe { user_cstr(path_ptr) } {
        Some(p) => p,
        None => return -EINVAL,
    };
    let abs = resolve(slot, &path);
    let (readable, writable) = match flags & 0x3 {
        oflag::RDONLY => (true, false),
        oflag::WRONLY => (false, true),
        oflag::RDWR => (true, true),
        _ => return -EINVAL,
    };

    // Does it exist?
    let is_dir = rootfs::is_dir(&abs);
    let mut exists = rootfs::lookup(&abs).is_some();
    let creat = flags & oflag::CREAT != 0;
    if !exists && !creat {
        return -ENOENT;
    }
    // Create an empty file when O_CREAT is requested and it doesn't exist.
    if !exists && creat && !is_dir && writable {
        let _ = rootfs::write(&abs, 0, b"");
        exists = rootfs::lookup(&abs).is_some();
    }
    // Truncate on open when requested.
    if exists && writable && !is_dir && (flags & oflag::TRUNC != 0) {
        let _ = rootfs::truncate(&abs, 0);
    }

    let append_off = if !is_dir && (flags & oflag::APPEND != 0) {
        rootfs::file_size(&abs).unwrap_or(0)
    } else {
        0
    };

    let mut fds = FDTABLE.lock();
    let fdnum = match (0..MAX_FDS).find(|f| fds[slot][*f].kind == FdKind::Closed) {
        Some(f) => f,
        None => return -EBADF,
    };

    let mut fd = Fd::closed();
    let mut pathbuf = [0u8; 64];
    let bytes = abs.as_bytes();
    let n = bytes.len().min(63);
    pathbuf[..n].copy_from_slice(&bytes[..n]);
    fd.path = pathbuf;
    fd.path_len = n as u8;
    fd.kind = if is_dir { FdKind::Dir } else { FdKind::File };
    fd.readable = readable && !is_dir;
    fd.writable = writable && !is_dir;
    fd.offset = append_off;
    fds[slot][fdnum] = fd;
    fdnum as i64
}

fn sys_close(slot: usize, fd: u64) -> i64 {
    let idx = fd as usize;
    if idx >= MAX_FDS {
        return -EBADF;
    }
    let mut fds = FDTABLE.lock();
    if fds[slot][idx].kind == FdKind::Closed {
        return -EBADF;
    }
    fds[slot][idx] = Fd::closed();
    0
}

/// Fixed 64-byte dirent: [u32 seq][u8 is_dir][u8 pad][name ≤ 58, NUL-padded].
unsafe fn sys_getdents(slot: usize, fd: u64, buf: u64, count: u64) -> i64 {
    let fd = fd as usize;
    if fd >= MAX_FDS {
        return -EBADF;
    }
    let entry = FDTABLE.lock()[slot][fd];
    match entry.kind {
        FdKind::Dir => {
            let path = entry.path_str().to_string();
            let mut listing: Vec<(String, bool, u64)> = Vec::new();
            rootfs::readdir(&path, &mut listing);
            let out = buf as *mut u8;
            let max = count as usize;
            let mut written = 0usize;
            let start = entry.offset as usize;
            for (i, (name, is_dir, _size)) in listing.iter().enumerate().skip(start) {
                if written + 64 > max {
                    break;
                }
                let rec = unsafe { out.add(written) };
                unsafe {
                    core::ptr::copy_nonoverlapping((i as u32).to_le_bytes().as_ptr(), rec, 4);
                    core::ptr::write_volatile(rec.add(4), *is_dir as u8);
                    core::ptr::write_volatile(rec.add(5), 0u8);
                }
                let nb = name.as_bytes();
                let n = nb.len().min(57);
                for j in 0..58 {
                    let b = if j < n { nb[j] } else { 0 };
                    unsafe { core::ptr::write_volatile(rec.add(6 + j), b); }
                }
                written += 64;
            }
            // Advance the dir offset.
            let newoff = start + written / 64;
            let mut fds = FDTABLE.lock();
            fds[slot][fd].offset = newoff as u64;
            (written / 64) as i64
        }
        _other => {
            common::warn!("getdents: fd {} not a dir (slot {})", fd, slot);
            -EBADF
        }
    }
}

/// stat(2) record layout (32 bytes, matches ulib::STAT_SIZE):
/// [u32 is_dir][u32 pad][u64 size][u64 mode][u64 pad]
unsafe fn sys_stat(slot: usize, path: u64, out: u64) -> i64 {
    let p = unsafe { user_cstr(path) };
    match p {
        Some(p) => match rootfs::stat(&resolve(slot, &p)) {
            Some(st) => {
                if out == 0 {
                    return -EINVAL;
                }
                let o = out as *mut u8;
                core::ptr::write_volatile(o as *mut u32, st.is_dir as u32);
                core::ptr::write_volatile(o.add(4) as *mut u32, st.uid);
                core::ptr::write_volatile(o.add(8) as *mut u32, st.gid);
                core::ptr::write_volatile(o.add(12) as *mut u32, 0u32);
                core::ptr::write_volatile(o.add(16) as *mut u64, st.size);
                core::ptr::write_volatile(o.add(24) as *mut u64, st.mode as u64);
                0
            }
            None => -ENOENT,
        },
        None => -EINVAL,
    }
}

// ---------------------------------------------------------------------------
// wait4
// ---------------------------------------------------------------------------

fn sys_wait4(slot: usize, _options: u64) -> i64 {
    loop {
        let was_enabled = arch::disable_irqs();
        let child = {
            let mut table = crate::proc::procs_lock();
            let mut has_child = false;
            let mut exited = None;
            for idx in 2..common::consts::NR_PROCS {
                if let Some(ref p) = table[idx] {
                    if p.parent_idx == slot as u16 {
                        has_child = true;
                        if p.state == State::Dead {
                            exited = Some((idx, p.ticks_used));
                            break;
                        }
                    }
                }
            }
            if !has_child {
                drop(table);
                arch::restore_irqs(was_enabled);
                return -ECHILD;
            }
            if exited.is_none() {
                table[slot].as_mut().unwrap().state = State::WaitChild;
            }
            exited
        };
        if let Some((idx, status)) = child {
            arch::restore_irqs(was_enabled);
            pmap::drop_user_pt(idx);
            if let Some(process) = crate::proc::procs_lock()[idx].take() {
                free_kstack(process.kstack);
            }
            FDTABLE.lock()[idx] = [Fd::closed(); MAX_FDS];
            CWD.lock()[idx] = None;
            return ((idx as i64) << 8) | (status as i64 & 0xFF);
        }
        schedule::schedule();
        arch::restore_irqs(was_enabled);
    }
}

// ---------------------------------------------------------------------------
// brk
// ---------------------------------------------------------------------------

fn sys_brk(slot: usize, addr: u64) -> i64 {
    const STACK_GUARD: u64 = 0x40_0000; // keep heap well away from the stack
    let mut brk = BRK.lock();
    let cur = brk[slot];
    if addr == 0 {
        return cur as i64;
    }
    // Refuse shrink, absurd growth and anything leaving the per-process
    // user VA range: a brk page past the range would collide with the
    // kernel identity mappings cloned into every user root.
    let user_top = crate::mm::pmap::user_va_range().1;
    if addr < cur || addr > cur + 0x4000_0000 || addr > user_top {
        return cur as i64; // refuse shrink / absurd growth
    }
    let pt = pmap::pt_of(slot);
    if pt == 0 {
        return cur as i64;
    }
    // Map any new pages lazily via demand-zero (record only); the fault
    // handler grows the brk region on demand. Align and commit.
    brk[slot] = (addr + 0xFFF) & !0xFFF;
    let _ = STACK_GUARD;
    brk[slot] as i64
}

// ---------------------------------------------------------------------------
// execve + ELF loading
// ---------------------------------------------------------------------------

fn sys_execve(slot: usize, path_ptr: u64, argv_ptr: u64, envp_ptr: u64) -> i64 {
    common::info!("KERN: sys_execve slot={} path_ptr={:#x} argv_ptr={:#x} envp_ptr={:#x}", slot, path_ptr, argv_ptr, envp_ptr);
    let path = match unsafe { user_cstr(path_ptr) } {
        Some(p) => p,
        None => return -EINVAL,
    };
    let abs = resolve(slot, &path);

    // Collect argv/envp strings from user memory.
    let mut argv: Vec<Vec<u8>> = Vec::new();
    unsafe {
        if argv_ptr != 0 {
            let mut i = 0usize;
            loop {
                let p = core::ptr::read_volatile((argv_ptr as usize + i * 8) as *const u64);
                if p == 0 {
                    break;
                }
                if let Some(s) = user_cstr(p) {
                    argv.push(s.into_bytes());
                }
                i += 1;
                if i > 64 {
                    break;
                }
            }
        }
        let _ = envp_ptr;
    }
    // Ensure argv[0] exists (some callers expect it).
    if argv.is_empty() {
        argv.push(abs.as_bytes().to_vec());
    }

    match exec_image(slot, &abs, &argv) {
        Ok(()) => {
            // Success: switch straight into the freshly seeded context
            // (user_trampoline). The execve call chain below is abandoned;
            // `exec_reenter` never returns.
            schedule::exec_reenter(slot);
        }
        Err(e) => {
            common::info!("usys: execve '{}' failed errno={}", abs, e);
            e
        }
    }
}

/// Load `path` (an ELF64 executable) into `slot`'s address space and seed
/// its kernel context for the first entry into ring 3.
pub fn exec_image(slot: usize, path: &str, argv: &[Vec<u8>]) -> Result<(), i64> {
    let mut data = Vec::new();
    if !rootfs::read_all(path, &mut data) {
        return Err(-ENOENT);
    }

    let ehdr = match exec::parse_elf_header(&data) {
        Some(h) => h,
        None => return Err(-8), // ENOEXEC
    };
    if let Err(e) = exec::validate_elf_header(&ehdr) {
        return Err(e.errno() as i64 * -1);
    }

    // Reject oversized argument stacks before allocating or replacing an address space.
    let argument_bytes = argv.iter().try_fold(0usize, |size, arg| size.checked_add(arg.len())?.checked_add(1))
        .ok_or(-7i64)?; // E2BIG
    if argv.len() > exec::MAX_ARGS || argument_bytes > exec::MAX_ARG_ENV_SIZE {
        return Err(-7);
    }

    // Fresh address space (kernel half + kernel identity entries copied).
    let pt = pmap::new_user_pt();
    if pt == 0 {
        return Err(-ENOMEM);
    }

    // Map each PT_LOAD segment.
    for i in 0..ehdr.phnum {
        let seg = match exec::parse_program_segment(&data, &ehdr, i) {
            Some(s) => s,
            None => continue,
        };
        if !seg.is_loadable() {
            continue;
        }
        let va_start = seg.aligned_start() as usize;
        let va_end = seg.aligned_end() as usize;

        // Allocate, fill and map every page of the segment. The logic is
        // architecture-neutral; `map_single_page` translates the generic
        // PteFlags into the hardware encoding (RISC-V PPN/flag layout vs
        // x86 descriptors).
        {
            let prot = seg.get_prot();
            let mut flags = PteFlags::from_prot(prot);
            flags.bits |= PteFlags::USER;
            let mut page = va_start;
            while page < va_end {
                let frame = match crate::mm::alloc_frame() {
                    Some(f) => f,
                    None => return Err(-ENOMEM),
                };
                unsafe {
                    core::ptr::write_bytes(frame as *mut u8, 0, 4096);
                    // Copy the file-backed portion of this page.
                    let page_file_start = seg.p_vaddr as usize;
                    let page_file_end = (seg.p_vaddr + seg.p_filesz) as usize;
                    let lo = page.max(page_file_start);
                    let hi = (page + 4096).min(page_file_end);
                    if hi > lo {
                        let src = &data[(seg.p_offset as usize) + (lo - page_file_start)
                            ..(seg.p_offset as usize) + (hi - page_file_start)];
                        core::ptr::copy_nonoverlapping(
                            src.as_ptr(),
                            (frame + (lo - page)) as *mut u8,
                            hi - lo,
                        );
                    }
                    if pmap::map_single_page(pt as usize, page, frame, flags).is_err() {
                        return Err(-ENOMEM);
                    }
                }
                page += 4096;
            }
        }
    }

    // Map the user stack (256 KiB) just below the stack top.
    const STACK_SIZE: usize = 0x4_0000;
    let stack_top = exec::USER_STACK_TOP as usize;
    let stack_bot = stack_top - STACK_SIZE;
    let mut sp = stack_top as u64;

    {
        let mut page = stack_bot;
        while page < stack_top {
            let frame = match crate::mm::alloc_frame() {
                Some(f) => f,
                None => return Err(-ENOMEM),
            };
            unsafe {
                core::ptr::write_bytes(frame as *mut u8, 0, 4096);
                let mut flags = PteFlags::new().with_present().with_writable();
                flags.bits |= PteFlags::USER;
                if pmap::map_single_page(pt as usize, page, frame, flags).is_err() {
                    return Err(-ENOMEM);
                }
            }
            page += 4096;
        }
    }

    // Commit part 1: install the new page table NOW. Everything below
    // writes through user virtual addresses (the argv strings and the
    // process-start stack), which are only reachable once the new PML4
    // is active. Kernel mappings are shared, so kernel memory stays valid.
    let old_pt = pmap::pt_of(slot);
    pmap::set_pt(slot, pt);
    arch::write_page_table_root(pt);

    // Copy argv strings and build the SysV process-start stack:
    //   [sp] = argc, [sp+8..] = argv pointers, NULL, envp NULL, [string data...]
    // Layout must be contiguous with no overlap: pointers come first, strings after.
    let argv_bytes: Vec<usize> = argv.iter().map(|a| a.len() + 1).collect();
    let total_str: usize = argv_bytes.iter().sum::<usize>();
    let ptrs_size = 8 * (1 + argv.len() + 2); // argc + argv ptrs + argv NULL + envp NULL
    let total = (ptrs_size + total_str + 15) & !15;
    sp = (sp - total as u64) & !0xF_u64;
    let argv_base = sp + 8;
    let str_data_base = sp + ptrs_size as u64;
    unsafe {
        // argc
        core::ptr::write_volatile(sp as *mut u64, argv.len() as u64);
        // argv pointers and string data
        let mut ptr_off = argv_base;
        let mut str_off = str_data_base;
        for arg in argv {
            core::ptr::write_volatile(ptr_off as *mut u64, str_off);
            ptr_off += 8;
            for b in arg.iter() {
                core::ptr::write_volatile(str_off as *mut u8, *b);
                str_off += 1;
            }
            core::ptr::write_volatile(str_off as *mut u8, 0);
            str_off += 1;
        }
        // argv NULL terminator and envp NULL
        core::ptr::write_volatile(ptr_off as *mut u64, 0);
        core::ptr::write_volatile((ptr_off + 8) as *mut u64, 0);
    }

    // Commit part 2: drop the old address space and seed the fresh
    // user-mode context.
    if old_pt != 0 {
        unsafe { pmap::drop_user_pt_tables(old_pt) };
    }

    {
        let mut table = crate::proc::procs_lock();
        if let Some(p) = &mut table[slot] {
            p.cr3 = pt;
            unsafe {
                let base = p.kstack as u64;
                if base == 0 {
                    return Err(-ENOMEM);
                }
                arch::seed_user_context(
                    &mut p.context,
                    base as *mut u8,
                    KSTACK_SIZE,
                    ehdr.entry,
                    sp,
                    argv.len() as u64,
                    argv_base,
                );
            }
            p.state = State::Ready;
            p.priv_level = 3;
        }
    }

    {
        let mut brk = BRK.lock();
        let mut brk_base = BRK_BASE.lock();
        let base = (exec::layout_brk(&data, &ehdr) + 0xFFF) & !0xFFF;
        brk_base[slot] = base;
        brk[slot] = base;
    }

    common::info!(
        "usys: exec slot={} path='{}' entry={:#x} sp={:#x} pt={:#x}",
        slot,
        path,
        ehdr.entry,
        sp,
        pt
    );
    Ok(())
}
// ---------------------------------------------------------------------------

/// Fixed 32-byte entry: pid u32, state u32, name[16], ticks u64.
unsafe fn sys_psinfo(buf: u64, max: u64) -> i64 {
    let table = crate::proc::procs_lock();
    let out = buf as *mut u8;
    let maxn = (max as usize / 32).min(common::consts::NR_PROCS);
    let mut n = 0usize;
    for slot in 0..maxn {
        if let Some(p) = &table[slot] {
            if arch::context_entry(&p.context) == 0 && arch::context_stack(&p.context) == 0 {
                continue; // never-seeded kernel shell
            }
            let rec = out.add(n * 32);
            core::ptr::write_volatile(rec as *mut u32, slot as u32);
            let state = match p.state {
                State::Running => 1u32,
                State::Ready => 2,
                State::ReceiveBlocked | State::WaitChild | State::Sleeping(_) => 3,
                State::SendBlocked => 4,
                State::Stopped => 5,
                State::Dead => 6,
            };
            core::ptr::write_volatile(rec.add(4) as *mut u32, state);
            let name_len = (p.name_len as usize).min(15);
            for j in 0..16 {
                let b = if j < name_len { p.name[j] } else { 0 };
                core::ptr::write_volatile(rec.add(8 + j), b);
            }
            core::ptr::write_volatile(rec.add(24) as *mut u64, p.ticks_used as u64);
            n += 1;
        }
    }
    n as i64
}

// ---------------------------------------------------------------------------
// First user process
// ---------------------------------------------------------------------------

/// Spawn `/sbin/uinit` as the first ring-3 process. Returns the slot.
pub fn spawn_init() -> Option<usize> {
    const INIT_SLOT: usize = 2;
    let endpoint =
        common::Endpoint::new((common::consts::SYSTEM_ENDPOINT as usize + 1 + INIT_SLOT) as u32);
    let mut p = Process::new_user(INIT_SLOT, endpoint, endpoint, b"uinit");
    p.parent_idx = 0;
    {
        let mut table = crate::proc::procs_lock();
        if table[INIT_SLOT].is_some() {
            return None;
        }
        table[INIT_SLOT] = Some(p);
    }

    // Give init a default working directory so that getcwd() and relative
    // path resolution work for init and every process it forks.
    {
        let mut cwd = CWD.lock();
        cwd[INIT_SLOT] = Some(String::new());
    }

    let argv: Vec<Vec<u8>> = vec![b"/sbin/uinit".to_vec()];
    match exec_image(INIT_SLOT, "/sbin/uinit", &argv) {
        Ok(()) => {
            CONSOLE_OWNER.store(INIT_SLOT, Ordering::Relaxed);
            init_console_fds(INIT_SLOT);
            common::info!("usys: init spawned in slot {}", INIT_SLOT);
            Some(INIT_SLOT)
        }
        Err(e) => {
            common::warn!("usys: failed to spawn init (errno {})", e);
            let mut table = crate::proc::procs_lock();
            table[INIT_SLOT] = None;
            None
        }
    }
}

/// Give a fresh process the standard fd 0/1/2 console entries.
pub fn init_console_fds(slot: usize) {
    let mut fds = FDTABLE.lock();
    fds[slot][0] = Fd::console(FdKind::ConsoleInput);
    fds[slot][1] = Fd::console(FdKind::ConsoleOutput);
    fds[slot][2] = Fd::console(FdKind::ConsoleOutput);
}
