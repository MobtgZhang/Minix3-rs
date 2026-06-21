//! RISC-V NS16550 UART driver stub.


pub unsafe fn init() {
    common::info!("serial: riscv64 NS16550 stub");
}

pub unsafe fn putc(b: u8) { super::sbi::console_putchar(b) }
