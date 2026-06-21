//! `ugetty` – activates a tty and runs `ulogin`.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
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
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}
