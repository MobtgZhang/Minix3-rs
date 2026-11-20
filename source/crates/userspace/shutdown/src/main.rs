//! `shutdown` – bring the system down
//!
//! Usage: shutdown [-h | -r | -p] [warning message...]

#![no_std]
#![no_main]

mod unavailable;

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    unavailable::report("shutdown: system power control is not implemented\n")
}
