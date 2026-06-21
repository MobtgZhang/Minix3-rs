//! RISC-V ECALL entry stub.


extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[no_mangle]
#[link_section = ".text"]
unsafe extern "C" fn ecall_entry() {
    core::arch::asm!(
        "mv a0, a7",        // syscall number
        "mv a1, sp",
        "call {d}",
        "sret",
        d = sym syscall_dispatch,
        options(noreturn)
    );
}

pub unsafe fn init() {
    common::info!("syscall: riscv64 stub (ECALL)");
}
