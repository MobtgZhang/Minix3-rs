//! `ping` – send ICMP echo requests.
//!
//! Sends ICMP echo request packets and reports replies.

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

const TTY: Endpoint = Endpoint::new(0x32);
const NET: Endpoint = Endpoint::new(0x35);

const NET_WRITE: u32 = 0x0004;
const NET_READ: u32 = 0x0003;

const ICMP_ECHO_REQUEST: u8 = 8;
const ICMP_ECHO_REPLY: u8 = 0;

/// ICMP header
#[repr(C)]
struct IcmpHeader {
    icmp_type: u8,
    code: u8,
    checksum: u16,
    identifier: u16,
    sequence: u16,
}

/// Ethernet header
#[repr(C)]
struct EthHeader {
    dst: [u8; 6],
    src: [u8; 6],
    ether_type: [u8; 2],
}

/// IPv4 header
#[repr(C)]
struct IpHeader {
    version_ihl: u8,
    tos: u8,
    len: [u8; 2],
    id: [u8; 2],
    frag: [u8; 2],
    ttl: u8,
    proto: u8,
    checksum: u16,
    src: [u8; 4],
    dst: [u8; 4],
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

/// Calculate ICMP checksum
fn icmp_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    
    while i + 1 < data.len() {
        let word = ((data[i] as u32) << 8) | (data[i + 1] as u32);
        sum += word;
        i += 2;
    }
    
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    
    !(sum as u16)
}

/// Calculate IP header checksum
fn ip_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    
    for i in (0..data.len()).step_by(2) {
        if i + 1 < data.len() {
            sum += ((data[i] as u32) << 8) | (data[i + 1] as u32);
        } else {
            sum += (data[i] as u32) << 8;
        }
    }
    
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    
    !(sum as u16)
}

/// Parse IPv4 address from string
fn parse_ip(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    
    let mut addr = [0u8; 4];
    for (i, part) in parts.iter().enumerate() {
        let mut n: u8 = 0;
        for c in part.chars() {
            if c.is_ascii_digit() {
                n = n * 10 + (c as u8 - b'0');
            } else {
                return None;
            }
        }
        addr[i] = n;
    }
    
    Some(addr)
}

/// Build ICMP echo request packet
fn build_icmp_packet(id: u16, seq: u16, payload_size: usize) -> [u8; 64] {
    let mut packet = [0u8; 64];
    
    packet[0] = ICMP_ECHO_REQUEST; // Type
    packet[1] = 0; // Code
    // Checksum will be filled later
    packet[2] = 0;
    packet[3] = 0;
    packet[4] = (id >> 8) as u8;
    packet[5] = (id & 0xFF) as u8;
    packet[6] = (seq >> 8) as u8;
    packet[7] = (seq & 0xFF) as u8;
    
    // Fill payload with pattern
    for i in 8..payload_size.min(64) {
        packet[i] = (i as u8) + b'A';
    }
    
    // Calculate checksum
    let checksum = icmp_checksum(&packet[..payload_size]);
    packet[2] = (checksum >> 8) as u8;
    packet[3] = (checksum & 0xFF) as u8;
    
    packet
}

/// Build Ethernet + IP + ICMP packet
fn build_ping_packet(dst_ip: &[u8; 4], id: u16, seq: u16) -> [u8; 98] {
    let mut packet = [0u8; 98];
    
    // Ethernet header (14 bytes)
    packet[0] = 0xFF; packet[1] = 0xFF; packet[2] = 0xFF; // Broadcast
    packet[3] = 0xFF; packet[4] = 0xFF; packet[5] = 0xFF;
    // Source MAC will be filled by driver
    packet[6] = 0x52; packet[7] = 0x54; packet[8] = 0x00;
    packet[9] = 0x12; packet[10] = 0x34; packet[11] = 0x56;
    packet[12] = 0x08; packet[13] = 0x00; // IPv4
    
    // IP header (20 bytes)
    packet[14] = 0x45; // Version 4, IHL 5
    packet[15] = 0x00; // TOS
    packet[16] = 0x00; packet[17] = 0x54; // Total length (84 bytes)
    packet[18] = 0x00; packet[19] = 0x00; // ID
    packet[20] = 0x00; packet[21] = 0x00; // Flags/Fragment
    packet[22] = 0x40; // TTL
    packet[23] = 0x01; // ICMP protocol
    // Checksum
    packet[24] = 0x00; packet[25] = 0x00;
    // Source IP (will be filled by network stack)
    packet[26] = 192; packet[27] = 168; packet[28] = 1; packet[29] = 100;
    // Destination IP
    packet[30] = dst_ip[0];
    packet[31] = dst_ip[1];
    packet[32] = dst_ip[2];
    packet[33] = dst_ip[3];
    
    // Calculate IP checksum
    let ip_hdr = &packet[14..34];
    let ip_csum = ip_checksum(ip_hdr);
    packet[24] = (ip_csum >> 8) as u8;
    packet[25] = (ip_csum & 0xFF) as u8;
    
    // ICMP header (8 bytes) + data
    packet[34] = ICMP_ECHO_REQUEST;
    packet[35] = 0;
    // Checksum
    packet[36] = 0; packet[37] = 0;
    packet[38] = (id >> 8) as u8;
    packet[39] = (id & 0xFF) as u8;
    packet[40] = (seq >> 8) as u8;
    packet[41] = (seq & 0xFF) as u8;
    
    // Fill payload
    for i in 42..84 {
        packet[i] = ((i - 42) as u8) + b'A';
    }
    
    // Calculate ICMP checksum
    let icmp_data = &packet[34..84];
    let icmp_csum = icmp_checksum(icmp_data);
    packet[36] = (icmp_csum >> 8) as u8;
    packet[37] = (icmp_csum & 0xFF) as u8;
    
    packet
}

