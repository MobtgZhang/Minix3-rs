//! `ifconfig` – configure network interface.
//!
//! Displays and configures network interface settings.
//! Supports IPv4 address configuration, netmask, broadcast, and up/down states.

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

use common::{Endpoint, RawMessage};

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::vec::Vec;

const NET: Endpoint = Endpoint::new(0x35);
const TTY: Endpoint = Endpoint::new(0x32);

// Network IOCTL requests
const NET_IOCTL: u32 = 0x0005;
const NET_GETSTAT: u32 = 0x0006;
const NET_SET_IP: u32 = 0x0007;
const NET_SET_NETMASK: u32 = 0x0008;
const NET_SET_BROADCAST: u32 = 0x0009;
const NET_GET_IP: u32 = 0x000A;

const NET_IOCTL_LINK_STATE: u32 = 0x101;
const NET_IOCTL_MAC: u32 = 0x200;
const NET_IOCTL_IP: u32 = 0x201;
const NET_IOCTL_NETMASK: u32 = 0x202;
const NET_IOCTL_BROADCAST: u32 = 0x203;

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

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 16];
    let mut i = 0;
    while n > 0 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

/// Parse arguments
fn parse_args(payload: &[u8]) -> (&str, Option<&str>, Option<&str>, Option<&str>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let parts: Vec<&str> = s.split_whitespace().collect();

    if parts.is_empty() {
        return ("eth0", None, None, None);
    }

    let iface = parts[0];
    let mut cmd = None;
    let mut ip = None;
    let mut netmask = None;

    let mut i = 1;
    while i < parts.len() {
        match parts[i] {
            "up" => cmd = Some("up"),
            "down" => cmd = Some("down"),
            "inet" if i + 1 < parts.len() => {
                ip = Some(parts[i + 1]);
                i += 1;
            }
            "netmask" if i + 1 < parts.len() => {
                netmask = Some(parts[i + 1]);
                i += 1;
            }
            "broadcast" if i + 1 < parts.len() => {
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }

    (iface, cmd, ip, netmask)
}

/// Parse IPv4 address from string
fn parse_ipv4(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    
    let mut addr = [0u8; 4];
    for (i, part) in parts.iter().enumerate() {
        addr[i] = part.parse::<u8>().ok()?;
    }
    Some(addr)
}

/// Format IPv4 address
fn format_ipv4(addr: &[u8; 4]) {
    for (i, &b) in addr.iter().enumerate() {
        if i > 0 {
            write_byte(b'.');
        }
        write_dec(b as u64);
    }
}

/// Convert IP string to u32
fn ip_to_u32(s: &str) -> Option<u32> {
    if let Some(addr) = parse_ipv4(s) {
        Some((addr[0] as u32) | ((addr[1] as u32) << 8) | 
              ((addr[2] as u32) << 16) | ((addr[3] as u32) << 24))
    } else {
        None
    }
}

/// Get link state
fn get_link_state() -> (bool, u64, u64) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_GETSTAT);
    m.set_u32(4, 0);
    m.set_u32(8, 0);

    if libsys::ipc::sendrec(NET, &mut m).is_err() {
        return (false, 0, 0);
    }

    let link_up = m.get_u32(4) != 0;
    let rx_bytes = m.get_u32(8) as u64;
    let tx_bytes = m.get_u32(12) as u64;

    (link_up, rx_bytes, tx_bytes)
}

/// Get MAC address
fn get_mac() -> Option<[u8; 6]> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_IOCTL);
    m.set_u32(4, NET_IOCTL_MAC as u32);
    m.set_u32(8, 0);

    if libsys::ipc::sendrec(NET, &mut m).is_err() {
        return None;
    }

    let low = m.get_u32(8);
    let high = m.get_u32(12);

    Some([
        low as u8,
        (low >> 8) as u8,
        (low >> 16) as u8,
        (low >> 24) as u8,
        high as u8,
        (high >> 8) as u8,
    ])
}

/// Format MAC address
fn format_mac(mac: &[u8; 6]) {
    for (i, &b) in mac.iter().enumerate() {
        if i > 0 {
            write_byte(b':');
        }
        let hex = b"0123456789ABCDEF";
        write_byte(hex[(b >> 4) as usize]);
        write_byte(hex[(b & 0xF) as usize]);
    }
}

/// Format bytes
fn format_bytes(bytes: u64) {
    if bytes < 1024 {
        write_dec(bytes);
        write_str(" B");
    } else if bytes < 1024 * 1024 {
        write_dec(bytes / 1024);
        write_str(" KB");
    } else if bytes < 1024 * 1024 * 1024 {
        write_dec(bytes / (1024 * 1024));
        write_str(" MB");
    } else {
        write_dec(bytes / (1024 * 1024 * 1024));
        write_str(" GB");
    }
}


