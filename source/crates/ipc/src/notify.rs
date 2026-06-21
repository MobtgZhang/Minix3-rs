//! Notification messages (asynchronous events delivered to servers).

/// Notification types understood by servers.
#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum NotifyType {
    /// Generic notify.
    Generic = 0xFFFF_FF00,
    /// Hard interrupt notification (a hardware IRQ).
    HardIntr = 0xFFFF_FF01,
    /// Signal notification.
    Signal = 0xFFFF_FF02,
    /// Message arrived.
    Message = 0xFFFF_FF03,
    /// Driver I/O completion.
    IoComplete = 0xFFFF_FF10,
    /// Process event.
    ProcEvent = 0xFFFF_FF20,
    /// Clock tick.
    ClockTick = 0xFFFF_FF30,
    /// System shutdown.
    Shutdown = 0xFFFF_FF40,
}

impl NotifyType {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0xFFFF_FF00 => Self::Generic,
            0xFFFF_FF01 => Self::HardIntr,
            0xFFFF_FF02 => Self::Signal,
            0xFFFF_FF03 => Self::Message,
            0xFFFF_FF10 => Self::IoComplete,
            0xFFFF_FF20 => Self::ProcEvent,
            0xFFFF_FF30 => Self::ClockTick,
            0xFFFF_FF40 => Self::Shutdown,
            _ => Self::Generic,
        }
    }
}
