//! ulib – the Minix3-Rust user-mode support library.
//!
//! Every ring-3 program links this crate. It provides:
//!
//! * the `_start` entry point (reads argc/argv per the SysV convention the
//!   kernel builds on the user stack) and the `main` glue,
//! * the `int 0x80` syscall wrappers (nr in RAX, args RDI RSI RDX RCX R8
//!   R9, result in RAX — matches `kernel::usys`),
//! * a bump allocator backed by `brk(2)` (the kernel satisfies faults in
//!   the brk region with demand-zero pages),
//! * a panic handler and tiny `printf`-style output helpers.
//!
//! A user program defines `#[no_mangle] pub extern "C" fn main(argc:
//! usize, argv: *const *const u8) -> i32` and everything else comes from
//! here.

#![no_std]
#![allow(unsafe_op_in_unsafe_fn)]

use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicUsize, Ordering};

extern crate alloc;

// ---------------------------------------------------------------------------
// Syscall numbers (must match kernel::usys::nr)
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

pub mod oflag {
    pub const RDONLY: u64 = 0;
    pub const WRONLY: u64 = 1;
    pub const RDWR: u64 = 2;
    pub const CREAT: u64 = 0o100;
    pub const TRUNC: u64 = 0o1000;
    pub const APPEND: u64 = 0o2000;
}

// ---------------------------------------------------------------------------
// Raw syscall stub
// ---------------------------------------------------------------------------

#[inline]
pub unsafe fn syscall6(nr: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> i64 {
    #[cfg(target_arch = "x86_64")]
    {
        let ret: i64;
        unsafe {
            core::arch::asm!(
                "int 0x80",
                inlateout("rax") nr => ret,
                in("rdi") a1,
                in("rsi") a2,
                in("rdx") a3,
                in("rcx") a4,
                in("r8") a5,
                in("r9") a6,
                options(nostack)
            );
        }
        ret
    }
    #[cfg(target_arch = "x86")]
    {
        let ret: u32;
        unsafe {
            core::arch::asm!(
                "int 0x80",
                inlateout("eax") nr as u32 => ret,
                in("ebx") a1 as u32,
                in("ecx") a2 as u32,
                in("edx") a3 as u32,
                in("esi") a4 as u32,
                in("edi") a5 as u32,
                options(nostack)
            );
        }
        ret as i64
    }
    #[cfg(target_arch = "aarch64")]
    {
        let ret: i64;
        unsafe {
            core::arch::asm!(
                "svc #0",
                in("x8") nr,
                inlateout("x0") a1 => ret,
                in("x1") a2,
                in("x2") a3,
                in("x3") a4,
                in("x4") a5,
                in("x5") a6,
                options(nostack)
            );
        }
        ret
    }
    #[cfg(target_arch = "riscv64")]
    {
        let ret: i64;
        unsafe {
            core::arch::asm!(
                "ecall",
                in("a7") nr,
                inlateout("a0") a1 => ret,
                in("a1") a2,
                in("a2") a3,
                in("a3") a4,
                in("a4") a5,
                in("a5") a6,
                options(nostack)
            );
        }
        ret
    }
    #[cfg(target_arch = "loongarch64")]
    {
        let ret: i64;
        unsafe {
            core::arch::asm!(
                "syscall 0",
                in("$a7") nr,
                inlateout("$a0") a1 => ret,
                in("$a1") a2,
                in("$a2") a3,
                in("$a3") a4,
                in("$a4") a5,
                in("$a5") a6,
                options(nostack)
            );
        }
        ret
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64"
    )))]
    {
        let _ = (nr, a1, a2, a3, a4, a5, a6);
        -1
    }
}

#[inline]
pub unsafe fn syscall(nr: u64, a1: u64, a2: u64, a3: u64) -> i64 {
    unsafe { syscall6(nr, a1, a2, a3, 0, 0, 0) }
}

// ---------------------------------------------------------------------------
// libc-style wrappers
// ---------------------------------------------------------------------------

