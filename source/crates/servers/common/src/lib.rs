//! Helpers shared by all user-mode system servers (PM, VFS, RS, ...).

#![no_std]

use common::error::Result;
use common::RawMessage;
use libsys::ipc as sysipc;
use libsys::kcall;

/// Standard server main loop.
///
/// `handler` is called for each message; it must return a reply message
/// (or `None` to indicate that the call does not generate a reply).
pub fn run_server<F>(mut handler: F) -> !
where
    F: FnMut(&mut RawMessage) -> Option<RawMessage>,
{
    let mut msg = RawMessage::zeroed();
    let _endpoint = 0u32;
    loop {
        // Receive from ANY source: servers must accept messages both from
        // the kernel (NOTIFY) and from other servers/drivers. Filtering by
        // SYSTEM_ENDPOINT here would discard (drain-then-drop) every
        // peer-to-peer message.
        if let Err(e) = sysipc::receive(common::Endpoint::new(common::consts::ANY_ENDPOINT), &mut msg) {
            common::warn!("server: receive error {:?}", e);
            continue;
        }
        if let Some(reply) = handler(&mut msg) {
            // Reply goes back to the original sender (stored in m_source).
            let dest = common::Endpoint::new(msg.get_u32(0));
            if let Err(e) = sysipc::send(dest, &reply) {
                common::warn!("server: send error {:?}", e);
            }
        }
    }
}

/// Send a kernel call and wait for the reply.
pub fn kernel_call(msg: &mut RawMessage) -> Result<()> {
    kcall::kernel_call(msg)
}