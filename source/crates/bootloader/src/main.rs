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
use uefi::data_types::PhysicalAddress;
use uefi::mem::memory_map::MemoryMapOwned;
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, Mode, PixelFormat};
use uefi::proto::media::file::{File as FileTrait, FileAttribute, FileMode};
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::CStr16;

mod boot_info;
mod elf;
mod menu;

use common::boot_info::{BootInfo, FramebufferInfo};

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    // Print the panic before spinning so failed boot stages are diagnosable.
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    unsafe { core::arch::asm!("cli", options(nostack, preserves_flags)) };
    uefi::println!("bootloader panic: {}", info);
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(target_arch = "aarch64")]
    loop {
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(target_arch = "riscv64")]
    loop {
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
    }
    #[cfg(target_arch = "loongarch64")]
    loop {
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

#[alloc_error_handler]
fn alloc_error(_layout: core::alloc::Layout) -> ! {
    loop {}
}

/// Scratch pool for the kernel + initrd (64 MiB: the kernel embeds the
/// Sarasa vector terminal font and the initramfs carries all servers).
const SCRATCH_PAGES: usize = 16384;

/// Cap on any single file we read from the boot device.
const FILE_CAP: usize = 24 * 1024 * 1024;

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
    let _ = (kernel_size, kernel_phys);

    let (initrd_phys, initrd_size) = match read_file(&mut root, "\\EFI\\MINIX\\initramfs.cpio") {
        Ok(p) => p,
        Err(e) => {
            uefi::println!("bootloader: cannot read initramfs.cpio: {:?}", e);
            return e.status();
        }
    };
    let _ = (initrd_size, initrd_phys);

    // ----- 4. Parse the kernel ELF. Segments are copied after
    //          ExitBootServices, so boot-services allocations can be reused.
    let kernel_bytes =
        unsafe { slice::from_raw_parts(kernel_phys as *const u8, kernel_size) };

    // The kernel is linked at KERNEL_PHYS_BASE (0x40000000 on AArch64). UEFI
    // firmware marks ordinary CONVENTIONAL RAM as non-executable, so reserve
    // the exact kernel span as LOADER_CODE before copying the segments into it.
    let (span_start, span_end) = match elf::image_span(kernel_bytes) {
        Ok(s) => s,
        Err(s) => {
            uefi::println!("bootloader: cannot determine kernel span: {:?}", s);
            return s;
        }
    };

    // Only executable PT_LOAD segments need UEFI `LOADER_CODE` attributes.
    // On x86 the full kernel BSS can overlap firmware boot-services data;
    // copying those pages after ExitBootServices is safe, and only the
    // instruction-bearing range must be reserved before exiting.
    let (exec_start, exec_end) = match elf::executable_span(kernel_bytes) {
        Ok(s) => s,
        Err(s) => {
            uefi::println!("bootloader: cannot determine executable kernel span: {:?}", s);
            return s;
        }
    };
    let exec_pages = (exec_end - exec_start + 4095) / 4096;
    match boot::allocate_pages(
        AllocateType::Address(exec_start as PhysicalAddress),
        MemoryType::LOADER_CODE,
        exec_pages,
    ) {
        Ok(_) => {}
        Err(e) => {
            uefi::println!("bootloader: cannot reserve executable kernel pages: {:?}", e);
            return e.status();
        }
    }

    // ----- 4b. Select a modern display mode before capturing the
    //          framebuffer. UEFI's default mode is often 640x480 or
    //          800x600, which is unusable on modern hardware. Prefer
    //          exactly 1024x768, then the closest larger 4:3 mode, then
    //          the largest available mode.
    set_video_mode(1024, 768);

    // ----- 5. Capture framebuffer.
    let fb = capture_framebuffer().unwrap_or(FramebufferInfo {
        addr: 0,
        width: 0,
        height: 0,
        pitch: 0,
        bpp: 0,
    });

    // ----- 5b. Draw the boot menu on the GOP framebuffer and read the
    //         user's choice. Strictly before ExitBootServices; after this
    //         returns the GOP is never touched again.
    let selected = menu::run();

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
    let aligned_span_end = (span_end + 4095) & !4095;
    bootinfo.kernel_entry = 0;
    bootinfo.kernel_load_start = span_start as u64;
    bootinfo.kernel_load_end = aligned_span_end as u64;
    bootinfo.initrd_addr = initrd_phys as u64;
    bootinfo.initrd_size = initrd_size as u64;
    bootinfo.fb = fb;
    // Kernel command line chosen in the boot menu (NUL-terminated, in the
    // loader pool). 0 = none (kernel uses its built-in default).
    bootinfo.cmdline_addr = menu::selected_cmdline(selected, pool_alloc);
    bootinfo.kernel_free_start = aligned_span_end.max(bootinfo_ptr as usize + (BOOTINFO_PAGES * 4096)) as u64;
    bootinfo.kernel_free_end = (pool_addr + pool_len as u64) as u64;
    bootinfo.boot_pool_start = pool_addr;
    bootinfo.boot_pool_end = pool_addr + pool_len as u64;
    bootinfo.bootinfo_start = bootinfo_ptr;
    bootinfo.bootinfo_end = bootinfo_ptr + (BOOTINFO_PAGES * 4096) as u64;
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

    // All done with UEFI. Copy every PT_LOAD segment now, including BSS/data
    // pages that may have overlapped boot-services allocations on x86.
    let loaded = match elf::load_segments(kernel_bytes) {
        Ok(l) => l,
        Err(s) => {
            uefi::println!("bootloader: ELF load failed: {:?}", s);
            return s;
        }
    };
    bootinfo.kernel_entry = loaded.entry as u64;
    bootinfo.kernel_load_start = loaded.load_start as u64;
    bootinfo.kernel_load_end = loaded.load_end as u64;
    bootinfo.kernel_free_start =
        loaded.load_end.max(bootinfo_ptr as usize + (BOOTINFO_PAGES * 4096)) as u64;

    // Invoke the kernel entry point with the ABI the kernel binary expects.
    // The bootloader is built for an EFI target; on x86_64 that is the
    // Windows/MS ABI (first argument in RCX), while the kernel is built for
    // x86_64-unknown-none (SysV ABI, first argument in RDI). Use sysv64
    // explicitly for x86 so the BootInfo pointer lands in RDI.
    #[cfg(target_arch = "x86_64")]
    let entry: extern "sysv64" fn(*const BootInfo) -> ! =
        unsafe { core::mem::transmute(loaded.entry as usize) };
    #[cfg(not(target_arch = "x86_64"))]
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
    let cpath = CStr16::from_u16_with_nul(&cpath_buf[..i + 1])
        .map_err(|_| Status::INVALID_PARAMETER)?;
    let f = root
        .open(cpath, FileMode::Read, FileAttribute::empty())
        .map_err(|e| e.status())?;
    let mut file = f
        .into_regular_file()
        .ok_or(Status::INVALID_PARAMETER)?;

    let dest = unsafe { pool_alloc(FILE_CAP, 8) };
    if dest.is_null() {
        uefi::println!("bootloader: scratch pool exhausted ({} MiB cap)", FILE_CAP / 1024 / 1024);
        return Err(Status::OUT_OF_RESOURCES.into());
    }
    let slice = unsafe { slice::from_raw_parts_mut(dest, FILE_CAP) };
    let mut total = 0usize;
    while total < FILE_CAP {
        let buf = &mut slice[total..];
        // Read in modest chunks: some firmware FAT drivers return
        // OUT_OF_RESOURCES for multi-megabyte single reads.
        let chunk = buf.len().min(1024 * 1024);
        match file.read(&mut buf[..chunk]) {
            Ok(n) if n == 0 => break,
            Ok(n) => total += n,
            Err(e) => return Err(e),
        }
    }
    Ok((dest as u64, total))
}