/// Architecture-specific "never return" loop used if the kernel's exit
/// syscall unexpectedly returns.
pub fn halt_forever() -> ! {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(target_arch = "aarch64")]
    loop {
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(target_arch = "riscv64")]
    loop {
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(target_arch = "loongarch64")]
    loop {
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64"
    )))]
    loop {}
}

pub fn exit(status: i32) -> ! {
    unsafe { syscall(nr::EXIT, status as u64, 0, 0) };
    halt_forever()
}

pub fn read(fd: i32, buf: &mut [u8]) -> isize {
    unsafe { syscall(nr::READ, fd as u64, buf.as_mut_ptr() as u64, buf.len() as u64) as isize }
}

pub fn write(fd: i32, buf: &[u8]) -> isize {
    unsafe { syscall(nr::WRITE, fd as u64, buf.as_ptr() as u64, buf.len() as u64) as isize }
}

pub fn console_columns(fd: i32) -> Option<usize> {
    let columns = unsafe { syscall6(nr::CONSOLE_COLUMNS, fd as u64, 0, 0, 0, 0, 0) };
    (columns > 0).then_some(columns as usize)
}

pub fn open(path: &str, flags: u64) -> i32 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    unsafe { syscall(nr::OPEN, cpath.as_ptr() as u64, flags, 0) as i32 }
}

pub fn close(fd: i32) -> i32 {
    unsafe { syscall(nr::CLOSE, fd as u64, 0, 0) as i32 }
}

/// dup2(2): duplicate oldfd onto newfd.
pub fn dup2(oldfd: i32, newfd: i32) -> i32 {
    unsafe { syscall(nr::DUP2, oldfd as u64, newfd as u64, 0) as i32 }
}

/// Whether a path exists (openable).
pub fn file_exists(path: &str) -> bool {
    let fd = open(path, oflag::RDONLY);
    if fd >= 0 {
        close(fd);
        true
    } else {
        false
    }
}

/// fork(2): return 0 in the child, the child pid in the parent.
pub fn fork() -> i64 {
    unsafe { syscall6(nr::FORK, 0, 0, 0, 0, 0, 0) }
}

pub fn execve(path: &str, argv: &[*const u8]) -> i64 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);

    // argv: array of pointers, NUL-terminated (envp = NULL right after).
    let mut ptrs: alloc::vec::Vec<usize> = argv.iter().map(|p| *p as usize).collect();
    ptrs.push(0); // argv NULL
    ptrs.push(0); // envp NULL
    unsafe {
        syscall6(
            nr::EXECVE,
            cpath.as_ptr() as u64,
            ptrs.as_ptr() as u64,
            0,
            0,
            0,
            0,
        )
    }
}

pub fn getpid() -> i64 {
    unsafe { syscall(nr::GETPID, 0, 0, 0) }
}

/// wait4(2): blocks until a child exits. Returns (pid << 8) | status.
pub fn wait() -> i64 {
    unsafe { syscall6(nr::WAIT4, 0, 0, 0, 0, 0, 0) }
}

pub fn wait_status(r: i64) -> (i64, i32) {
    (r >> 8, (r & 0xFF) as i32)
}

/// brk(2): returns the new break on success.
pub fn brk(addr: u64) -> u64 {
    let r = unsafe { syscall(nr::BRK, addr, 0, 0) };
    #[cfg(target_arch = "loongarch64")]
    {
        // LoongArch64 user programs live in VSEG15 (0xFFFF_8000_...), so a
        // valid break value is "negative" when the raw i64 syscall result
        // is sign-checked. The kernel's sys_brk never returns an errno
        // (it replies with the current break on refusal), so every result
        // is a valid VA and must be reinterpreted as unsigned.
        r as u64
    }
    #[cfg(not(target_arch = "loongarch64"))]
    {
        if r < 0 {
            0
        } else {
            r as u64
        }
    }
}