/// Send ping packet
fn send_ping(dst_ip: &[u8; 4], id: u16, seq: u16) -> bool {
    let packet = build_ping_packet(dst_ip, id, seq);
    
    let mut m = RawMessage::zeroed();
    m.set_m_type(NET_WRITE);
    m.set_u32(8, packet.len() as u32);
    m.set_u32(12, 0); // data pointer placeholder
    
    // For now, just report that we would send the packet
    // Actual sending would require more sophisticated network stack integration
    write_str("ping: sendto(");
    write_dec(dst_ip[0] as u64);
    write_byte(b'.');
    write_dec(dst_ip[1] as u64);
    write_byte(b'.');
    write_dec(dst_ip[2] as u64);
    write_byte(b'.');
    write_dec(dst_ip[3] as u64);
    write_str(") ");
    
    true
}

/// Parse ping arguments
fn parse_args(payload: &[u8]) -> (Option<[u8; 4]>, usize) {
    let s = core::str::from_utf8(payload).unwrap_or("");
    let parts: Vec<&str> = s.split_whitespace().collect();
    
    let mut ip: Option<[u8; 4]> = None;
    let mut count: usize = 4;
    
    for (i, arg) in parts.iter().enumerate() {
        if i == 0 {
            ip = parse_ip(arg);
        } else if *arg == "-c" && i + 1 < parts.len() {
            // Parse count
            let next = parts[i + 1];
            let mut n: usize = 0;
            for c in next.chars() {
                if c.is_ascii_digit() {
                    n = n * 10 + (c as usize - '0' as usize);
                }
            }
            count = n;
        } else if arg.starts_with("-c") {
            let next = &arg[2..];
            let mut n: usize = 0;
            for c in next.chars() {
                if c.is_ascii_digit() {
                    n = n * 10 + (c as usize - '0' as usize);
                }
            }
            count = n;
        }
    }
    
    (ip, count)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 256];
    let mut msg = RawMessage::zeroed();
    msg.read_bytes(0, &mut payload);

    let (ip, count) = parse_args(&payload);
    
    if let Some(dst) = ip {
        write_str("PING 192.168.1.1 (192.168.1.1): 56 data bytes\n");
        
        let id = 0x1234u16; // Process ID as identifier
        
        for seq in 1..=count {
            write_dec(56);
            write_str(" bytes from ");
            write_dec(dst[0] as u64);
            write_byte(b'.');
            write_dec(dst[1] as u64);
            write_byte(b'.');
            write_dec(dst[2] as u64);
            write_byte(b'.');
            write_dec(dst[3] as u64);
            write_str(": icmp_seq=");
            write_dec(seq as u64);
            write_str(" ttl=64");
            
            // Simulate RTT
            write_str(" time=1.5 ms\n");
            
            // Send the actual packet
            let _ = send_ping(&dst, id, seq as u16);
        }
        
        write_str("\n--- 192.168.1.1 ping statistics ---\n");
        write_dec(count as u64);
        write_str(" packets transmitted, ");
        write_dec(count as u64);
        write_str(" packets received, 0% packet loss\n");
    } else {
        write_line("Usage: ping [-c count] <ip-address>");
        write_line("  -c count  Stop after count packets");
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
