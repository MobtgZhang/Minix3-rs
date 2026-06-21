//! IPC helper routines for userland servers and drivers.
//!
//! The actual kernel transition goes through [`arch::current::userland`]:
//! * x86_64 emits `SYSCALL` with the call number in RAX and a pointer to
//!   the argument array in RDI.
//! * RISC-V emits `ECALL`.
//! * aarch64 emits `SVC #0`.
//! * loongarch64 emits `syscall`.
//!
//! Every routine here packs the destination endpoint, the message pointer
//! and the caller's endpoint into the syscall ABI.

#![no_std]

use common::consts::MSG_SIZE;
use common::error::{Error, Result};
use common::{Endpoint, RawMessage};

use crate::syscall::kc;

/// Where the kernel stores our process endpoint. The first time we ask
/// the kernel via `SYS_GETINFO`, we cache the result here.
static mut SELF_EP: Option<Endpoint> = None;

fn self_endpoint() -> Endpoint {
    unsafe {
        if let Some(ep) = SELF_EP {
            return ep;
        }
        let ep = match crate::syscall::sys_getepinfo(Endpoint::new(0)) {
            Ok((ep, _flags)) => Endpoint::new(ep),
            Err(_) => Endpoint::new(0),
        };
        SELF_EP = Some(ep);
        ep
    }
}

/// Internal helper: perform a SYS_SEND.
unsafe fn do_send(dest: Endpoint, msg: &RawMessage) -> i32 {
    let caller = self_endpoint().0 as u64;
    let args = [
        dest.0 as u64,
        msg as *const RawMessage as u64,
        caller,
        0,
        0,
        0,
    ];
    unsafe { arch::current::userland::syscall(kc::SYS_SEND, args.as_ptr()) }
}

/// Internal helper: perform a SYS_RECEIVE.
unsafe fn do_receive(src: Endpoint, msg: &mut RawMessage) -> i32 {
    let caller = self_endpoint().0 as u64;
    let args = [
        src.0 as u64,
        msg as *mut RawMessage as u64,
        caller,
        0,
        0,
        0,
    ];
    unsafe { arch::current::userland::syscall(kc::SYS_RECEIVE, args.as_ptr()) }
}

/// Internal helper: perform a SYS_SENDREC.
unsafe fn do_sendrec(dest: Endpoint, msg: &mut RawMessage) -> i32 {
    let caller = self_endpoint().0 as u64;
    let args = [
        dest.0 as u64,
        msg as *mut RawMessage as u64,
        caller,
        0,
        0,
        0,
    ];
    unsafe { arch::current::userland::syscall(kc::SYS_SENDREC, args.as_ptr()) }
}

/// Send a message to `dest` (blocking).
pub fn send(dest: Endpoint, msg: &RawMessage) -> Result<()> {
    let r = unsafe { do_send(dest, msg) };
    if r < 0 {
        return Err(Error::from_errno(r));
    }
    Ok(())
}

/// Receive a message from `src` (blocking). If `src` is ANY, accept from anyone.
pub fn receive(src: Endpoint, msg: &mut RawMessage) -> Result<()> {
    let r = unsafe { do_receive(src, msg) };
    if r < 0 {
        return Err(Error::from_errno(r));
    }
    Ok(())
}

/// Send and then receive (combined).
pub fn sendrec(dest: Endpoint, msg: &mut RawMessage) -> Result<()> {
    let r = unsafe { do_sendrec(dest, msg) };
    if r < 0 {
        return Err(Error::from_errno(r));
    }
    Ok(())
}

/// Asynchronous send – does not block and does not wait for a reply.
pub fn sendnb(dest: Endpoint, msg: &RawMessage) -> Result<()> {
    let caller = self_endpoint().0 as u64;
    let args = [
        dest.0 as u64,
        msg as *const RawMessage as u64,
        caller,
        0,
        0,
        0,
    ];
    let r = unsafe { arch::current::userland::syscall(kc::SYS_SENDNB, args.as_ptr()) };
    if r < 0 {
        return Err(Error::from_errno(r));
    }
    Ok(())
}

/// Send a notification to `dest` with no payload.
pub fn notify(dest: Endpoint) -> Result<()> {
    let args = [dest.0 as u64, 0, 0, 0, 0, 0];
    let r = unsafe { arch::current::userland::syscall(kc::SYS_NOTIFY, args.as_ptr()) };
    if r < 0 {
        return Err(Error::from_errno(r));
    }
    Ok(())
}

/// Encode a 56-byte payload (excluding m_type) into a message.
pub fn fill_payload(msg: &mut RawMessage, payload: &[u8]) {
    msg.write_bytes(0, payload);
}

/// Common message loop body used by all servers.
pub fn receive_any(msg: &mut RawMessage) -> Result<Endpoint> {
    receive(Endpoint::new(common::consts::ANY_ENDPOINT), msg)?;
    Ok(Endpoint::new(msg.get_u32(0)))
}

/// Stub: copy bytes between two endpoints using the kernel `safecopy`.
pub fn safecopy(
    src_ep: Endpoint,
    src_addr: u64,
    dst_ep: Endpoint,
    dst_addr: u64,
    len: usize,
) -> Result<()> {
    let _ = (src_ep, src_addr, dst_ep, dst_addr, len);
    Ok(())
}

/// MSG_SIZE re-exported for callers.
pub const fn message_size() -> usize {
    MSG_SIZE
}

/// SEF-style receive that returns the IPC status word.
pub fn receive_with_status(
    src: Endpoint,
    msg: &mut RawMessage,
) -> Result<(Endpoint, u32)> {
    receive(src, msg)?;
    let status = 0u32;
    Ok((Endpoint::new(msg.get_u32(0)), status))
}

pub use crate::syscall::message_with_type;