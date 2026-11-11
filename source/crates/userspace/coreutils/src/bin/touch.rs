//! `touch` – change file timestamps or create empty files.
//!
//! POSIX.1-2008 touch: creates files if they do not exist, otherwise updates
//! their access and/or modification timestamps.
//!
//! Options:
//!   -a        Change only the access time.
//!   -m        Change only the modification time.
//!   -c        Do not create any files.
//!   -r file   Use the corresponding times of the referenced file.
//!   -t time   Set the time to [[CC]YY]MMDDhhmm[.SS].
//!   -d date   Set the time to the ISO-ish date "YYYY-MM-DD[ THH:MM[:SS]]".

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

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::vec::Vec;

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const PM: Endpoint = Endpoint::new(0x12);
const TTY: Endpoint = Endpoint::new(0x32);

// File access flags (Minix/ush convention).
const O_RDONLY: u32 = 0;
const O_WRONLY: u32 = 1;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o200;

// VFS_LOOKUP is not part of the public callnr set; mirror the local convention
// used by other userspace utilities.
const VFS_LOOKUP: u32 = 0x0009;

/// Timestamps are seconds since the Unix epoch (POSIX time_t).
type Timestamp = u64;

/// touch options. All borrowed strings point at the message payload, which
/// lives for the entire lifetime of the process (we halt on exit).
struct TouchOptions<'a> {
    /// Only change the access time (-a).
    atime_only: bool,
    /// Only change the modification time (-m).
    mtime_only: bool,
    /// Never create files (-c).
    no_create: bool,
    /// Explicit timestamp (-t / -d), seconds since the epoch.
    time: Option<Timestamp>,
    /// Reference file whose times are used (-r).
    ref_file: Option<&'a str>,
    /// File operands.
    files: Vec<&'a str>,
}

/// Current time, seconds since the epoch.
///
/// Queries PM_GETTIMEOFDAY; the current kernel stub returns 0 (the epoch),
/// so fall back to 0 on any error.
fn time_now() -> Timestamp {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_GETTIMEOFDAY);
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return 0;
    }
    msg.get_u32(4) as Timestamp
}

/// Gregorian calendar: day number (Rata Die) of a civil date.
/// Howard Hinnant's civil-from-days algorithm, proleptic Gregorian.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - (m <= 2) as i64;
    let era = y / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (m + if m > 2 { -3 } else { 9 }) as i64;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe
}

/// Civil date corresponding to a day number.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let y = y + (m <= 2) as i64;
    (y, m as u32, d as u32)
}

/// Parse `[[CC]YY]MMDDhhmm[.SS]` into seconds since the epoch.
/// Returns `None` on any malformed component.
fn parse_touch_time(s: &str) -> Option<Timestamp> {
    let (main, sec) = match s.split_once('.') {
        Some((main, sec_str)) => {
            let sec: u64 = sec_str.parse().ok()?;
            if sec > 59 {
                return None;
            }
            (main, sec)
        }
        None => (s, 0),
    };
    if main.is_empty() || !main.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let now = time_now();
    let (year, month, day, hour, minute) = match main.len() {
        8 => {
            // MMDDhhmm – use the current year.
            let (y, mo, d) = civil_from_days(now as i64 / 86400);
            let month: u32 = main[0..2].parse().ok()?;
            let day: u32 = main[2..4].parse().ok()?;
            let hour: u32 = main[4..6].parse().ok()?;
            let minute: u32 = main[6..8].parse().ok()?;
            (y, mo, d, hour, minute)
        }
        10 => {
            // YYMMDDhhmm – years 2000..2099.
            let yy: i64 = main[0..2].parse().ok()?;
            (2000 + yy, main[2..4].parse().ok()?, main[4..6].parse().ok()?, main[6..8].parse().ok()?, main[8..10].parse().ok()?)
        }
        12 => {
            // CCYYMMDDhhmm.
            (main[0..4].parse().ok()?, main[4..6].parse().ok()?, main[6..8].parse().ok()?, main[8..10].parse().ok()?, main[10..12].parse().ok()?)
        }
        _ => return None,
    };

    if month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59 {
        return None;
    }
    let days = days_from_civil(year, month as i64, day as i64);
    Some(days as Timestamp * 86400 + hour as Timestamp * 3600 + minute as Timestamp * 60 + sec)
}

