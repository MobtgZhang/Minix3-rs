//! `uinit` – the first user-mode process.
//!
//! Mounts the root filesystem, parses /etc/rc, and execs `/sbin/ush`.

#![no_std]
#![no_main]

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::info;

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
    }
}

const PM: Endpoint = Endpoint::new(0x12);
const VFS: Endpoint = Endpoint::new(0x14);

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("uinit: starting");

    // Mount root from MFS.
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_MOUNT);
    m.set_u32(4, 0); // mount target
    m.write_bytes(8, b"mfs");
    m.set_u32(40, common::message::mount_flags::MS_RDONLY);
    let _ = libsys::ipc::sendrec(VFS, &mut m);

    // Parse a fake /etc/rc.
    info!("uinit: reading /etc/rc");

    // Spawn the shell directly on the console for now.
    spawn("/sbin/ush\0", &["-l\0"]);

    // If exec fails, busy-loop.
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

fn spawn(path: &str, _args: &[&str]) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::PM_EXEC);
    m.set_u32(4, 0); // stack pointer
    m.set_u32(8, 0); // stack size
    m.set_u32(12, 0); // arg count
    // Write the path into the message
    let bytes = path.as_bytes();
    let n = bytes.len().min(48);
    m.write_bytes(16, &bytes[..n]);
    let _ = libsys::ipc::sendrec(PM, &mut m);
}
