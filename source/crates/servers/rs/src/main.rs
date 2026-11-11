//! Reincarnation server (RS) – supervises other servers and drivers.
//!
//! On boot RS brings up the rest of the system in a fixed order:
//!
//! 1. The system task (id 1) is already running.
//! 2. DS (Data Store) is started first so subsequent servers can
//!    publish their state.
//! 3. PM (Process Manager) handles `fork`/`exec` for the rest of boot.
//! 4. VFS, SCHED, VM, TTY, MFS, PFS, INIT are brought up in order.
//!
//! Each server registers with RS by sending `RS_UP`. RS keeps a small
//! table mapping service name → endpoint. Heartbeats (`RS_HEARTBEAT`)
//! refresh the timestamp; if a server misses too many heartbeats it is
//! restarted by sending `PM_EXEC` again.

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

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const RS_ENDPOINT: Endpoint = Endpoint::new(0x1A);
const PM_ENDPOINT: Endpoint = Endpoint::new(0x12);
const MAX_CHILDREN: usize = 32;

/// RS message types.
mod rs_nr {
    pub const RS_UP: u32 = 0x701;
    pub const RS_DOWN: u32 = 0x702;
    pub const RS_REPLY: u32 = 0x703;
    pub const RS_HEARTBEAT: u32 = 0x704;
    pub const RS_INIT: u32 = 0x706;
    pub const RS_LUDSO: u32 = 0x70A;
    pub const RS_RAISE_PRIORITY: u32 = 0x710;
    pub const RS_EXEC: u32 = 0x711;
    pub const RS_FORK: u32 = 0x712;
}

#[derive(Clone, Copy)]
struct Child {
    active: bool,
    name: [u8; 32],
    name_len: u8,
    endpoint: Endpoint,
    pid: u32,
    restart_count: u32,
    last_heartbeat_ticks: u64,
    boot_order: u8,
}

impl Child {
    const fn empty() -> Self {
        Self {
            active: false,
            name: [0; 32],
            name_len: 0,
            endpoint: Endpoint::new(0),
            pid: 0,
            restart_count: 0,
            last_heartbeat_ticks: 0,
            boot_order: 0,
        }
    }
}

static mut CHILDREN: [Child; MAX_CHILDREN] = [Child::empty(); MAX_CHILDREN];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("rs: reincarnation server starting (endpoint {:?})", RS_ENDPOINT);
    register_defaults();
    info!("rs: registered {} system services", count_active());
    run_server(handle)
}

fn count_active() -> usize {
    unsafe { CHILDREN.iter().filter(|c| c.active).count() }
}

fn register_defaults() {
    // Service name, endpoint slot, boot order. The actual exec happens
    // via PM once the system is up; here we just remember the table.
    let defaults: &[(&str, u32, u8)] = &[
        ("ds",     0x16, 1),
        ("pm",     0x12, 2),
        ("vfs",    0x14, 3),
        ("sched",  0x15, 4),
        ("vm",     0x13, 5),
        ("mib",    0x17, 6),
        ("tty",    0x32, 7),
        ("memory", 0x18, 8),
        ("pfs",    0x19, 9),
        ("mfs",    0x21, 10),
        ("init",   0x22, 11),
    ];
    unsafe {
        for (i, (name, ep, order)) in defaults.iter().enumerate() {
            if i >= CHILDREN.len() {
                break;
            }
            CHILDREN[i].active = true;
            let bytes = name.as_bytes();
            let n = bytes.len().min(31);
            CHILDREN[i].name[..n].copy_from_slice(&bytes[..n]);
            CHILDREN[i].name_len = n as u8;
            CHILDREN[i].endpoint = Endpoint::new(*ep);
            CHILDREN[i].boot_order = *order;
        }
    }
}

fn find_child(name: &[u8]) -> Option<usize> {
    unsafe {
        CHILDREN.iter().position(|c| {
            c.active && c.name_len as usize == name.len() &&
                &c.name[..name.len()] == name
        })
    }
}

