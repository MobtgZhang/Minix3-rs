//! `test` – check file types and compare values

#![no_std]
#![no_main]

const EXIT_TRUE: i32 = 0;
const EXIT_FALSE: i32 = 1;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    exit(EXIT_FALSE)
}

fn exit(_code: i32) -> ! {
    // Use syscall exit - syscall number 1
    unsafe {
        core::arch::asm!(
            "mov eax, 1",
            "xor ebx, ebx",
            "int 0x80",
            options(nomem, nostack)
        );
    }
    loop { #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); } }
}

pub fn evaluate(expr: &[u8]) -> bool {
    if expr.is_empty() {
        return false;
    }
    
    if expr.starts_with(b"-") && expr.len() >= 2 {
        let op = expr[1];
        let arg = &expr[2..];
        
        match op {
            b'b' => file_is_block(arg),
            b'c' => file_is_char(arg),
            b'd' => file_is_dir(arg),
            b'e' => file_exists(arg),
            b'f' => file_is_regular(arg),
            b'h' | b'L' => file_is_symlink(arg),
            b'n' => !arg.is_empty(),
            b'r' => file_is_readable(arg),
            b's' => file_is_nonempty(arg),
            b'w' => file_is_writable(arg),
            b'x' => file_is_executable(arg),
            b'z' => arg.is_empty(),
            _ => false,
        }
    } else {
        false
    }
}

fn file_exists(_path: &[u8]) -> bool { false }
fn file_is_dir(_path: &[u8]) -> bool { false }
fn file_is_regular(_path: &[u8]) -> bool { false }
fn file_is_symlink(_path: &[u8]) -> bool { false }
fn file_is_block(_path: &[u8]) -> bool { false }
fn file_is_char(_path: &[u8]) -> bool { false }
fn file_is_readable(_path: &[u8]) -> bool { false }
fn file_is_writable(_path: &[u8]) -> bool { false }
fn file_is_executable(_path: &[u8]) -> bool { false }
fn file_is_nonempty(_path: &[u8]) -> bool { false }
