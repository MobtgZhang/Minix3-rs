//! ls – list directory contents (getdents based).

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    ulib::print("panic: ");
    if let Some(loc) = info.location() {
        ulib::print(loc.file());
        ulib::print(":");
        ulib::print_u64(loc.line() as u64);
    }
    ulib::print("\n");
    ulib::exit(134);
}

use ulib::{println, print};

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    let dir = args.get(1).map(|s| s.as_str()).unwrap_or(".");
    // Resolve to an absolute path against the cwd for simplicity.
    let path = if dir.starts_with('/') {
        alloc::string::String::from(dir)
    } else {
        let cwd = ulib::getcwd();
        if cwd == "/" {
            alloc::format!("/{}", dir)
        } else {
            alloc::format!("{}/{}", cwd, dir)
        }
    };

    let fd = ulib::open(&path, ulib::oflag::RDONLY);
    if fd < 0 {
        println!("ls: cannot open {}", path);
        return 1;
    }
    let mut buf = [0u8; ulib::DIRENT_SIZE * 32];
    let cap = buf.len();
    loop {
        let n = ulib::getdents(fd, &mut buf, cap);
        if n == 0 {
            break;
        }
        let recs = n;
        for i in 0..recs {
            let rec = &buf[i * ulib::DIRENT_SIZE..(i + 1) * ulib::DIRENT_SIZE];
            let (is_dir, name) = ulib::dirent_name(rec);
            if is_dir {
                print(&name);
                println("/");
            } else {
                println(&name);
            }
        }
    }
    ulib::close(fd);
    0
}