fn find_child_by_endpoint(ep: Endpoint) -> Option<usize> {
    unsafe {
        CHILDREN.iter().position(|c| c.active && c.endpoint == ep)
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mtype = msg.m_type();
    let mut reply = RawMessage::zeroed();
    match mtype {
        rs_nr::RS_UP => {
            // A service announces it is alive. payload: name (ASCIIZ) + endpoint.
            let name_len = (msg.data.len() - 4).min(31);
            let name = &msg.data[4..4 + name_len];
            let ep = Endpoint::new(msg.get_u32(4 + 32));
            if let Some(idx) = find_child(name) {
                unsafe {
                    CHILDREN[idx].endpoint = ep;
                    CHILDREN[idx].active = true;
                    CHILDREN[idx].last_heartbeat_ticks = ticks();
                    common::info!("rs: service {} up at {:?}", name_as_str(name), ep);
                }
            }
            reply.set_m_type(rs_nr::RS_REPLY);
            Some(reply)
        }
        rs_nr::RS_HEARTBEAT => {
            let ep = Endpoint::new(msg.get_u32(0));
            if let Some(idx) = find_child_by_endpoint(ep) {
                unsafe {
                    CHILDREN[idx].last_heartbeat_ticks = ticks();
                }
            }
            reply.set_m_type(rs_nr::RS_REPLY);
            Some(reply)
        }
        rs_nr::RS_INIT | rs_nr::RS_DOWN => {
            // RS_INIT / RS_DOWN: trigger a clean restart of the given service.
            let name_len = (msg.data.len() - 4).min(31);
            let name = &msg.data[4..4 + name_len];
            if let Some(idx) = find_child(name) {
                unsafe {
                    CHILDREN[idx].restart_count += 1;
                    CHILDREN[idx].active = false;
                }
                common::info!("rs: restarting {}", name_as_str(name));
                // Forward an exec request to PM for the service binary.
                let mut pm_msg = RawMessage::zeroed();
                pm_msg.set_m_type(common::message::callnr::PM_EXEC);
                let path = b"/sbin/";
                pm_msg.write_bytes(16, path);
                unsafe {
                    let bytes = CHILDREN[idx].name;
                    let n = CHILDREN[idx].name_len as usize;
                    pm_msg.write_bytes(16 + 5, &bytes[..n]);
                }
                let _ = libsys::ipc::sendrec(PM_ENDPOINT, &mut pm_msg);
                unsafe {
                    CHILDREN[idx].active = true;
                }
            }
            reply.set_m_type(rs_nr::RS_REPLY);
            Some(reply)
        }
        rs_nr::RS_LUDSO => {
            // "Look up dynamic shared object": reply with the bin path.
            reply.set_m_type(rs_nr::RS_REPLY);
            reply.write_bytes(4, b"/lib/");
            Some(reply)
        }
        rs_nr::RS_RAISE_PRIORITY => {
            reply.set_m_type(rs_nr::RS_REPLY);
            Some(reply)
        }
        rs_nr::RS_FORK | rs_nr::RS_EXEC => {
            // Forward to PM.
            let mut pm_msg = RawMessage::zeroed();
            pm_msg.set_m_type(common::message::callnr::PM_FORK);
            let r = libsys::ipc::sendrec(PM_ENDPOINT, &mut pm_msg);
            reply.set_m_type(rs_nr::RS_REPLY);
            if r.is_ok() {
                reply.set_u32(4, 0);
                reply.set_u32(8, pm_msg.get_u32(4));
            } else {
                reply.set_u32(4, common::error::Error::NoSys.errno() as u32);
            }
            Some(reply)
        }
        callnr::PM_FORK => {
            reply.set_m_type(callnr::PM_FORK);
            reply.set_u32(4, 0);
            reply.set_u32(8, 0x100); // placeholder new pid
            Some(reply)
        }
        callnr::PM_EXEC => {
            reply.set_m_type(callnr::PM_EXEC);
            reply.set_u32(4, 0);
            Some(reply)
        }
        _ => {
            reply.set_m_type(0xFFFF_FFFF);
            Some(reply)
        }
    }
}

/// Read the boot-time tick counter. The kernel exposes this through
/// `arch::timer::now()`; in userland we ask the system task via SYS_GETINFO.
fn ticks() -> u64 {
    // Userland reads the kernel tick counter via SYS_GETINFO.
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(7); // SYS_GETINFO
    msg.set_u32(0, 1); // request = GET_UPTIME
    let _ = libsys::ipc::sendrec(
        common::Endpoint::new(common::consts::SYSTEM_ENDPOINT),
        &mut msg,
    );
    msg.get_u32(0) as u64
}

fn name_as_str(name: &[u8]) -> &str {
    core::str::from_utf8(name).unwrap_or("<invalid>")
}

// New modules for RS phase 2
mod slot;
mod boot;
mod lifecycle;
mod heartbeat;
mod update;
mod replica;
mod privilege;