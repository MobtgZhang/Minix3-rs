//! SEF (System Event Framework) – startup and recovery helpers for servers.
//!
//! This is a stub matching the surface area of Minix3's `libsys` SEF APIs.

/// SEF init types.
#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SefInitType {
    /// Cold start (first boot).
    Fresh = 0,
    /// Restart after a live update.
    LiveUpdate = 1,
    /// Restart after a crash.
    Restart = 2,
}

/// SEF callback type for init.
pub type SefInitCb = fn(info: &SefInitInfo) -> i32;

/// Information passed to a server on init.
#[derive(Copy, Clone, Debug)]
pub struct SefInitInfo {
    pub init_type: SefInitType,
    pub endpoint: u32,
}
