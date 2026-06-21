//! VM File mapping module.
//!
//! This module handles file-backed memory mappings.

/// File mapping region
#[derive(Debug, Clone, Copy)]
pub struct FileMap {
    pub vnode: u32,
    pub offset: u64,
    pub ref_count: u32,
}

/// Page cache entry
#[derive(Debug, Clone, Copy)]
pub struct PageCacheEntry {
    pub vnode: u32,
    pub offset: u64,
    pub page_frame: usize,
    pub dirty: bool,
    pub ref_count: u32,
}

/// Maximum file mappings
const MAX_FILEMAP: usize = 64;
/// Page cache size
const PAGE_CACHE_SIZE: usize = 64;

static mut FILEMAPS: [Option<FileMap>; MAX_FILEMAP] = [None; MAX_FILEMAP];
static mut PAGE_CACHE: [Option<PageCacheEntry>; PAGE_CACHE_SIZE] = [None; PAGE_CACHE_SIZE];

/// Allocate file mapping.
pub fn filemap_alloc(vnode: u32, offset: u64) -> Option<usize> {
    unsafe {
        for (i, fm) in FILEMAPS.iter_mut().enumerate() {
            if fm.is_none() {
                *fm = Some(FileMap {
                    vnode,
                    offset,
                    ref_count: 1,
                });
                return Some(i);
            }
        }
    }
    None
}

/// Look up file mapping.
pub fn filemap_lookup(vnode: u32, offset: u64) -> Option<usize> {
    unsafe {
        for (i, fm) in FILEMAPS.iter().enumerate() {
            if let Some(ref f) = fm {
                if f.vnode == vnode && f.offset == offset {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Page cache lookup.
pub fn pagecache_lookup(vnode: u32, offset: u64) -> Option<usize> {
    unsafe {
        for entry in PAGE_CACHE.iter() {
            if let Some(ref e) = entry {
                if e.vnode == vnode && e.offset == offset {
                    return Some(e.page_frame);
                }
            }
        }
    }
    None
}

/// Add to page cache.
pub fn pagecache_add(vnode: u32, offset: u64, frame: usize) {
    unsafe {
        for entry in PAGE_CACHE.iter_mut() {
            if entry.is_none() {
                *entry = Some(PageCacheEntry {
                    vnode,
                    offset,
                    page_frame: frame,
                    dirty: false,
                    ref_count: 1,
                });
                return;
            }
        }
    }
}