pub fn mkdir(path: &str) -> i32 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    unsafe { syscall(nr::MKDIR, cpath.as_ptr() as u64, 0, 0) as i32 }
}

pub fn unlink(path: &str) -> i32 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    unsafe { syscall(nr::UNLINK, cpath.as_ptr() as u64, 0, 0) as i32 }
}

pub fn chdir(path: &str) -> i32 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    unsafe { syscall(nr::CHDIR, cpath.as_ptr() as u64, 0, 0) as i32 }
}

/// getcwd(2): returns the absolute cwd with a leading '/' ("/" = root).
pub fn getcwd() -> alloc::string::String {
    let mut buf = [0u8; 256];
    let n = unsafe { syscall(nr::GETCWD, buf.as_mut_ptr() as u64, 256, 0) };
    if n <= 0 {
        return alloc::string::String::from("/");
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(255);
    alloc::string::String::from_utf8_lossy(&buf[..end]).into_owned()
}

pub fn yield_now() {
    unsafe { syscall(nr::YIELD, 0, 0, 0) };
}

/// sleep(3): seconds (the kernel converts to 100 Hz ticks).
pub fn sleep(seconds: u64) {
    unsafe { syscall(nr::SLEEP, seconds, 0, 0) };
}

/// psinfo(2) record: pid u32, state u32, name[16], ticks u64 (32 bytes).
pub const PSINFO_REC: usize = 32;

pub fn psinfo(buf: &mut [u8]) -> usize {
    let n = unsafe { syscall(nr::PSINFO, buf.as_mut_ptr() as u64, buf.len() as u64, 0) };
    n.max(0) as usize
}

pub fn uptime() -> u64 {
    let mut t: u64 = 0;
    unsafe { syscall(nr::UPTIME, &mut t as *mut u64 as u64, 0, 0) };
    t
}

/// uname(2): 2×64-byte fixed fields (sysname, machine).
pub fn uname() -> (alloc::string::String, alloc::string::String) {
    let mut buf = [0u8; 128];
    unsafe { syscall(nr::UNAME, buf.as_mut_ptr() as u64, 0, 0) };
    let f = |i: usize| -> alloc::string::String {
        let sl = &buf[i * 64..(i + 1) * 64];
        let end = sl.iter().position(|b| *b == 0).unwrap_or(64);
        alloc::string::String::from_utf8_lossy(&sl[..end]).into_owned()
    };
    (f(0), f(1))
}

/// One getdents(2) record: [u32 seq][u8 is_dir][u8 pad][name ≤ 58 NUL-padded].
pub const DIRENT_SIZE: usize = 64;

pub fn getdents(fd: i32, buf: &mut [u8], count: usize) -> usize {
    let ret = unsafe {
        syscall(
            nr::GETDENTS,
            fd as u64,
            buf.as_mut_ptr() as u64,
            count.min(buf.len()) as u64,
        )
    };
    if ret < 0 { 0 } else { ret as usize }
}

/// Parse one dirent record out of a getdents buffer.
pub fn dirent_name(rec: &[u8]) -> (bool, alloc::string::String) {
    let is_dir = rec[4] != 0;
    let name_bytes = &rec[6..64];
    let end = name_bytes.iter().position(|b| *b == 0).unwrap_or(58);
    (is_dir, alloc::string::String::from_utf8_lossy(&name_bytes[..end]).into_owned())
}

/// stat(2) record: 32 bytes, see kernel `sys_stat`.
pub const STAT_SIZE: usize = 32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StatInfo {
    pub is_dir: bool,
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

/// stat(2): file metadata. Returns None when the path is missing.
pub fn stat(path: &str) -> Option<StatInfo> {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    let mut buf = [0u8; STAT_SIZE];
    let r = unsafe { syscall(nr::STAT, cpath.as_ptr() as u64, buf.as_mut_ptr() as u64, 0) };
    if r < 0 {
        return None;
    }
    let is_dir = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) != 0;
    let uid = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    let gid = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
    let size = u64::from_le_bytes(buf[16..24].try_into().ok()?);
    let mode = u32::from_le_bytes(buf[24..28].try_into().ok()?);
    Some(StatInfo { is_dir, size, uid, gid, mode })
}

/// rename(2): move a file or directory.
pub fn rename(old: &str, new: &str) -> i32 {
    let mut co = [0u8; 256];
    let mut cn = [0u8; 256];
    let bo = old.as_bytes();
    let bn = new.as_bytes();
    co[..bo.len().min(255)].copy_from_slice(&bo[..bo.len().min(255)]);
    cn[..bn.len().min(255)].copy_from_slice(&bn[..bn.len().min(255)]);
    unsafe { syscall(nr::RENAME, co.as_ptr() as u64, cn.as_ptr() as u64, 0) as i32 }
}

/// chmod(2): set permission bits.
pub fn chmod(path: &str, mode: u32) -> i32 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    unsafe { syscall(nr::CHMOD, cpath.as_ptr() as u64, mode as u64, 0) as i32 }
}

