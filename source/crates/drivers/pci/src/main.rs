//! PCI bus driver – enumerates devices on the PCI/PCIe bus.
//!
//! On x86_64 we walk the Configuration Space via the legacy I/O ports
//! 0xCF8 (address) and 0xCFC (data). On other architectures we expose
//! the same dispatcher but the actual enumeration is left to the
//! architecture-specific driver (ECAM, MCFG, etc.).
//!
//! The driver publishes each device's `vendor:device` to DS so that
//! loadable drivers (ATA, NET, ...) can claim them.

#![no_std]
#![no_main]
#![allow(dead_code)]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use common::error::Error;
use common::RawMessage;
use common::info;
use servers_common::run_server;

const PCI_ADDR_PORT: u16 = 0xCF8;
const PCI_DATA_PORT: u16 = 0xCFC;

const REQ_READ: u32 = 0x0001;
const REQ_WRITE: u32 = 0x0002;
const REQ_FIRST: u32 = 0x0003;
const REQ_NEXT: u32 = 0x0004;
const REQ_FIND_DEV: u32 = 0x0005;
const REQ_IDS: u32 = 0x0006;
const REQ_RESERVE: u32 = 0x0007;
const ATTR_R32: u32 = 0x0010;
const ATTR_W32: u32 = 0x0011;

/// Last enumerated position (bus, dev, func)
static mut PCI_CURSOR: (u8, u8, u8) = (0, 0, 0);

/// Reserved devices (bus, dev, func) -> bool
static mut PCI_RESERVED: [[u32; 2]; 256] = [[0; 2]; 256];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("pci: pci bus driver starting");
    let _ = libsys::ipc::notify(common::Endpoint::new(0x16)); // DS
    run_server(handle)
}

/// Write a 32-bit value to an I/O port.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn outl(port: u16, val: u32) {
    core::arch::asm!(
        "outl %eax, %dx",
        in("eax") val,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    );
}

/// Read a 32-bit value from an I/O port.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn inl(port: u16) -> u32 {
    let val: u32;
    core::arch::asm!(
        "inl %dx, %eax",
        out("eax") val,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    );
    val
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn outl(_port: u16, _val: u32) {}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn inl(_port: u16) -> u32 { 0xFFFF_FFFF }

/// Build the 32-bit configuration address for a given bus/device/func/reg.
#[inline(always)]
fn pci_conf_addr(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    ((bus as u32) << 16)
        | (((dev & 0x1F) as u32) << 11)
        | (((func & 0x07) as u32) << 8)
        | ((reg & 0xFC) as u32)
        | 0x8000_0000
}

/// Read a 32-bit config register from a PCI device.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn pci_read_config(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    outl(PCI_ADDR_PORT, pci_conf_addr(bus, dev, func, reg));
    inl(PCI_DATA_PORT)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
unsafe fn pci_read_config(_bus: u8, _dev: u8, _func: u8, _reg: u8) -> u32 {
    0xFFFF_FFFF
}

/// Write a 32-bit value to a PCI config register.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn pci_write_config(bus: u8, dev: u8, func: u8, reg: u8, val: u32) {
    outl(PCI_ADDR_PORT, pci_conf_addr(bus, dev, func, reg));
    outl(PCI_DATA_PORT, val);
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
unsafe fn pci_write_config(_bus: u8, _dev: u8, _func: u8, _reg: u8, _val: u32) {}

/// Check if a PCI device exists at the given address.
#[inline(always)]
fn pci_device_exists(id: u32) -> bool {
    id != 0xFFFF_FFFF
}

/// Get the vendor:device ID from config register 0.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn pci_get_ids(bus: u8, dev: u8, func: u8) -> u32 {
    unsafe { pci_read_config(bus, dev, func, 0) }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
fn pci_get_ids(_bus: u8, _dev: u8, _func: u8) -> u32 {
    0xFFFF_FFFF
}