/// Parse an ISO-ish date "YYYY-MM-DD[ THH:MM[:SS]]".
/// Unknown or invalid formats return `None`.
fn parse_date(s: &str) -> Option<Timestamp> {
    let s = s.trim();
    if s.len() < 10 {
        return None;
    }
    let (date_part, time_part) = match s.find('T').or_else(|| s.find(' ')) {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() != 3 {
        return None;
    }
    let year: i64 = date_parts[0].parse().ok()?;
    let month: u32 = date_parts[1].parse().ok()?;
    let day: u32 = date_parts[2].parse().ok()?;
    if month < 1 || month > 12 || day < 1 || day > 31 {
        return None;
    }
    let mut hour: u64 = 0;
    let mut minute: u64 = 0;
    let mut second: u64 = 0;
    if let Some(tp) = time_part {
        let time_parts: Vec<&str> = tp.split(':').collect();
        if time_parts.len() < 2 || time_parts.len() > 3 {
            return None;
        }
        hour = time_parts[0].parse().ok()?;
        minute = time_parts[1].parse().ok()?;
        if hour > 23 || minute > 59 {
            return None;
        }
        if time_parts.len() == 3 {
            second = time_parts[2].parse().ok()?;
            if second > 59 {
                return None;
            }
        }
    }
    let days = days_from_civil(year, month as i64, day as i64);
    Some(days as Timestamp * 86400 + hour * 3600 + minute * 60 + second)
}

/// Open a file read-only, creating it if needed.
fn vfs_open(path: &str, flags: u32, mode: u32) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_OPEN);
    let mut buf = [0u8; 48];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(47);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(0, &buf);
    msg.set_u32(48, flags);
    msg.set_u32(52, mode);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return false;
    }
    msg.get_u32(4) as i32 >= 0
}

/// Check whether a path exists via VFS_LOOKUP.
fn file_exists(path: &str) -> bool {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(VFS_LOOKUP);
    msg.set_u32(4, 1); // parent dir inode (root for now)
    msg.set_u32(8, path.len() as u32);

    let mut buf = [0u8; 256];
    let path_bytes = path.as_bytes();
    let n = path_bytes.len().min(255);
    buf[..n].copy_from_slice(&path_bytes[..n]);
    msg.write_bytes(12, &buf);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return false;
    }
    msg.get_u32(4) == 0
}

/// Read the access and modification timestamps of a file via VFS_STAT.
/// Reply layout matches the VFS stat skeleton: st_atime at u64(56),
/// st_mtime at u64(64).
fn stat_times(path: &str) -> Option<(Timestamp, Timestamp)> {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_STAT);
    msg.set_u32(4, path.as_ptr() as u32);
    msg.set_u32(8, 0);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return None;
    }
    if (msg.get_u32(4) as i32) < 0 {
        return None;
    }
    let atime = msg.get_u64(56);
    let mtime = msg.get_u64(64);
    Some((atime, mtime))
}

/// Set file timestamps via VFS_UTIME.
/// Request: path pointer at msg[4], actime at msg[8], mtime at msg[12],
/// path bytes at payload offset 16.
fn update_timestamps(path: &str, actime: Timestamp, mtime: Timestamp) -> bool {
    let path_bytes = path.as_bytes();
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_UTIME);
    msg.set_u32(4, path_bytes.as_ptr() as u32);
    msg.set_u32(8, actime as u32);
    msg.set_u32(12, mtime as u32);
    let n = path_bytes.len().min(44);
    msg.write_bytes(16, &path_bytes[..n]);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return false;
    }
    msg.get_u32(4) as i32 >= 0
}

/// Print an error message prefixed with "touch: ".
fn write_err(s: &str) {
    write_str("touch: ");
    write_str(s);
}