/// getuid(2): real user id.
pub fn getuid() -> u32 {
    unsafe { syscall(nr::GETUID, 0, 0, 0) as u32 }
}

/// geteuid(2): effective user id.
pub fn geteuid() -> u32 {
    unsafe { syscall(nr::GETEUID, 0, 0, 0) as u32 }
}

/// getgid(2): real group id.
pub fn getgid() -> u32 {
    unsafe { syscall(nr::GETGID, 0, 0, 0) as u32 }
}

/// getegid(2): effective group id.
pub fn getegid() -> u32 {
    unsafe { syscall(nr::GETEGID, 0, 0, 0) as u32 }
}

/// setuid(2): set real/effective user id.
pub fn setuid(uid: u32) -> i32 {
    unsafe { syscall(nr::SETUID, uid as u64, 0, 0) as i32 }
}

/// setgid(2): set real/effective group id.
pub fn setgid(gid: u32) -> i32 {
    unsafe { syscall(nr::SETGID, gid as u64, 0, 0) as i32 }
}

/// chown(2): set owner user/group id of a file.
pub fn chown(path: &str, uid: u32, gid: u32) -> i32 {
    let mut cpath = [0u8; 256];
    let b = path.as_bytes();
    let n = b.len().min(255);
    cpath[..n].copy_from_slice(&b[..n]);
    unsafe { syscall(nr::CHOWN, cpath.as_ptr() as u64, uid as u64, gid as u64) as i32 }
}

/// Read the whole `/etc/passwd` file into a `Vec<u8>`.
pub fn read_passwd() -> alloc::vec::Vec<u8> {
    let fd = crate::open("/etc/passwd", crate::oflag::RDONLY);
    if fd < 0 {
        return alloc::vec::Vec::new();
    }
    let mut out = alloc::vec::Vec::new();
    let mut tmp = [0u8; 256];
    loop {
        let n = crate::read(fd, &mut tmp);
        if n <= 0 {
            break;
        }
        out.extend_from_slice(&tmp[..n as usize]);
    }
    crate::close(fd);
    out
}

/// Look up a user name by uid from /etc/passwd.
pub fn getpwuid(uid: u32) -> Option<alloc::string::String> {
    let data = read_passwd();
    let text = alloc::string::String::from_utf8_lossy(&data);
    for line in text.lines() {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let _passwd = fields.next();
        let u: u32 = fields.next().and_then(|s| s.trim().parse().ok())?;
        let _gid: u32 = fields.next().and_then(|s| s.trim().parse().ok())?;
        if u == uid {
            return Some(alloc::string::String::from(name));
        }
    }
    None
}