/// Find the next valid PCI device after the cursor.
fn pci_find_next(bus: u8, dev: u8, func: u8) -> Option<(u8, u8, u8)> {
    // Start from the given position and search forward
    let mut b = bus;
    let mut d = dev;
    let mut f = func;

    loop {
        // Check if this device exists
        let id = pci_get_ids(b, d, f);
        if pci_device_exists(id) {
            // Check if it's not a multi-function device that's already been enumerated
            // Skip function 0 if it's a multi-function device
            let header = pci_read_config_safe(b, d, 0, 0x0E);
            let is_multi = (header & 0x80) != 0;

            if f == 0 || is_multi {
                return Some((b, d, f));
            }
        }

        // Advance to next function/device/bus
        f += 1;
        if f >= 8 {
            f = 0;
            d += 1;
        }
        if d >= 32 {
            d = 0;
            b += 1;
        }
        if b >= 255 {
            return None;
        }

        // Check if we've gone past the cursor
        if b < bus || (b == bus && d < dev) || (b == bus && d == dev && f <= func) {
            if b == bus && d == dev && f <= func {
                // Continue past cursor
                f = func + 1;
                if f >= 8 {
                    f = 0;
                    d += 1;
                }
                if d >= 32 {
                    d = 0;
                    b += 1;
                }
            }
        }

        // Simple limit to avoid infinite loops
        if b >= 255 && d >= 32 && f >= 8 {
            return None;
        }
    }
}