fn write_err_line(s: &str) {
    write_err(s);
    write_byte(b'\n');
}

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

/// Parse the command line. Returns `None` on usage errors (bad options,
/// missing option arguments, missing file operand).
fn parse_args(payload: &[u8]) -> Option<TouchOptions<'_>> {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let mut atime_only = false;
    let mut mtime_only = false;
    let mut no_create = false;
    let mut time: Option<Timestamp> = None;
    let mut ref_file: Option<&str> = None;
    let mut files: Vec<&str> = Vec::new();

    let mut expecting_time = false;
    let mut expecting_date = false;
    let mut expecting_ref = false;

    for arg in s.split_whitespace() {
        if expecting_time {
            time = parse_touch_time(arg);
            expecting_time = false;
            continue;
        }
        if expecting_date {
            time = parse_date(arg);
            expecting_date = false;
            continue;
        }
        if expecting_ref {
            ref_file = Some(arg);
            expecting_ref = false;
            continue;
        }

        match arg {
            "-a" => atime_only = true,
            "-m" => mtime_only = true,
            "-c" => no_create = true,
            "-t" => expecting_time = true,
            "-d" | "--date" => expecting_date = true,
            "-r" => expecting_ref = true,
            "--" => break,
            arg if arg.starts_with('-') && arg.len() > 1 => {
                // Unknown option: bad usage.
                return None;
            }
            arg => files.push(arg),
        }
    }

    if expecting_time || expecting_date || expecting_ref || files.is_empty() {
        return None;
    }

    Some(TouchOptions {
        atime_only,
        mtime_only,
        no_create,
        time,
        ref_file,
        files,
    })
}

/// Touch a single file according to `options`.
fn touch_file(path: &str, options: &TouchOptions<'_>) -> bool {
    // Resolve the timestamps to set.
    let mut actime = options.time.unwrap_or_else(time_now);
    let mut mtime = actime;
    let mut set_atime = !options.mtime_only;
    let mut set_mtime = !options.atime_only;

    if let Some(ref_file) = options.ref_file {
        match stat_times(ref_file) {
            Some((ra, rm)) => {
                if set_atime {
                    actime = ra;
                }
                if set_mtime {
                    mtime = rm;
                }
            }
            None => {
                write_err("cannot stat '");
                write_str(ref_file);
                write_line("': No such file or directory");
                return false;
            }
        }
    } else if set_atime != set_mtime {
        // Only one time is explicitly set: preserve the other one by stating
        // the file (new files simply get the requested time for both).
        if let Some((ra, rm)) = stat_times(path) {
            if !set_atime {
                actime = ra;
            }
            if !set_mtime {
                mtime = rm;
            }
        }
    }

    if !file_exists(path) {
        if options.no_create {
            write_err("cannot touch '");
            write_str(path);
            write_line("': No such file or directory");
            return false;
        }
        if !vfs_open(path, O_WRONLY | O_CREAT | O_TRUNC, 0o644) {
            write_err("cannot create '");
            write_str(path);
            write_line("'");
            return false;
        }
    }

    if !update_timestamps(path, actime, mtime) {
        write_err("cannot touch '");
        write_str(path);
        write_line("': I/O error");
        return false;
    }
    true
}

fn exit(code: i32) -> ! {
    // The runtime has no process termination; halt the CPU. The exit code is
    // reported best-effort to PM.
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::PM_EXIT);
    m.set_u32(4, code as u32);
    let _ = libsys::ipc::sendrec(PM, &mut m);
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

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 512];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let options = match parse_args(&payload) {
        Some(o) => o,
        None => {
            write_line("Usage: touch [-acm] [-r ref_file] [-t [[CC]YY]MMDDhhmm[.SS]] [-d date] file...");
            exit(2);
        }
    };

    let mut failed = false;
    for file in &options.files {
        if !touch_file(file, &options) {
            failed = true;
        }
    }

    if failed {
        exit(1);
    }
    exit(0);
}