/// Look up a passwd entry by name: (uid, gid, name, home, shell).
pub fn getpwnam(name: &str) -> Option<(u32, u32, alloc::string::String, alloc::string::String, alloc::string::String)> {
    let data = read_passwd();
    let text = alloc::string::String::from_utf8_lossy(&data);
    for line in text.lines() {
        let mut fields = line.split(':');
        let n = fields.next()?;
        let _passwd = fields.next();
        let uid: u32 = fields.next().and_then(|s| s.trim().parse().ok())?;
        let gid: u32 = fields.next().and_then(|s| s.trim().parse().ok())?;
        let _comment = fields.next();
        let home = alloc::string::String::from(fields.next().unwrap_or(""));
        let shell = alloc::string::String::from(fields.next().unwrap_or(""));
        if n == name {
            return Some((uid, gid, alloc::string::String::from(n), home, shell));
        }
    }
    None
}

/// Verify a password against /etc/shadow.
pub fn check_password(name: &str, password: &str) -> bool {
    let fd = crate::open("/etc/shadow", crate::oflag::RDONLY);
    if fd < 0 {
        return false;
    }
    let mut out = alloc::vec::Vec::new();
    let mut tmp = [0u8; 256];
    loop {
        let n = crate::read(fd, &mut tmp);
        if n <= 0 {
            break;
        }
        out.extend_from_slice(&tmp[..n as usize]);
    }
    crate::close(fd);
    let text = alloc::string::String::from_utf8_lossy(&out);
    for line in text.lines() {
        let mut fields = line.split(':');
        let Some(n) = fields.next() else { continue };
        let passwd = fields.next().unwrap_or("");
        if n == name && passwd == password {
            return true;
        }
    }
    false
}

/// Read one line from fd, optionally echoing each character (for ttys).
pub fn read_line(echo: bool) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    let mut one = [0u8; 1];
    loop {
        let n = unsafe { syscall(nr::READ, 0, one.as_mut_ptr() as u64, 1) };
        if n <= 0 {
            break;
        }
        let ch = one[0];
        if ch == b'\n' || ch == b'\r' {
            break;
        }
        if ch == 0x08 || ch == 0x7f {
            if out.pop().is_some() && echo {
                let _ = crate::write(1, b"\x08 \x08");
            }
            continue;
        }
        out.push(ch as char);
        if echo {
            let _ = crate::write(1, &[ch]);
        }
    }
    out
}

/// link(2): create `new` with a copy of `old`'s contents.
pub fn link(old: &str, new: &str) -> i32 {
    let mut co = [0u8; 256];
    let mut cn = [0u8; 256];
    let bo = old.as_bytes();
    let bn = new.as_bytes();
    co[..bo.len().min(255)].copy_from_slice(&bo[..bo.len().min(255)]);
    cn[..bn.len().min(255)].copy_from_slice(&bn[..bn.len().min(255)]);
    unsafe { syscall(nr::LINK, co.as_ptr() as u64, cn.as_ptr() as u64, 0) as i32 }
}

/// kill(2): terminate the process running in slot `pid` (the psinfo pid).
pub fn kill(pid: u64) -> i32 {
    unsafe { syscall(nr::KILL, pid, 0, 0) as i32 }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    r#"
    .text
    .globl _start
_start:
    xor ebp, ebp
    and rsp, -16
    /* The kernel seeds rdi = argc and rsi = argv in the iret frame. */
    call main
    mov rdi, rax
    mov eax, 1              /* SYS_exit */
    int 0x80
1:  hlt
    jmp 1b
    .size _start, . - _start
"#
);

#[cfg(target_arch = "x86")]
core::arch::global_asm!(
    r#"
    .text
    .globl _start
_start:
    /* Kernel seeds edi = argc, esi = argv. Convert to cdecl arguments. */
    push esi
    push edi
    call main
    add esp, 8
    mov ebx, eax
    mov eax, 1              /* SYS_exit */
    int 0x80
1:  hlt
    jmp 1b
    .size _start, . - _start
"#
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    r#"
    .text
    .globl _start
_start:
    mov x29, xzr
    /* Kernel seeds x0 = argc and x1 = argv. */
    bl main
    mov x8, #1              /* SYS_exit */
    svc #0
1:  wfi
    b 1b
    .size _start, . - _start
"#
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    r#"
    .text
    .globl _start
_start:
    /* Kernel seeds a0 = argc and a1 = argv. */
    call main
    li a7, 1                /* SYS_exit */
    ecall
1:  wfi
    j 1b
    .size _start, . - _start
"#
);

