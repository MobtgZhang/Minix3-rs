//! UEFI bootloader for Minix3-Rust.
//!
//! Loads the kernel ELF and the initrd from the UEFI Simple File System
//! (typically a FAT partition on the boot device), builds a `BootInfo`
//! structure with the UEFI memory map, calls `ExitBootServices`, and
//! jumps to the kernel entry point.
//!
//! Layout searched on the boot device:
//!   \EFI\MINIX\kernel.elf
//!   \EFI\MINIX\initramfs.cpio
//!
//! The kernel's `_start` is invoked with `rdi = &BootInfo`. The
//! `BootInfo` itself is placed at a fresh UEFI LOADER_DATA page.

#![no_std]
#![no_main]
#![feature(alloc_error_handler)]

extern crate alloc;

use core::mem::size_of;
use core::slice;
use uefi::boot::{self, AllocateType, MemoryType};
use uefi::mem::memory_map::MemoryMapOwned;
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};
use uefi::proto::media::file::{File as FileTrait, FileAttribute, FileMode};
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::CStr16;

mod boot_info;
mod elf;

use common::boot_info::{BootInfo, FramebufferInfo};

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    // Arch-agnostic "infinite spin" using asm hlt where available.
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    loop {
        unsafe { core::arch::asm!("2: wfi; b 2b", options(nomem, nostack, preserves_flags)) };
    }
}

#[alloc_error_handler]
fn alloc_error(_layout: core::alloc::Layout) -> ! {
    loop {}
}

/// 16 MiB scratch pool for the kernel + initrd.
const SCRATCH_PAGES: usize = 4096;

/// Cap on any single file we read from the boot device.
const FILE_CAP: usize = 16 * 1024 * 1024;

static mut POOL_BASE: *mut u8 = core::ptr::null_mut();
static mut POOL_LEN: usize = 0;
static mut POOL_NEXT: usize = 0;

unsafe fn pool_alloc(size: usize, align: usize) -> *mut u8 {
    let cur = unsafe { POOL_NEXT };
    let aligned = (cur + align - 1) & !(align - 1);
    if aligned + size > unsafe { POOL_LEN } {
        return core::ptr::null_mut();
    }
    unsafe { POOL_NEXT = aligned + size };
    unsafe { POOL_BASE.add(aligned) }
}

struct Pool;

unsafe impl core::alloc::GlobalAlloc for Pool {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        unsafe { pool_alloc(layout.size(), layout.align()) }
    }
    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: core::alloc::Layout) {}
}

#[global_allocator]
static ALLOC: Pool = Pool;

const _: () = {
    // BootInfo is ~8 KiB due to the 256-entry memory map; we allocate 3 pages.
    assert!(size_of::<BootInfo>() < 12288);
};

const BOOTINFO_PAGES: usize = 3;

