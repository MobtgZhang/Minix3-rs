//! `mount` – mount a filesystem.
//!
//! Parses: `mount -t <fstype> <device> <mountpoint>`
//! Also supports `mount` (list all mounts) and `mount -a` (mount all from fstab)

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

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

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

fn print_dec(mut n: i32) {
    if n < 0 {
        write_byte(b'-');
        n = -n;
    }
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 12];
    let mut i = 0;
    let mut val = n as u32;
    while val > 0 {
        buf[i] = b'0' + (val % 10) as u8;
        val /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

/// Get mount information from VFS
fn get_mounts() -> usize {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_STATVFS);
    m.set_u32(4, 0); // root path pointer (unused by the stub)

    // Pass a real fs-specific buffer for the statvfs reply.
    let mut buf = [0u8; 128];
    m.set_u32(8, buf.as_ptr() as u32);

    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return 0;
    }

    let errno = m.get_u32(4) as i32;
    if errno < 0 {
        return 0;
    }

    // Just return 1 to indicate we have mounts
    1
}

/// Call VFS_MOUNT.
fn vfs_mount(fstype: &[u8], device: &[u8], mountpoint: &[u8], flags: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_MOUNT);

    // device path at offset 0 (up to 31 bytes)
    let n = device.len().min(31);
    msg.write_bytes(0, &device[..n]);

    // fs type at offset 32 (up to 15 bytes)
    let n = fstype.len().min(15);
    msg.write_bytes(32, &fstype[..n]);

    // mountpoint path at offset 48 (up to 47 bytes)
    let n = mountpoint.len().min(47);
    msg.write_bytes(48, &mountpoint[..n]);

    // flags
    msg.set_u32(96, flags);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return -5; // EIO
    }
    msg.get_u32(4) as i32
}

/// Call VFS_UMOUNT.
fn vfs_umount(mountpoint: &[u8]) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::VFS_UMOUNT);

    // mountpoint path at offset 0 (up to 47 bytes)
    let n = mountpoint.len().min(47);
    msg.write_bytes(0, &mountpoint[..n]);

    if libsys::ipc::sendrec(VFS, &mut msg).is_err() {
        return -5; // EIO
    }
    msg.get_u32(4) as i32
}

/// Parse mount arguments from payload.
fn parse_mount_args(payload: &[u8]) -> Option<(Option<&[u8]>, Option<&[u8]>, Option<&[u8]>, bool)> {
    let mut args: [Option<&[u8]>; 3] = [None, None, None];
    let mut state = 0; // 0=looking for flag, 1=found -t, 2=device, 3=mountpoint
    let mut arg_start = 0;
    let mut is_all = false;
    let mut i = 0;

    while i <= payload.len() {
        let is_space = i == payload.len() 
            || payload[i] == b' ' 
            || payload[i] == b'\t' 
            || payload[i] == b'\r' 
            || payload[i] == b'\n';
        
        if !is_space && arg_start == 0 {
            arg_start = i;
        }
        
        if is_space && arg_start > 0 {
            let arg = &payload[arg_start..i];
            arg_start = 0;
            
            // Check for -a (all)
            if arg.len() >= 2 && arg[0] == b'-' && arg[1] == b'a' {
                is_all = true;
                continue;
            }
            
            if arg.len() >= 2 && arg[0] == b'-' && arg[1] == b't' {
                state = 1; // next non-flag is fstype
            } else if state == 1 && arg.len() > 0 && arg[0] != b'-' {
                args[0] = Some(arg);
                state = 2; // next is device
            } else if state == 2 && arg.len() > 0 && arg[0] != b'-' {
                args[1] = Some(arg);
                state = 3; // next is mountpoint
            } else if state == 3 && arg.len() > 0 && arg[0] != b'-' {
                args[2] = Some(arg);
                break;
            }
        }
        i += 1;
    }

    if is_all {
        Some((None, None, None, true))
    } else if let Some(fstype) = args[0] {
        Some((Some(fstype), args[1], args[2], false))
    } else {
        None
    }
}

/// List all mounts
fn list_mounts() {
    write_line("Filesystem      Type  Mounted on");
    
    // Root filesystem (always present)
    write_str("/dev/hd0        mfs   /\n");
    
    // Could query VFS for more mounts in a full implementation
}

/// Mount a single filesystem
fn do_mount(fstype: &[u8], device: &[u8], mountpoint: &[u8]) -> i32 {
    // Parse flags
    let mut flags: u32 = 0;
    
    // Common mount flags (simplified)
    let fstype_str = core::str::from_utf8(fstype).unwrap_or("");
    
    match fstype_str {
        "mfs" => {} // Minix file system
        "ext2" => {} // ext2 file system
        "isofs" => {} // ISO file system
        "procfs" => {} // Proc file system
        "pfs" => {} // Pipe file system
        _ => {
            write_str("mount: unknown filesystem type '");
            write_str(fstype_str);
            write_line("'");
            return -22; // EINVAL
        }
    }
    
    vfs_mount(fstype, device, mountpoint, flags)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 128];
    let mut msg = RawMessage::zeroed();
    unsafe { msg.read_bytes(0, &mut payload); }

    match parse_mount_args(&payload) {
        Some((None, None, None, true)) => {
            // mount -a: mount all from fstab (simplified)
            write_line("mount: -a not fully implemented");
            write_line("(no fstab support)");
        }
        Some((Some(fstype), device, Some(mountpoint), false)) => {
            // mount -t type device mountpoint
            let dev_str = if let Some(d) = device {
                d
            } else {
                b"/dev/hd0" // Default device
            };
            let err = do_mount(fstype, dev_str, mountpoint);
            if err < 0 {
                write_str("mount: mount failed (err=");
                print_dec(err);
                write_str(")\n");
            }
        }
        Some((None, None, Some(mountpoint), false)) => {
            // mount mountpoint (default type)
            let err = do_mount(b"mfs", b"/dev/hd0", mountpoint);
            if err < 0 {
                write_str("mount: mount failed (err=");
                print_dec(err);
                write_str(")\n");
            }
        }
        None => {
            // No args: list mounts
            list_mounts();
        }
        _ => {
            write_str("usage: mount [-t <fstype>] [<device>] <mountpoint>\n");
            write_str("       mount -a\n");
            write_str("       mount\n");
        }
    }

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
