//! LoongArch64 syscall entry stub.


extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[no_mangle]
#[link_section = ".text"]
unsafe extern "C" fn syscall_entry() {
    core::arch::asm!(
        "move $a0, $a7",
        "move $a1, $sp",
        "bl {d}",
        "ertn",
        d = sym syscall_dispatch,
        options(noreturn)
    );
}

pub unsafe fn init() {
    common::info!("syscall: loongarch64 stub (SYSCALL)");
}
