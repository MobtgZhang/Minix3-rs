//! LoongArch64 UART stub.


pub unsafe fn init() {
    common::info!("serial: loongarch64 stub");
}

pub unsafe fn putc(_b: u8) {}
