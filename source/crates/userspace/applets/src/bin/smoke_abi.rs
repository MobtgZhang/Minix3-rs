#![no_std]
#![no_main]

use ulib::{oflag, println};

const ENOENT: i32 = -2;
const EBADF: i32 = -9;
const ECHILD: i64 = -10;

#[repr(align(4))]
struct DirectoryBuffer([u8; ulib::DIRENT_SIZE + 1]);

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    println("panic: smoke-abi");
    ulib::exit(134);
}

fn check(condition: bool, description: &'static str) -> Result<(), &'static str> {
    if condition {
        Ok(())
    } else {
        Err(description)
    }
}

fn descriptors() -> Result<(), &'static str> {
    let path = "/smoke/abi-data";
    let mut data = [0; 3];
    check(
        ulib::open(path, oflag::RDONLY) == ENOENT,
        "open missing file",
    )?;
    let writer = ulib::open(path, oflag::WRONLY | oflag::CREAT);
    check(writer >= 0, "create file")?;
    check(
        ulib::read(writer, &mut data) == EBADF as isize,
        "write-only descriptor rejects reads",
    )?;
    check(ulib::write(writer, b"abc") == 3, "write file")?;
    check(ulib::close(writer) == 0, "close file")?;

    let reader = ulib::open(path, oflag::RDONLY);
    check(reader >= 0, "reopen file")?;
    check(ulib::dup2(reader, 15) == 15, "duplicate into last slot")?;
    check(
        ulib::close(-1) == EBADF,
        "invalid close must not close last slot",
    )?;
    check(ulib::read(15, &mut []) == 0, "zero-length read")?;
    check(
        ulib::read(15, &mut data) == 3 && &data == b"abc",
        "last slot remains open",
    )?;
    check(ulib::read(15, &mut data) == 0, "end of file")?;
    check(
        ulib::write(reader, b"x") == EBADF as isize,
        "read-only descriptor rejects writes",
    )?;
    check(
        ulib::close(15) == 0 && ulib::close(reader) == 0,
        "close duplicates",
    )?;
    check(ulib::dup2(15, 15) == EBADF, "dup2 from closed descriptor")?;
    check(
        ulib::read(15, &mut []) == EBADF as isize,
        "empty read on closed descriptor",
    )?;

    let directory = ulib::open("/smoke", oflag::RDONLY);
    check(directory >= 0, "open directory")?;
    check(
        ulib::dup2(directory, 15) == 15,
        "duplicate directory into last slot",
    )?;
    let mut storage = DirectoryBuffer([0; ulib::DIRENT_SIZE + 1]);
    let record = &mut storage.0[1..];
    check(
        ulib::getdents(-1, record, ulib::DIRENT_SIZE) == 0,
        "invalid getdents descriptor",
    )?;
    check(
        ulib::getdents(15, &mut [], ulib::DIRENT_SIZE) == 0,
        "getdents clamps to buffer size",
    )?;
    check(
        ulib::getdents(15, record, ulib::DIRENT_SIZE) == 1,
        "read valid directory record",
    )?;
    check(
        ulib::dirent_name(record).1 == "abi-data",
        "decode byte-aligned directory record",
    )?;
    check(
        ulib::close(15) == 0 && ulib::close(directory) == 0,
        "close directory",
    )?;
    check(ulib::unlink(path) == 0, "remove probe file")
}

fn process() -> Result<(), &'static str> {
    let parent = ulib::getpid();
    check(parent > 0, "positive parent pid")?;
    let child = ulib::fork();
    if child == 0 {
        let pid = ulib::getpid();
        ulib::exit(if pid > 0 && pid != parent { 37 } else { 38 });
    }
    check(child > 0, "fork returns child pid")?;
    let status = ulib::wait();
    check(
        status >= 0 && ulib::wait_status(status) == (child, 37),
        "wait returns child pid and exit status",
    )?;
    check(ulib::wait() == ECHILD, "wait without children")
}

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    match descriptors().and_then(|()| process()) {
        Ok(()) => {
            println("guest ABI checks passed");
            0
        }
        Err(description) => {
            ulib::print("guest ABI check failed: ");
            println(description);
            1
        }
    }
}
