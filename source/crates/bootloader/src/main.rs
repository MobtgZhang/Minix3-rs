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
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, Mode, PixelFormat};
use uefi::proto::media::file::{File as FileTrait, FileAttribute, FileMode};
use uefi::CStr16;
use uefi::mem::memory_map::MemoryMap as _;

mod boot_info;
mod elf;
mod menu;

use common::boot_info::{BootInfo, FramebufferInfo};

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    // Print the panic before spinning so failed boot stages are diagnosable.
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    unsafe {
        core::arch::asm!("cli", options(nostack, preserves_flags))
    };
    uefi::println!("bootloader panic: {}", info);
    loop {
        core::hint::spin_loop();
    }
}

#[alloc_error_handler]
fn alloc_error(_layout: core::alloc::Layout) -> ! {
    loop {}
}

/// Scratch pool for the kernel + initrd (128 MiB: the kernel embeds the
/// Sarasa vector terminal font and the initramfs carries all servers).
const SCRATCH_PAGES: usize = 32768;

/// Cap on any single file we read from the boot device.
const FILE_CAP: usize = 64 * 1024 * 1024;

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

#[global_allocator]
static ALLOC: uefi::allocator::Allocator = uefi::allocator::Allocator;

const _: () = {
    // BootInfo is ~8 KiB due to the 256-entry memory map; we allocate 3 pages.
    assert!(size_of::<BootInfo>() < 12288);
};

const BOOTINFO_PAGES: usize = 3;

