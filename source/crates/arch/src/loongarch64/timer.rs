//! LoongArch64 timer stub.


use crate::timer as arch_timer;

pub unsafe fn init() {
    common::info!("timer: loongarch64 stub");
}

pub fn on_tick() { arch_timer::tick(); }
