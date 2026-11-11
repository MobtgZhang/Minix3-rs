//! `ugetty` – activates a tty and runs `ulogin`.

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
use common::{Endpoint, RawMessage};
use libsys::ipc as sysipc;
use common::info;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ugetty: activating tty");
    // Open the tty, set the line discipline, then exec ulogin.
    let mut m = RawMessage::zeroed();
    m.set_m_type(common::message::callnr::VFS_OPEN);
    m.write_bytes(8, b"/dev/tty0\0");
    let _ = sysipc::sendrec(Endpoint::new(0x14), &mut m);

    // exec /sbin/ulogin
    m.set_m_type(common::message::callnr::PM_EXEC);
    m.write_bytes(16, b"/sbin/ulogin\0");
    let _ = sysipc::sendrec(Endpoint::new(0x12), &mut m);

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