#[entry]
fn efi_main() -> Status {
    let _ = uefi::helpers::init();
    uefi::println!("minix3-rust bootloader: starting");
    uefi::println!("bootloader: preparing display");
    set_video_mode(1024, 768);
    let fb = capture_framebuffer().unwrap_or(FramebufferInfo {
        addr: 0,
        width: 0,
        height: 0,
        pitch: 0,
        bpp: 0,
    });
    let selected = menu::run();

    // Bring-up diagnostics: dump the firmware memory map so the physical
    // RAM layout the kernel inherits is visible on the boot log.
    uefi::println!("bootloader: UEFI memory map:");
    if let Ok(map) = boot::memory_map(MemoryType::LOADER_DATA) {
        for desc in map.entries() {
            uefi::println!(
                "  type={:?} start={:#x} pages={} attr={:#x}",
                desc.ty,
                desc.phys_start,
                desc.page_count,
                desc.att.bits()
            );
        }
    }

    // ----- 1. Allocate scratch pool.
    let pool_ptr = match boot::allocate_pages(
        AllocateType::AnyPages,
        MemoryType::LOADER_DATA,
        SCRATCH_PAGES,
    ) {
        Ok(pool) => pool,
        Err(error) => {
            uefi::println!("bootloader: cannot reserve scratch pages: {:?}", error);
            return error.status();
        }
    };
    let pool_addr = pool_ptr.as_ptr() as u64;
    let pool_len = SCRATCH_PAGES * 4096;
    unsafe {
        POOL_BASE = pool_addr as *mut u8;
        POOL_LEN = pool_len;
        POOL_NEXT = 0;
    }

    // ----- 2. Open the boot device's Simple File System.
    let mut sfs = match boot::get_image_file_system(boot::image_handle()) {
        Ok(sfs) => sfs,
        Err(error) => {
            uefi::println!("bootloader: cannot open boot filesystem: {:?}", error);
            return error.status();
        }
    };
    let mut root = sfs.open_volume().expect("open_volume");

    // ----- 3. Read kernel.elf + initramfs.cpio.
    uefi::println!("bootloader: reading kernel.elf");
    let (kernel_phys, kernel_size) = match read_file(&mut root, "\\EFI\\MINIX\\kernel.elf") {
        Ok(p) => p,
        Err(e) => {
            uefi::println!("bootloader: cannot read kernel.elf: {:?}", e);
            return e.status();
        }
    };
    uefi::println!("bootloader: reading initramfs.cpio");
    let (initrd_phys, initrd_size) = match read_file(&mut root, "\\EFI\\MINIX\\initramfs.cpio") {
        Ok(p) => p,
        Err(e) => {
            uefi::println!("bootloader: cannot read initramfs.cpio: {:?}", e);
            return e.status();
        }
    };
    uefi::println!("bootloader: validating kernel image");

    // Validate every segment before writing memory or exiting firmware services.
    let kernel_bytes = unsafe { slice::from_raw_parts(kernel_phys as *const u8, kernel_size) };
    #[cfg(target_arch = "x86_64")]
    const MACHINE: u16 = 62;
    #[cfg(target_arch = "aarch64")]
    const MACHINE: u16 = 183;
    #[cfg(target_arch = "riscv64")]
    const MACHINE: u16 = 243;
    #[cfg(target_arch = "loongarch64")]
    const MACHINE: u16 = 258;
    let image = match elf::KernelImage::parse(kernel_bytes, MACHINE) {
        Ok(image) => image,
        Err(error) => {
            uefi::println!("bootloader: invalid kernel image: {:?}", error);
            return Status::LOAD_ERROR;
        }
    };
    let (span_start, span_end) = image.physical_span();
    let pages = ((span_end - span_start) / 4096) as usize;
    uefi::println!("bootloader: reserving kernel span {:#x}..{:#x}", span_start, span_end);
    // Reserve data and BSS as well as instructions. Reusing unreserved
    // boot-services pages could overwrite our own stack, file buffers or map.
    if let Err(error) = boot::allocate_pages(
        AllocateType::Address(span_start as PhysicalAddress),
        MemoryType::LOADER_CODE,
        pages,
    ) {
        uefi::println!("bootloader: cannot reserve kernel span: {:?}", error);
        // Dump the firmware memory map to diagnose allocation failures
        // (e.g. the kernel base colliding with a firmware reservation).
        uefi::println!("bootloader: UEFI memory map:");
        use uefi::mem::memory_map::MemoryMap;
        if let Ok(map) = boot::memory_map(MemoryType::LOADER_DATA) {
            for desc in map.entries() {
                uefi::println!(
                    "  type={:?} start={:#x} pages={} attr={:#x}",
                    desc.ty,
                    desc.phys_start,
                    desc.page_count,
                    desc.att.bits()
                );
            }
        }
        return error.status();
    }
    // ----- 5. Allocate pages for the BootInfo structure and capture
    //         the UEFI memory map (without yet exiting boot services).
    let bootinfo_ptr = boot::allocate_pages(
        AllocateType::AnyPages,
        MemoryType::LOADER_DATA,
        BOOTINFO_PAGES,
    )
    .expect("BootInfo page")
    .as_ptr() as u64;

    let bootinfo: &mut BootInfo = unsafe { &mut *(bootinfo_ptr as *mut BootInfo) };
    *bootinfo = BootInfo::empty();
    bootinfo.magic = BootInfo::MAGIC;
    bootinfo.version = BootInfo::VERSION;
    let aligned_span_end = span_end;
    bootinfo.kernel_entry = image.entry();
    bootinfo.kernel_load_start = span_start as u64;
    bootinfo.kernel_load_end = aligned_span_end as u64;
    bootinfo.initrd_addr = initrd_phys as u64;
    bootinfo.initrd_size = initrd_size as u64;
    bootinfo.fb = fb;
    // Kernel command line chosen in the boot menu (NUL-terminated, in the
    // loader pool). 0 = none (kernel uses its built-in default).
    bootinfo.cmdline_addr = menu::selected_cmdline(selected, pool_alloc);
    bootinfo.kernel_free_start =
        aligned_span_end.max(bootinfo_ptr + (BOOTINFO_PAGES * 4096) as u64);
    bootinfo.kernel_free_end = (pool_addr + pool_len as u64) as u64;
    bootinfo.boot_pool_start = pool_addr;
    bootinfo.boot_pool_end = pool_addr + pool_len as u64;
    bootinfo.bootinfo_start = bootinfo_ptr;
    bootinfo.bootinfo_end = bootinfo_ptr + (BOOTINFO_PAGES * 4096) as u64;
    bootinfo.rsdp_addr = uefi::system::with_config_table(|tables| {
        use uefi::table::cfg::ConfigTableEntry;
        tables
            .iter()
            .find(|table| table.guid == ConfigTableEntry::ACPI2_GUID)
            .or_else(|| {
                tables
                    .iter()
                    .find(|table| table.guid == ConfigTableEntry::ACPI_GUID)
            })
            .map_or(0, |table| table.address as u64)
    });

    // Release all file/protocol handles while boot services are still active.
    drop(root);
    drop(sfs);
    // SAFETY: no live protocol references remain and no firmware calls follow.
    // Use the map returned by ExitBootServices, not an earlier snapshot.
    uefi::println!("bootloader: exiting boot services");
    let final_map = unsafe { boot::exit_boot_services(None) };
    boot_info::fill_memory_map_from(bootinfo, &final_map);
    // SAFETY: AllocatePages reserved the whole validated physical span;
    // firmware allocations holding the loader and source cannot overlap it.
    unsafe { elf::load_segments(&image) };

    // Invoke the kernel entry point with the ABI the kernel binary expects.
    // The bootloader is built for an EFI target; on x86_64 that is the
    // Windows/MS ABI (first argument in RCX), while the kernel is built for
    // x86_64-unknown-none (SysV ABI, first argument in RDI). Use sysv64
    // explicitly for x86 so the BootInfo pointer lands in RDI.
    #[cfg(target_arch = "x86_64")]
    let entry: extern "sysv64" fn(*const BootInfo) -> ! =
        unsafe { core::mem::transmute(image.entry() as usize) };
    #[cfg(not(target_arch = "x86_64"))]
    let entry: extern "C" fn(*const BootInfo) -> ! =
        unsafe { core::mem::transmute(image.entry() as usize) };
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
    let cpath =
        CStr16::from_u16_with_nul(&cpath_buf[..i + 1]).map_err(|_| Status::INVALID_PARAMETER)?;
    let f = root
        .open(cpath, FileMode::Read, FileAttribute::empty())
        .map_err(|e| e.status())?;
    let mut file = f.into_regular_file().ok_or(Status::INVALID_PARAMETER)?;

    let info = file.get_boxed_info::<uefi::proto::media::file::FileInfo>()?;
    let file_size = usize::try_from(info.file_size()).map_err(|_| Status::BAD_BUFFER_SIZE)?;
    if file_size == 0 || file_size > FILE_CAP {
        return Err(Status::BAD_BUFFER_SIZE.into());
    }
    let dest = unsafe { pool_alloc(file_size, 4096) };
    if dest.is_null() {
        return Err(Status::OUT_OF_RESOURCES.into());
    }
    let slice = unsafe {
        core::ptr::write_bytes(dest, 0, file_size);
        slice::from_raw_parts_mut(dest, file_size)
    };
    let mut total = 0usize;
    while total < file_size {
        let buf = &mut slice[total..];
        let chunk = buf.len().min(64 * 1024);
        match file.read(&mut buf[..chunk]) {
            Ok(0) => return Err(Status::END_OF_FILE.into()),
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
///   2. the mode with the requested width and closest height,
///   3. the closest mode that is at least as large as requested,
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
    if current == (want_w, want_h) {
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
        } + if info.pixel_format() != PixelFormat::BltOnly { 20_000_000 } else { 0 };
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
    // uses its own display driver or serial console in that case.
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
