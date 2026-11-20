#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    ulib::exit(134)
}

pub fn report(message: &str) -> i32 {
    ulib::write(2, message.as_bytes());
    1
}