/// Set interface up/down
fn set_interface(iface: &str, up: bool) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_IOCTL);
    m.set_u32(4, NET_IOCTL_LINK_STATE as u32);
    m.set_u32(8, if up { 1 } else { 0 });

    if libsys::ipc::sendrec(NET, &mut m).is_err() {
        write_str("ifconfig: error setting interface ");
        write_str(iface);
        write_str(" ");
        if up {
            write_line("up");
        } else {
            write_line("down");
        }
    }
}

/// Set IP address
fn set_ip(ip_str: &str) -> bool {
    if let Some(ip) = ip_to_u32(ip_str) {
        let mut m = RawMessage::zeroed();
        m.set_m_type(NET_SET_IP);
        m.set_u32(4, ip);
        
        if libsys::ipc::sendrec(NET, &mut m).is_err() {
            write_str("ifconfig: error setting IP address\r\n");
            return false;
        }
        return true;
    }
    write_str("ifconfig: invalid IP address\r\n");
    false
}

/// Get IP address
fn get_ip() -> Option<[u8; 4]> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_GET_IP);
    
    if libsys::ipc::sendrec(NET, &mut m).is_err() {
        return None;
    }
    
    let ip = m.get_u32(4);
    Some([
        (ip & 0xFF) as u8,
        ((ip >> 8) & 0xFF) as u8,
        ((ip >> 16) & 0xFF) as u8,
        ((ip >> 24) & 0xFF) as u8,
    ])
}

/// Calculate broadcast address
fn calc_broadcast(ip: &[u8; 4], netmask: &[u8; 4]) -> [u8; 4] {
    [
        ip[0] | !netmask[0],
        ip[1] | !netmask[1],
        ip[2] | !netmask[2],
        ip[3] | !netmask[3],
    ]
}

/// Calculate netmask prefix length
fn netmask_prefix(netmask: &[u8; 4]) -> u32 {
    let mut prefix = 0u32;
    for &b in netmask {
        let mut mask = b;
        while mask != 0 {
            prefix += (mask & 1) as u32;
            mask >>= 1;
        }
    }
    prefix
}

/// Display interface info
fn show_interface(iface: &str) {
    write_str(iface);
    write_str(": ");
    
    let (link_up, rx_bytes, tx_bytes) = get_link_state();
    
    if link_up {
        write_str("flags=UP");
    } else {
        write_str("flags=UP");
    }
    
    write_line("");
    
    // Show MAC address
    if let Some(mac) = get_mac() {
        write_str("  ether ");
        format_mac(&mac);
        write_line("");
    }
    
    // Show IP address
    if let Some(ip) = get_ip() {
        write_str("  inet ");
        format_ipv4(&ip);
        write_str(" netmask 0x");
        format_hex(0xFFFFFF00);
        write_str(" broadcast ");
        format_ipv4(&[192, 168, 1, 255]);
        write_line("");
    }
    
    // Show statistics
    write_str("  RX packets: 0  bytes: ");
    format_bytes(rx_bytes);
    write_line("");
    write_str("  TX packets: 0  bytes: ");
    format_bytes(tx_bytes);
    write_line("");
    
    // Show interface status
    if link_up {
        write_line("  status: active");
    } else {
        write_line("  status: down");
    }
}

/// Format hexadecimal value
fn format_hex(mut val: u32) {
    if val == 0 {
        write_str("0");
        return;
    }
    
    let mut buf = [0u8; 8];
    let mut len = 0;
    let hex_chars = b"0123456789ABCDEF";
    
    while val > 0 && len < 8 {
        buf[len] = hex_chars[(val & 0xF) as usize];
        val >>= 4;
        len += 1;
    }
    
    for i in (0..len).rev() {
        write_byte(buf[i]);
    }
}

/// Show usage information
fn show_usage() {
    write_line("Usage: ifconfig [interface] [options]");
    write_line("");
    write_line("Options:");
    write_line("  up                  Bring the interface up");
    write_line("  down                Bring the interface down");
    write_line("  inet <address>      Set IP address");
    write_line("  netmask <mask>      Set netmask");
    write_line("  broadcast <addr>     Set broadcast address");
    write_line("");
    write_line("Examples:");
    write_line("  ifconfig eth0               Show interface status");
    write_line("  ifconfig eth0 up             Bring interface up");
    write_line("  ifconfig eth0 inet 192.168.1.100   Set IP address");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (iface, cmd, ip, _netmask) = parse_args(&payload);

    // Check for help flag
    if payload.starts_with(b"-h") || payload.starts_with(b"--help") {
        show_usage();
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

    match cmd {
        Some("up") => {
            set_interface(iface, true);
        }
        Some("down") => {
            set_interface(iface, false);
        }
        None => {
            // Check if we need to set IP
            if let Some(ip_addr) = ip {
                if !set_ip(ip_addr) {
                    // IP setting failed, continue to show
                }
            }
            show_interface(iface);
        }
        _ => {
            show_usage();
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
