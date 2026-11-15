//! Validated ELF loading. Parsing is shared with host regression tests.

pub use common::elf::KernelImage;

/// Copy a validated image into the pages reserved by the caller.
///
/// # Safety
/// Every page in `image.physical_span()` must be exclusively reserved,
/// identity mapped and writable. It must not overlap the source file, loader
/// code/stack, BootInfo, initrd, or any other live allocation.
pub unsafe fn load_segments(image: &KernelImage<'_>) {
    let bytes = image.bytes();
    for segment in image.segments().filter(|segment| segment.is_loadable()) {
        let offset = segment.p_offset as usize;
        let filesz = segment.p_filesz as usize;
        let memsz = segment.p_memsz as usize;
        let dest = segment.p_paddr as *mut u8;
        // SAFETY: KernelImage validates file bounds and filesz <= memsz.
        // The caller owns the destination pages and guarantees no overlap.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), dest, filesz);
            core::ptr::write_bytes(dest.add(filesz), 0, memsz - filesz);
        }
    }
}