/// Switch the UEFI Graphics Output Protocol to a requested resolution.
///
/// Selection order:
///   1. an exact `want_w` x `want_h` mode,
///   2. the closest larger-or-equal mode with the requested width,
///   3. the largest mode that is at least as large as requested,
///   4. the largest available mode.
///
/// All of this happens before `ExitBootServices`; the kernel later reads
/// the resulting geometry out of `BootInfo.fb`. The GOP is opened and
/// released here so the later `capture_framebuffer`/`menu` calls observe
/// the new mode.
fn set_video_mode(want_w: usize, want_h: usize) {
    let handles = match boot::find_handles::<GraphicsOutput>() {
        Ok(h) => h,
        Err(_) => return,
    };
    let Some(&handle) = handles.first() else {
        return;
    };
    let mut gop = match boot::open_protocol_exclusive::<GraphicsOutput>(handle) {
        Ok(g) => g,
        Err(_) => return,
    };

    let current_info = gop.current_mode_info();
    let current = current_info.resolution();
    if current == (want_w, want_h) && current_info.pixel_format() != PixelFormat::BltOnly {
        return;
    }

    // Score every mode; higher is better.
    let mut best: Option<Mode> = None;
    let mut best_score: i64 = i64::MIN;
    for mode in gop.modes() {
        let info = mode.info();
        let (w, h) = info.resolution();
        if w == 0 || h == 0 {
            continue;
        }
        // Blt-only modes have no linear framebuffer, so the kernel and menu
        // cannot draw to them. Prefer any linear (RGB/BGR) mode.
        if info.pixel_format() == PixelFormat::BltOnly {
            continue;
        }
        let score: i64 = if (w, h) == (want_w, want_h) {
            // Exact match always wins.
            10_000_000
        } else if w == want_w {
            // Same width, closest height to the request.
            1_000_000 - (h as i64 - want_h as i64).abs()
        } else if w >= want_w && h >= want_h {
            // Larger than requested: prefer the closest larger size.
            500_000 - ((w as i64 - want_w as i64) + (h as i64 - want_h as i64))
        } else {
            // Smaller modes: rank by area, but always below any larger one.
            (w as i64 * h as i64) / 1000 - 1_000_000
        };
        if score > best_score {
            best_score = score;
            best = Some(mode);
        }
    }

    if let Some(mode) = best {
        let (w, h) = mode.info().resolution();
        if gop.set_mode(&mode).is_ok() {
            uefi::println!("bootloader: display mode set to {}x{}", w, h);
        }
    }
}

fn capture_framebuffer() -> Option<FramebufferInfo> {
    let handles = boot::find_handles::<GraphicsOutput>().ok()?;
    let &h = handles.first()?;
    let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(h).ok()?;
    let mode = gop.current_mode_info();
    // Blt-only modes cannot expose a linear framebuffer; the kernel falls
    // back to its serial console in that case.
    if mode.pixel_format() == PixelFormat::BltOnly {
        return None;
    }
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
