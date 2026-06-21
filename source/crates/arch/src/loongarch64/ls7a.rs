//! LoongArch64 LS7A bridge (IPI / EXTIOI).

use crate::interrupt::InterruptController;

pub struct Ls7a;

impl InterruptController for Ls7a {
    fn init() { common::info!("ls7a: loongarch64 stub") }
    fn enable(_irq: u32) {}
    fn disable(_irq: u32) {}
    fn ack(_irq: u32) {}
    fn eoi(_irq: u32) {}
    fn next_pending() -> Option<u32> { None }
}

pub fn init() { <Ls7a as InterruptController>::init() }

pub fn shutdown() -> ! {
    loop { core::hint::spin_loop() }
}