#[cfg(target_arch = "loongarch64")]
core::arch::global_asm!(
    r#"
    .text
    .globl _start
_start:
    /* Kernel seeds $a0 = argc and $a1 = argv. */
    bl main
    li.d $a7, 1             /* SYS_exit */
    syscall 0
1:  idle 0
    b 1b
    .size _start, . - _start
"#
);

// `main` is resolved at link time: every user program provides it, and the
// `_start` assembly stub above calls it. rustc cannot see that reference.
#[allow(dead_code)]
extern "C" {
    fn main(argc: usize, argv: *const *const u8) -> i32;
}

/// Read argv as UTF-8 strings, replacing invalid byte sequences.
pub fn argv_strs(argc: usize, argv: *const *const u8) -> alloc::vec::Vec<alloc::string::String> {
    let mut out = alloc::vec::Vec::new();
    for i in 0..argc {
        unsafe {
            let mut p = *argv.add(i);
            let mut bytes = alloc::vec::Vec::new();
            loop {
                let c = core::ptr::read_volatile(p);
                if c == 0 {
                    break;
                }
                bytes.push(c);
                p = p.add(1);
            }
            out.push(match alloc::string::String::from_utf8(bytes) {
                Ok(arg) => arg,
                Err(error) => alloc::string::String::from_utf8_lossy(error.as_bytes()).into_owned(),
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Console output helpers
// ---------------------------------------------------------------------------

pub fn print(s: &str) {
    write(1, s.as_bytes());
}

// ---------------------------------------------------------------------------
// Minimal format support: `print!`/`println!` substitute `{}` placeholders
// with `Show`-convertible arguments.
// ---------------------------------------------------------------------------

pub trait Show {
    fn show(&self) -> alloc::string::String;
}

impl Show for &str {
    fn show(&self) -> alloc::string::String {
        alloc::string::String::from(*self)
    }
}
impl Show for &alloc::string::String {
    fn show(&self) -> alloc::string::String {
        (*self).clone()
    }
}
impl Show for alloc::string::String {
    fn show(&self) -> alloc::string::String {
        self.clone()
    }
}
impl Show for i64 {
    fn show(&self) -> alloc::string::String {
        let neg = *self < 0;
        let mut b = [0u8; 21];
        let s = utoa(self.unsigned_abs(), &mut b[1..]);
        let mut v = alloc::vec::Vec::with_capacity(s.len() + 1);
        if neg {
            v.push(b'-');
        }
        v.extend_from_slice(s);
        alloc::string::String::from_utf8_lossy(&v).into_owned()
    }
}
impl Show for u64 {
    fn show(&self) -> alloc::string::String {
        let mut b = [0u8; 20];
        let s = utoa(*self, &mut b);
        alloc::string::String::from_utf8_lossy(s).into_owned()
    }
}
impl Show for i32 {
    fn show(&self) -> alloc::string::String {
        (*self as i64).show()
    }
}
impl Show for u32 {
    fn show(&self) -> alloc::string::String {
        (*self as u64).show()
    }
}
impl Show for usize {
    fn show(&self) -> alloc::string::String {
        (*self as u64).show()
    }
}
impl Show for isize {
    fn show(&self) -> alloc::string::String {
        (*self as i64).show()
    }
}
impl Show for bool {
    fn show(&self) -> alloc::string::String {
        alloc::string::String::from(if *self { "true" } else { "false" })
    }
}

/// Replace each `{}` in `fmt` with successive `args`.
pub fn format_str(fmt: &str, args: &[alloc::string::String]) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    let mut rest = fmt;
    let mut idx = 0;
    while let Some(pos) = rest.find("{}") {
        out.push_str(&rest[..pos]);
        if let Some(a) = args.get(idx) {
            out.push_str(a);
        }
        idx += 1;
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    out
}

#[macro_export]
macro_rules! print {
    ($fmt:expr $(, $arg:expr)* $(,)?) => {{
        let args = [$($crate::Show::show(&$arg)),*];
        $crate::print(&$crate::format_str($fmt, &args));
    }};
}

#[macro_export]
macro_rules! println {
    () => { $crate::print("\n") };
    ($fmt:expr $(, $arg:expr)* $(,)?) => {{
        let args = [$($crate::Show::show(&$arg)),*];
        $crate::print(&$crate::format_str($fmt, &args));
        $crate::print("\n");
    }};
}

pub fn println(s: &str) {
    print(s);
    print("\n");
}

/// Decimal integer formatting into a stack buffer.
pub fn utoa(mut v: u64, buf: &mut [u8]) -> &[u8] {
    if v == 0 {
        buf[0] = b'0';
        return &buf[..1];
    }
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    while v > 0 {
        i -= 1;
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    let n = tmp.len() - i;
    buf[..n].copy_from_slice(&tmp[i..]);
    &buf[..n]
}

pub fn print_u64(v: u64) {
    let mut buf = [0u8; 20];
    let s = utoa(v, &mut buf);
    let mut st = [0u8; 21];
    st[..s.len()].copy_from_slice(s);
    // SAFETY: s is ASCII.
    print(core::str::from_utf8(&st[..s.len()]).unwrap_or(""));
}

pub fn print_i64(v: i64) {
    if v < 0 {
        print("-");
    }
    print_u64(v.unsigned_abs());
}

/// Parse a decimal (or 0x-hex) integer.
pub fn atoi(s: &str) -> Option<i64> {
    let (neg, digits) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    if digits.is_empty() {
        return None;
    }
    let v = if let Some(hex) = digits.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()?
    } else {
        i64::from_str_radix(digits, 10).ok()?
    };
    Some(if neg { -v } else { v })
}

// ---------------------------------------------------------------------------
// Bump allocator over brk(2)
// ---------------------------------------------------------------------------

struct BumpAlloc {
    base: AtomicUsize,
    end: AtomicUsize,
}

#[global_allocator]
static A: BumpAlloc = BumpAlloc {
    base: AtomicUsize::new(0),
    end: AtomicUsize::new(0),
};

unsafe impl GlobalAlloc for BumpAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let align = layout.align().max(16);
        let size = layout.size();

        // First use: learn the initial break from the kernel.
        if self.base.load(Ordering::Relaxed) == 0 {
            let b = brk(0) as usize;
            if b == 0 {
                return core::ptr::null_mut();
            }
            self.base.store(b, Ordering::Relaxed);
            self.end.store(b, Ordering::Relaxed);
        }

        let cur = self.end.load(Ordering::Relaxed);
        let aligned = (cur + align - 1) & !(align - 1);
        let new_end = aligned + size;
        if new_end > cur {
            // Grow the break (page granularity; the kernel satisfies
            // faults in the brk region with demand-zero pages).
            let target = ((new_end + 0xFFF) & !0xFFF) as u64;
            let got = brk(target) as usize;
            if got < new_end {
                return core::ptr::null_mut();
            }
        }
        self.end.store(new_end, Ordering::Relaxed);
        aligned as *mut u8
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {
        // Bump allocator: no per-object free. Good enough for the shell
        // and its applets (short-lived programs; the kernel reclaims the
        // whole address space on exit).
    }
}

// ---------------------------------------------------------------------------
// Note: ulib is a library crate and intentionally does NOT provide a
// #[panic_handler]. Each userspace binary must define its own panic handler
// (the `panic_impl` lang item may only exist once per program).
// ---------------------------------------------------------------------------

// The entry stub and syscall instruction above are selected by
// `cfg(target_arch)`; unsupported ISAs intentionally fall through to the
// `syscall6` sentinel instead of hard-coding x86 text.