#[entry]
fn efi_main() -> Status {
    let _ = uefi::helpers::init();
    uefi::println!("minix3-rust bootloader: starting");

    // ----- 1. Allocate scratch pool.
    let pool_ptr = boot::allocate_pages(
        AllocateType::AnyPages,
        MemoryType::LOADER_DATA,
        SCRATCH_PAGES,
    )
    .expect("pool pages");
    let pool_addr = pool_ptr.as_ptr() as u64;
    let pool_len = SCRATCH_PAGES * 4096;
    unsafe {
        POOL_BASE = pool_addr as *mut u8;
        POOL_LEN = pool_len;
        POOL_NEXT = 0;
        core::ptr::write_bytes(POOL_BASE, 0, POOL_LEN);
    }

    // ----- 2. Open the boot device's Simple File System.
    let sfs_handles = match boot::find_handles::<SimpleFileSystem>() {
        Ok(h) => h,
        Err(e) => {
            uefi::println!("bootloader: find_handles(SFS) failed: {:?}", e);
            return e.status();
        }
    };
    let sfs_handle = match sfs_handles.first() {
        Some(&h) => h,
        None => {
            uefi::println!("bootloader: no SFS on this system");
            return Status::NOT_FOUND;
        }
    };
    let mut sfs = boot::open_protocol_exclusive::<SimpleFileSystem>(sfs_handle)
        .expect("SFS protocol");
    let mut root = sfs.open_volume().expect("open_volume");

    // ----- 3. Read kernel.elf + initramfs.cpio.
    let (kernel_phys, kernel_size) = match read_file(&mut root, "\\EFI\\MINIX\\kernel.elf") {
        Ok(p) => p,
        Err(e) => {
            uefi::println!("bootloader: cannot read kernel.elf: {:?}", e);
            return e.status();
        }
    };
    uefi::println!(
        "bootloader: kernel.elf = {} bytes @ {:#x}",
        kernel_size,
        kernel_phys
    );

    let (initrd_phys, initrd_size) = match read_file(&mut root, "\\EFI\\MINIX\\initramfs.cpio") {
        Ok(p) => p,
        Err(e) => {
            uefi::println!("bootloader: cannot read initramfs.cpio: {:?}", e);
            return e.status();
        }
    };
    uefi::println!(
        "bootloader: initramfs.cpio = {} bytes @ {:#x}",
        initrd_size,
        initrd_phys
    );

    // ----- 4. Parse the kernel ELF and copy each PT_LOAD to its p_paddr.
    let kernel_bytes =
        unsafe { slice::from_raw_parts(kernel_phys as *const u8, kernel_size) };
    let loaded = match elf::load_segments(kernel_bytes) {
        Ok(l) => l,
        Err(s) => {
            uefi::println!("bootloader: ELF load failed: {:?}", s);
            return s;
        }
    };
    uefi::println!(
        "bootloader: kernel entry={:#x} load_end={:#x}",
        loaded.entry as u64,
        loaded.load_end as u64
    );

    // ----- 5. Capture framebuffer.
    let fb = capture_framebuffer().unwrap_or(FramebufferInfo {
        addr: 0,
        width: 0,
        height: 0,
        pitch: 0,
        bpp: 0,
    });

    // ----- 6. Allocate a page for the BootInfo structure and capture
    //         the UEFI memory map (without yet exiting boot services).
    let bootinfo_ptr = boot::allocate_pages(
        AllocateType::AnyPages,
        MemoryType::LOADER_DATA,
        BOOTINFO_PAGES,
    )
    .expect("BootInfo page")
    .as_ptr() as u64;

    // Capture the map now so we can copy it into BootInfo.
    let map_owned: MemoryMapOwned = boot::memory_map(MemoryType::LOADER_DATA)
        .expect("memory_map");

    let bootinfo: &mut BootInfo = unsafe { &mut *(bootinfo_ptr as *mut BootInfo) };
    *bootinfo = BootInfo::empty();
    bootinfo.magic = BootInfo::MAGIC;
    bootinfo.version = BootInfo::VERSION;
    bootinfo.kernel_entry = loaded.entry as u64;
    bootinfo.kernel_load_end = loaded.load_end as u64;
    bootinfo.initrd_addr = initrd_phys as u64;
    bootinfo.initrd_size = initrd_size as u64;
    bootinfo.fb = fb;
    bootinfo.kernel_free_start = loaded.load_end.max(bootinfo_ptr as usize + (BOOTINFO_PAGES * 4096)) as u64;
    bootinfo.kernel_free_end = (pool_addr + pool_len as u64) as u64;

    boot_info::fill_memory_map_from(bootinfo, &map_owned);

    uefi::println!(
        "bootloader: {} memory-map entries, {} KiB usable",
        bootinfo.memory_map_len,
        bootinfo.total_memory() / 1024
    );

    // ----- 7. Exit boot services via the high-level wrapper. This call
    //         internally re-snapshots the map and uses the new key.
    //         After it returns, UEFI services are no longer available.
    //         # Safety: by this point we hold no UEFI protocol references.
    unsafe {
        let _final_map = boot::exit_boot_services(None);
    }

    // All done with UEFI. Invoke the kernel entry point.
    let entry: extern "C" fn(*const BootInfo) -> ! =
        unsafe { core::mem::transmute(loaded.entry as usize) };
    entry(bootinfo as *const BootInfo)
}

fn read_file(
    root: &mut uefi::proto::media::file::Directory,
    path: &str,
) -> uefi::Result<(u64, usize)> {
    let mut cpath_buf = [0u16; 64];
    let mut i = 0;
    for c in path.encode_utf16() {
        if i + 1 >= cpath_buf.len() {
            break;
        }
        cpath_buf[i] = c;
        i += 1;
    }
    let cpath = unsafe { CStr16::from_u16_with_nul(&cpath_buf[..i + 1]) }
        .map_err(|_| Status::INVALID_PARAMETER)?;
    let f = root
        .open(cpath, FileMode::Read, FileAttribute::empty())
        .map_err(|e| e.status())?;
    let mut file = f
        .into_regular_file()
        .ok_or(Status::INVALID_PARAMETER)?;

    let dest = unsafe { pool_alloc(FILE_CAP, 8) };
    if dest.is_null() {
        return Err(Status::OUT_OF_RESOURCES.into());
    }
    let slice = unsafe { slice::from_raw_parts_mut(dest, FILE_CAP) };
    let mut total = 0usize;
    while total < FILE_CAP {
        let buf = &mut slice[total..];
        match file.read(buf) {
            Ok(n) if n == 0 => break,
            Ok(n) => total += n,
            Err(e) => return Err(e),
        }
    }
    Ok((dest as u64, total))
}

fn capture_framebuffer() -> Option<FramebufferInfo> {
    let handles = boot::find_handles::<GraphicsOutput>().ok()?;
    let &h = handles.first()?;
    let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(h).ok()?;
    let mode = gop.current_mode_info();
    let bpp = match mode.pixel_format() {
        PixelFormat::Rgb | PixelFormat::Bgr => 32,
        _ => 32,
    };
    let mut fb = gop.frame_buffer();
    let addr = fb.as_mut_ptr() as u64;
    let res = mode.resolution();
    let stride = mode.stride();
    Some(FramebufferInfo {
        addr,
        width: res.0 as u32,
        height: res.1 as u32,
        pitch: (stride * 4) as u32,
        bpp,
    })
}
