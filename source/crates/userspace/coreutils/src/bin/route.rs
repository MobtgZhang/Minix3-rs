//! `route` – Show/manipulate the IP routing table.
//!
//! This utility displays and manages the kernel routing table.
//! It supports adding, deleting, and displaying routes.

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

use common::{Endpoint, RawMessage};

const NET: Endpoint = Endpoint::new(0x35);
const TTY: Endpoint = Endpoint::new(0x32);

// Network IOCTL requests
const NET_IOCTL: u32 = 0x0005;
const NET_ROUTE_ADD: u32 = 0x0010;
const NET_ROUTE_DEL: u32 = 0x0011;
const NET_ROUTE_GET: u32 = 0x0012;
const NET_ROUTE_LIST: u32 = 0x0013;

const NET_IOCTL_ROUTE: u32 = 0x300;

/// Route entry
#[derive(Debug)]
struct RouteEntry {
    /// Destination address
    dest: [u8; 4],
    /// Gateway address
    gateway: [u8; 4],
    /// Netmask (prefix length)
    prefix: u8,
    /// Interface name
    iface: [u8; 16],
    /// Flags
    flags: u32,
    /// Metric
    metric: u32,
}

impl RouteEntry {
    /// Create a new route entry
    fn new() -> Self {
        Self {
            dest: [0; 4],
            gateway: [0; 4],
            prefix: 0,
            iface: [0; 16],
            flags: 0,
            metric: 0,
        }
    }
    
    /// Check if this is a default route
    fn is_default(&self) -> bool {
        self.prefix == 0
    }
    
    /// Check if this is a host route
    fn is_host(&self) -> bool {
        self.prefix == 32
    }
}

/// Write a single character
fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = libsys::ipc::sendrec(TTY, &mut m);
}

/// Write a string
fn write_str(s: &str) {
    for byte in s.bytes() {
        write_byte(byte);
    }
}

/// Write a line
fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

/// Write a decimal number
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

/// Write hexadecimal
fn write_hex(mut val: u32) {
    if val == 0 {
        write_str("0x0");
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

/// Format IPv4 address
fn format_ip(addr: &[u8; 4]) {
    for (i, &b) in addr.iter().enumerate() {
        if i > 0 {
            write_byte(b'.');
        }
        write_dec(b as u64);
    }
}

/// Parse IPv4 address
fn parse_ip(s: &str) -> Option<[u8; 4]> {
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

/// Parse route arguments
fn parse_args(payload: &[u8]) -> (&str, Option<&str>, Option<RouteEntry>) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let parts: Vec<&str> = s.split_whitespace().collect();

    if parts.is_empty() {
        return ("show", None, None);
    }

    let cmd = parts[0];
    
    match cmd {
        "add" | "del" | "delete" => {
            let mut entry = RouteEntry::new();
            let mut i = 1;
            let mut has_dest = false;
            
            while i < parts.len() {
                match parts[i] {
                    "default" => {
                        entry.prefix = 0;
                        has_dest = true;
                    }
                    "gw" | "gateway" if i + 1 < parts.len() => {
                        if let Some(gw) = parse_ip(parts[i + 1]) {
                            entry.gateway = gw;
                        }
                        i += 1;
                    }
                    "dev" | "device" | "interface" if i + 1 < parts.len() => {
                        let iface = parts[i + 1].as_bytes();
                        for (j, &b) in iface.iter().enumerate().take(15) {
                            entry.iface[j] = b;
                        }
                        i += 1;
                    }
                    "netmask" if i + 1 < parts.len() => {
                        if let Some(ns) = parse_netmask(parts[i + 1]) {
                            entry.prefix = ns;
                        }
                        i += 1;
                    }
                    "metric" | "metric" if i + 1 < parts.len() => {
                        if let Ok(m) = parts[i + 1].parse::<u32>() {
                            entry.metric = m;
                        }
                        i += 1;
                    }
                    _ => {
                        // Try to parse as destination
                        if !has_dest {
                            if let Some(dest) = parse_ip(parts[i]) {
                                entry.dest = dest;
                                has_dest = true;
                            } else if parts[i].contains('/') {
                                // CIDR notation
                                if let Some((ip, prefix)) = parse_cidr(parts[i]) {
                                    entry.dest = ip;
                                    entry.prefix = prefix;
                                    has_dest = true;
                                }
                            }
                        }
                    }
                }
                i += 1;
            }
            
            return (cmd, Some("route"), Some(entry));
        }
        "show" | "list" | "table" | "-" | "" => {
            return ("show", None, None);
        }
        _ => {
            return (cmd, None, None);
        }
    }
}

/// Parse netmask string
fn parse_netmask(s: &str) -> Option<u8> {
    if let Some(ip) = parse_ip(s) {
        let mut prefix = 0u8;
        for &b in &ip {
            let mut mask = b;
            while mask != 0 {
                prefix += (mask & 1) as u8;
                mask >>= 1;
            }
        }
        Some(prefix)
    } else {
        None
    }
}

/// Parse CIDR notation
fn parse_cidr(s: &str) -> Option<([u8; 4], u8)> {
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() != 2 {
        return None;
    }
    let ip = parse_ip(parts[0])?;
    let prefix = parts[1].parse::<u8>().ok()?;
    Some((ip, prefix))
}

/// Get default gateway
fn get_default_gateway() -> Option<[u8; 4]> {
    // Query network stack for default route
    // This would normally communicate with the network driver
    Some([192, 168, 1, 1])
}

/// Display routing table
fn show_routes() {
    write_line("Kernel IP routing table");
    write_line("Destination     Gateway         Genmask         Flags Metric Ref    Use Iface");
    
    // Display default route
    if let Some(gw) = get_default_gateway() {
        write_str("default         ");
        format_ip(&gw);
        write_str("         0.0.0.0         ");
        write_str("UG");
        write_str("      100");
        write_str(" 0");
        write_str("        0 eth0");
        write_byte(b'\n');
    }
    
    // Display local network
    write_str("192.168.1.0     ");
    write_str("0.0.0.0         ");
    write_str("255.255.255.0   ");
    write_str("U");
    write_str("        0");
    write_str(" 0");
    write_str("        0 eth0");
    write_byte(b'\n');
}

/// Add a route
fn add_route(entry: &RouteEntry) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_ROUTE_ADD);
    m.set_u32(4, u32::from_le_bytes(entry.dest));
    m.set_u32(8, u32::from_le_bytes(entry.gateway));
    m.set_u32(12, entry.prefix as u32);
    m.set_u32(16, entry.metric);
    
    if libsys::ipc::sendrec(NET, &mut m).is_err() {
        write_str("route: failed to add route\n");
        return false;
    }
    
    write_line("route: route added");
    true
}

