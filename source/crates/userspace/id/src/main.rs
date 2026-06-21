//! `id` – print user and group IDs

#![no_std]
#![no_main]

use common::info;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("id: starting");
    
    let uid = getuid();
    let euid = geteuid();
    let gid = getgid();
    let egid = getegid();

    write_str("uid=");
    print_uint(uid);
    write_str("(root) gid=");
    print_uint(gid);
    write_str("(root) egid=");
    print_uint(egid);
    write_str("(root) euid=");
    print_uint(euid);
    write_str("(root)\n");

    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    }
}

fn getuid() -> u32 {
    unsafe {
        let mut r: u32 = 0;
        core::arch::asm!("mov eax, 199; int 0x80", lateout("eax") r, options(nomem, nostack));
        r
    }
}

fn geteuid() -> u32 {
    unsafe {
        let mut r: u32 = 0;
        core::arch::asm!("mov eax, 200; int 0x80", lateout("eax") r, options(nomem, nostack));
        r
    }
}

fn getgid() -> u32 {
    unsafe {
        let mut r: u32 = 0;
        core::arch::asm!("mov eax, 201; int 0x80", lateout("eax") r, options(nomem, nostack));
        r
    }
}

fn getegid() -> u32 {
    unsafe {
        let mut r: u32 = 0;
        core::arch::asm!("mov eax, 202; int 0x80", lateout("eax") r, options(nomem, nostack));
        r
    }
}

fn print_uint(n: u32) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 10];
    let mut i = 0;
    let mut x = n;
    while x > 0 {
        buf[i] = b'0' + (x % 10) as u8;
        x /= 10;
        i += 1;
    }
    for j in (0..i).rev() {
        write_byte(buf[j]);
    }
}

fn write_str(s: &str) {
    for b in s.bytes() { write_byte(b); }
}

fn write_byte(b: u8) {
    use common::{Endpoint, RawMessage};
    use libsys::ipc as sysipc;
    let tty = Endpoint::new(0x32);
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = sysipc::sendrec(tty, &mut m);
}