/// Safely read PCI config (returns 0xFFFF_FFFF on non-x86).
fn pci_read_config_safe(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    {
        unsafe { pci_read_config(bus, dev, func, reg) }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    {
        let _ = (bus, dev, func, reg);
        0xFFFF_FFFF
    }
}

/// Save cursor position.
fn save_cursor(bus: u8, dev: u8, func: u8) {
    unsafe { PCI_CURSOR = (bus, dev, func); }
}

/// Reserve a device (mark as in use).
fn reserve_device(bus: u8, dev: u8, func: u8) -> bool {
    let key = ((bus as u32) << 16) | ((dev as u32) << 8) | (func as u32);
    let idx = (key % 256) as usize;
    let bit = ((key / 256) % 32) as u8;

    unsafe {
        let word = PCI_RESERVED[idx][0];
        PCI_RESERVED[idx][0] = word | (1 << bit);
    }
    true
}

/// Check if a device is reserved.
fn is_reserved(bus: u8, dev: u8, func: u8) -> bool {
    let key = ((bus as u32) << 16) | ((dev as u32) << 8) | (func as u32);
    let idx = (key % 256) as usize;
    let bit = ((key / 256) % 32) as u8;

    unsafe {
        let word = PCI_RESERVED[idx][0];
        (word & (1 << bit)) != 0
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        REQ_READ => {
            // Read arbitrary PCI config register
            let bus = msg.get_u32(4) as u8;
            let dev = msg.get_u32(8) as u8;
            let func = msg.get_u32(12) as u8;
            let reg = msg.get_u32(16) as u8;
            let val = pci_read_config_safe(bus, dev, func, reg);
            reply.set_m_type(REQ_READ);
            reply.set_u32(4, val);
        }
        REQ_WRITE => {
            // Write arbitrary PCI config register (x86 ports only; other
            // architectures reach the kernel PCI backend directly).
            #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
            {
                let bus = msg.get_u32(4) as u8;
                let dev = msg.get_u32(8) as u8;
                let func = msg.get_u32(12) as u8;
                let reg = msg.get_u32(16) as u8;
                let val = msg.get_u32(20);
                unsafe { pci_write_config(bus, dev, func, reg, val); }
            }
            reply.set_m_type(REQ_WRITE);
            reply.set_u32(4, 0);
        }
        REQ_FIRST => {
            // Find the first valid device
            #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
            let (found, result_bus, result_dev, result_func, result_id) = {
                let mut found = false;
                let mut result_bus = 0u8;
                let mut result_dev = 0u8;
                let mut result_func = 0u8;
                let mut result_id = 0u32;

                for bus in 0u8..255 {
                    for dev in 0u8..32 {
                        let id = pci_get_ids(bus, dev, 0);
                        if pci_device_exists(id) {
                            found = true;
                            result_bus = bus;
                            result_dev = dev;
                            result_func = 0;
                            result_id = id;
                            break;
                        }
                    }
                    if found {
                        break;
                    }
                }
                (found, result_bus, result_dev, result_func, result_id)
            };
            #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
            let (found, result_bus, result_dev, result_func, result_id) =
                (false, 0u8, 0u8, 0u8, 0u32);

            reply.set_m_type(REQ_FIRST);
            reply.set_u32(4, result_bus as u32);
            reply.set_u32(8, result_dev as u32);
            reply.set_u32(12, result_func as u32);
            reply.set_u32(16, result_id);
            reply.set_u32(20, if found { 1 } else { 0 });
        }
        REQ_NEXT => {
            // Return next device after cursor, update cursor
            let (cursor_bus, cursor_dev, cursor_func) = unsafe { PCI_CURSOR };

            let (next_bus, next_dev, next_func, next_id, found) =
                if let Some((b, d, f)) = pci_find_next(cursor_bus, cursor_dev, cursor_func) {
                    let id = pci_get_ids(b, d, f);
                    (b, d, f, id, true)
                } else {
                    (0, 0, 0, 0xFFFF_FFFF, false)
                };

            // Update cursor
            if found {
                let next = pci_find_next(next_bus, next_dev, next_func + 1);
                if let Some((nb, nd, nf)) = next {
                    save_cursor(nb, nd, nf);
                } else {
                    // Wrap around or reset
                    save_cursor(0, 0, 0);
                }
            }

            reply.set_m_type(REQ_NEXT);
            reply.set_u32(4, next_bus as u32);
            reply.set_u32(8, next_dev as u32);
            reply.set_u32(12, next_func as u32);
            reply.set_u32(16, next_id);
            reply.set_u32(20, if found { 1 } else { 0 });
        }
        REQ_FIND_DEV => {
            // Find a specific vendor:device combination
            #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
            let (found, result_bus, result_dev, result_func) = {
                let vendor = msg.get_u32(4) as u16;
                let device = msg.get_u32(8) as u16;

                let mut found = false;
                let mut result_bus = 0u8;
                let mut result_dev = 0u8;
                let mut result_func = 0u8;

                'search: for bus in 0u8..255 {
                    for dev in 0u8..32 {
                        for func in 0u8..8 {
                            let id = pci_get_ids(bus, dev, func);
                            if pci_device_exists(id) {
                                let vid = (id & 0xFFFF) as u16;
                                let did = ((id >> 16) & 0xFFFF) as u16;
                                if vid == vendor && did == device {
                                    found = true;
                                    result_bus = bus;
                                    result_dev = dev;
                                    result_func = func;
                                    break 'search;
                                }
                            }
                            // Skip other functions if not multi-function
                            if func == 0 {
                                let header = pci_read_config_safe(bus, dev, 0, 0x0E);
                                if header & 0x80 == 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
                (found, result_bus, result_dev, result_func)
            };
            #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
            let (found, result_bus, result_dev, result_func) = (false, 0u8, 0u8, 0u8);

            reply.set_m_type(REQ_FIND_DEV);
            reply.set_u32(4, result_bus as u32);
            reply.set_u32(8, result_dev as u32);
            reply.set_u32(12, result_func as u32);
            reply.set_u32(16, if found { 1 } else { 0 });
        }
        REQ_IDS => {
            // Get vendor and device ID for a specific location
            let bus = msg.get_u32(4) as u8;
            let dev = msg.get_u32(8) as u8;
            let func = msg.get_u32(12) as u8;
            let ids = pci_get_ids(bus, dev, func);

            reply.set_m_type(REQ_IDS);
            reply.set_u32(4, ids);
            // Also return subsystem IDs in bytes 8-12
            let sub_ids = pci_read_config_safe(bus, dev, func, 0x2C);
            reply.set_u32(8, sub_ids);
        }
        REQ_RESERVE => {
            // Reserve a device
            let bus = msg.get_u32(4) as u8;
            let dev = msg.get_u32(8) as u8;
            let func = msg.get_u32(12) as u8;
            let reserved = reserve_device(bus, dev, func);

            reply.set_m_type(REQ_RESERVE);
            reply.set_u32(4, if reserved { 0 } else { Error::Busy.errno() as u32 });
        }
        ATTR_R32 => {
            // Read a 32-bit BAR register
            let bus = msg.get_u32(4) as u8;
            let dev = msg.get_u32(8) as u8;
            let func = msg.get_u32(12) as u8;
            let bar_idx = msg.get_u32(16); // 0-5 for BAR0-BAR5

            let reg = 0x10 + (bar_idx * 4) as u8;
            let val = pci_read_config_safe(bus, dev, func, reg);

            reply.set_m_type(ATTR_R32);
            reply.set_u32(4, val);
        }
        ATTR_W32 => {
            // Write a 32-bit BAR register (x86 ports only; other
            // architectures reach the kernel PCI backend directly).
            #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
            {
                let bus = msg.get_u32(4) as u8;
                let dev = msg.get_u32(8) as u8;
                let func = msg.get_u32(12) as u8;
                let bar_idx = msg.get_u32(16);
                let val = msg.get_u32(20);

                let reg = 0x10 + (bar_idx * 4) as u8;
                unsafe { pci_write_config(bus, dev, func, reg, val); }
            }

            reply.set_m_type(ATTR_W32);
            reply.set_u32(4, 0);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}
