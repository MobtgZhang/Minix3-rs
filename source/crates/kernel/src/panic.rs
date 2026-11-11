//! Kernel panic.



use core::panic::PanicInfo;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Get panic location and message
    let (file, line) = if let Some(loc) = info.location() {
        (loc.file(), loc.line())
    } else {
        ("<unknown>", 0)
    };
    
    let message = info.message().as_str().unwrap_or("<no message>");
    
    // Generate a full crash dump with registers and stack trace
    crate::crashdump::generate_crash_dump(file, line, message);
    
    // Never returns. `arch::halt()` is the portable ISA-specific halt path;
    // inline `hlt` is x86-only and would not assemble on other targets.
    arch::halt();
}
