//! RISC-V SBI (Supervisor Binary Interface) bridge.


use core::arch::asm;

pub unsafe fn sbi_call(extension: u64, function: u64, args: [u64; 6]) -> i64 {
    let error: i64;
    let value: i64;
    asm!(
        "ecall",
        in("a7") extension,
        in("a6") function,
        in("a0") args[0],
        in("a1") args[1],
        in("a2") args[2],
        in("a3") args[3],
        in("a4") args[4],
        in("a5") args[5],
        lateout("a0") value,
        lateout("a1") error,
        options(nostack, preserves_flags)
    );
    let _ = value;
    error
}

/// SBI shutdown – powers off the machine.
///
/// SBIv0.2 `SYSTEM_SHUTDOWN` may simply return (unsupported, or QEMU run
/// with `-no-shutdown`), so this must not rely on the call not returning:
/// mask interrupts and spin in `wfi` forever afterwards.
pub fn shutdown() -> ! {
    unsafe { sbi_call(8, 0, [0; 6]); }
    unsafe { super::asm::disable_irqs() };
    loop { unsafe { asm!("wfi", options(nomem, nostack, preserves_flags)) } }
}

/// SBI console putchar (extension 0x01, function 0x02).
pub unsafe fn console_putchar(c: u8) {
    sbi_call(0x01, 0x02, [c as u64, 0, 0, 0, 0, 0]);
}

/// SBI set timer (extension 0x00, function 0x00).
pub unsafe fn set_timer(stime_value: u64) {
    sbi_call(0x00, 0x00, [stime_value, 0, 0, 0, 0, 0]);
}
