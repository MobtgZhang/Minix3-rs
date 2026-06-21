//! Architecture-agnostic interrupt state.
#![no_std]

/// Whether interrupts are currently enabled.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum IrqState {
    Enabled,
    Disabled,
}

/// Save current IRQ state and disable.
pub fn disable() -> IrqState {
    super::disable_irqs().into()
}

/// Restore a previously saved IRQ state.
pub fn restore(state: IrqState) {
    super::restore_irqs(state == IrqState::Enabled);
}

/// Execute a closure with interrupts disabled.
pub fn without<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    let prev = disable();
    let r = f();
    restore(prev);
    r
}

impl From<bool> for IrqState {
    fn from(b: bool) -> Self {
        if b { IrqState::Enabled } else { IrqState::Disabled }
    }
}