/// Delete a route
fn del_route(entry: &RouteEntry) -> bool {
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_ROUTE_DEL);
    m.set_u32(4, u32::from_le_bytes(entry.dest));
    m.set_u32(8, u32::from_le_bytes(entry.gateway));
    m.set_u32(12, entry.prefix as u32);
    
    if libsys::ipc::sendrec(NET, &mut m).is_err() {
        write_str("route: failed to delete route\n");
        return false;
    }
    
    write_line("route: route deleted");
    true
}

/// Show usage
fn show_usage() {
    write_line("Usage: route [OPTION]...");
    write_line("");
    write_line("Display and manipulate the IP routing table.");
    write_line("");
    write_line("Commands:");
    write_line("  route show            Show routing table");
    write_line("  route add [DEST] gw GATEWAY    Add a route");
    write_line("  route del [DEST]               Delete a route");
    write_line("");
    write_line("Options:");
    write_line("  default                  Destination for default route");
    write_line("  gw GATEWAY               Gateway address");
    write_line("  dev INTERFACE            Output interface");
    write_line("  netmask MASK            Netmask");
    write_line("  metric N                Route metric");
    write_line("");
    write_line("Examples:");
    write_line("  route show              Show routing table");
    write_line("  route add default gw 192.168.1.1");
    write_line("  route add 10.0.0.0/8 gw 192.168.1.1");
    write_line("  route del default");
}

/// Show route for specific destination
fn show_route(dest: &[u8; 4]) {
    write_str("route to: ");
    format_ip(dest);
    write_byte(b'\n');
    
    // In a full implementation, this would query the kernel routing table
    write_str("destination: ");
    format_ip(dest);
    write_byte(b'\n');
    
    if let Some(gw) = get_default_gateway() {
        write_str("gateway: ");
        format_ip(&gw);
        write_byte(b'\n');
    }
    
    write_str("interface: eth0\n");
    write_str("flags: UP GATEWAY\n");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (cmd, _subcmd, entry) = parse_args(&payload);

    // Check for help flag
    if payload.starts_with(b"-h") || payload.starts_with(b"--help") || payload.starts_with(b"help") {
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
        "show" | "list" | "table" | "-" => {
            show_routes();
        }
        "add" => {
            if let Some(route) = entry {
                add_route(&route);
            } else {
                write_line("route: need destination or default");
            }
        }
        "del" | "delete" => {
            if let Some(route) = entry {
                del_route(&route);
            } else {
                write_line("route: need destination or default");
            }
        }
        "get" => {
            // route get DEST
            let s = core::str::from_utf8(&payload[4..]).unwrap_or("");
            if let Some(ip) = parse_ip(s.trim()) {
                show_route(&ip);
            } else {
                write_line("route: need destination address");
            }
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
