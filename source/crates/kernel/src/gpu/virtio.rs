//! Kernel-side virtio-GPU driver (modern virtio-pci, device ID 0x1050).
//!
//! Enumerates the virtio-gpu-pci PCI device via ECAM, locates the
//! virtio-pci common/notify/isr/device regions through the vendor
//! capability list, maps them into the fixmap, drives the device through
//! the control virtqueue (split virtqueue, polling the used ring) and
//! exposes a shadow framebuffer with 5x7 block-font text rendering that
//! is scanned out to the QEMU display.

use alloc::vec::Vec;
use core::ptr;
use core::sync::atomic::{fence, Ordering};

use arch;
use common;
use crate::gpu::console::{FbSink, TextConsole};
use crate::gpu::{GpuDriver, GpuError, GpuResult};
use crate::mm::fixmap::{self, FixmapIndex};

// ---------------------------------------------------------------------------
// PCI / virtio constants
// ---------------------------------------------------------------------------

const VIRTIO_VENDOR_ID: u32 = 0x1AF4;
const VIRTIO_GPU_DEVICE_ID: u32 = 0x1050; // modern virtio-gpu-pci

const PCI_VENDOR_DEVICE: u16 = 0x00;
const PCI_COMMAND: u16 = 0x04;
const PCI_BAR_BASE: u16 = 0x10;
const PCI_CAP_PTR: u16 = 0x34;

const PCI_CAP_VENDOR: u8 = 0x09;

// virtio-pci capability types (in the vendor capability)
const CAP_TYPE_COMMON: u8 = 1;
const CAP_TYPE_NOTIFY: u8 = 2;
const CAP_TYPE_ISR: u8 = 3;
const CAP_TYPE_DEVICE: u8 = 4;

// virtio device status bits (common config device_status)
const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;
const STATUS_FAILED: u8 = 128;

// Required feature: modern device layout. VIRTIO_F_VERSION_1 is feature
// word 1, bit 0 (i.e. feature bit 32).
const VIRTIO_F_VERSION_1_WORD: u32 = 1;
const VIRTIO_F_VERSION_1_BIT: u32 = 1 << 0;

// Common config field offsets (virtio spec 1.0, section 4.1.4.3)
const CFG_DEVICE_FEATURES_SEL: usize = 0x00; // u32 (write) / 0x04 read
const CFG_DEVICE_FEATURES: usize = 0x04; // u32 (read-only)
const CFG_DRIVER_FEATURES_SEL: usize = 0x08; // u32
const CFG_DRIVER_FEATURES: usize = 0x0c; // u32
const CFG_NUM_QUEUES: usize = 0x12; // u16
const CFG_DEVICE_STATUS: usize = 0x14; // u8
const CFG_QUEUE_SEL: usize = 0x16; // u16
const CFG_QUEUE_SIZE: usize = 0x18; // u16
const CFG_QUEUE_ENABLE: usize = 0x1c; // u16
const CFG_QUEUE_NOTIFY_OFF: usize = 0x1e; // u16
const CFG_QUEUE_DESC: usize = 0x20; // u64
const CFG_QUEUE_AVAIL: usize = 0x28; // u64
const CFG_QUEUE_USED: usize = 0x30; // u64

// virtio-gpu commands (enum virtio_gpu_ctrl_type)
const CMD_GET_DISPLAY_INFO: u32 = 0x0100;
const CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
const CMD_SET_SCANOUT: u32 = 0x0103;
const CMD_RESOURCE_FLUSH: u32 = 0x0104;
const CMD_TRANSFER_TO_HOST_2D: u32 = 0x0105;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0106;

// virtio-gpu responses
const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;

// 24-byte control header (type, flags, fence_id, ctx_id, ring_idx+pad)
const CTRL_HDR_SIZE: usize = 24;

const FORMAT_B8G8R8X8_UNORM: u32 = 2;

const RESOURCE_ID: u32 = 1;
const SCANOUT_ID: u32 = 0;

// Split virtqueue sizes
const QUEUE_SIZE: u16 = 64;
const DESC_SIZE: usize = 16; // addr u64, len u32, flags u16, next u16
const DESC_FLAG_NEXT: u16 = 1;
const DESC_FLAG_WRITE: u16 = 2;

// Number of contiguous command pages used to build request payloads.
// Must be large enough for the largest request: RESOURCE_ATTACH_BACKING
// with one entry per framebuffer page (24 + 8 + 16 bytes per entry).
const CMD_PAGES: usize = 12;
const PAGE_SIZE: usize = 4096;

// ---------------------------------------------------------------------------
// PCI configuration access (dword aligned offsets)
// ---------------------------------------------------------------------------

#[inline]
fn pci_read32(bus: u8, dev: u8, func: u8, off: u16) -> u32 {
    arch::pci_cfg_read(bus, dev, func, off)
}

#[inline]
fn pci_write32(bus: u8, dev: u8, func: u8, off: u16, val: u32) {
    arch::pci_cfg_write(bus, dev, func, off, val)
}

#[inline]
fn pci_read8(bus: u8, dev: u8, func: u8, off: u16) -> u8 {
    let shift = (off & 3) * 8;
    (pci_read32(bus, dev, func, off & !3) >> shift) as u8
}

// ---------------------------------------------------------------------------
// Device discovery
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct PciLoc {
    bus: u8,
    dev: u8,
    func: u8,
}

fn find_virtio_gpu() -> Option<PciLoc> {
    for bus in 0u8..8 {
        for dev in 0u8..32 {
            let id = pci_read32(bus, dev, 0, PCI_VENDOR_DEVICE);
            if id == 0xFFFF_FFFF || id == 0 {
                continue;
            }
            let vendor = id & 0xFFFF;
            let device = (id >> 16) & 0xFFFF;
            if vendor == VIRTIO_VENDOR_ID && device == VIRTIO_GPU_DEVICE_ID {
                common::info!(
                    "vgpu: found virtio-gpu at {:02x}:{:02x}.0",
                    bus, dev
                );
                return Some(PciLoc { bus, dev, func: 0 });
            }
        }
    }
    None
}

/// Resolve a BAR index to its physical memory base address.
/// Handles 64-bit BARs; returns None for I/O-space BARs.
fn bar_phys(loc: &PciLoc, idx: usize) -> Option<usize> {
    let off = PCI_BAR_BASE + (idx as u16) * 4;
    let bar = pci_read32(loc.bus, loc.dev, loc.func, off);
    if bar & 1 != 0 {
        return None; // I/O space
    }
    let mut base = (bar & 0xFFFF_FFF0) as usize;
    // Memory BAR type field is bits [2:1]: 10 = 64-bit, 00 = 32-bit.
    if (bar >> 1) & 3 == 2 {
        // 64-bit BAR: next dword holds the upper half
        let hi = pci_read32(loc.bus, loc.dev, loc.func, off + 4);
        base |= (hi as usize) << 32;
    }
    if base == 0 {
        return None;
    }
    Some(base)
}

/// Parsed virtio-pci vendor capabilities: physical base of each region.
/// Region bases are `None` while the referenced BAR is unassigned.
struct CapRegions {
    common: Option<usize>,
    notify: Option<usize>,
    notify_stride: usize,
    isr: Option<usize>,
    /// BAR indices referenced by any capability.
    referenced_bars: Vec<usize>,
    /// True when at least one referenced BAR is unassigned (0).
    unassigned_bars: bool,
}

fn parse_caps(loc: &PciLoc) -> Option<CapRegions> {
    let mut common = None;
    let mut notify = None;
    let mut notify_stride = 0;
    let mut isr = None;
    let mut device = None;
    let mut referenced: Vec<usize> = Vec::new();
    let mut unassigned = false;

    let mut cap = pci_read8(loc.bus, loc.dev, loc.func, PCI_CAP_PTR) as usize;
    let mut hops = 0;
    while cap != 0 && cap != 0xFF && hops < 32 {
        hops += 1;
        let d0 = pci_read32(loc.bus, loc.dev, loc.func, cap as u16);
        let cap_id = d0 & 0xFF;
        let next = (d0 >> 8) & 0xFF;
        let cfg_type = (d0 >> 24) & 0xFF;
        common::info!(
            "vgpu: cap at {:#x}: id={} next={} type={}",
            cap, cap_id, next, cfg_type
        );
        if cap_id == PCI_CAP_VENDOR as u32 {
            let d1 = pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 4);
            let bar_idx = (d1 & 0xFF) as usize;
            common::info!(
                "vgpu: vendor cap: bar={} off={:#x} len={:#x}",
                bar_idx,
                pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 8),
                pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 12)
            );
            let cap_off = pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 8);
            if !referenced.contains(&bar_idx) {
                referenced.push(bar_idx);
            }
            match bar_phys(loc, bar_idx) {
                Some(base) => {
                    let phys = base + cap_off as usize;
                    match cfg_type {
                        t if t == CAP_TYPE_COMMON as u32 => common = Some(phys),
                        t if t == CAP_TYPE_NOTIFY as u32 => {
                            notify = Some(phys);
                            notify_stride = pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 16) as usize;
                        }
                        t if t == CAP_TYPE_ISR as u32 => isr = Some(phys),
                        t if t == CAP_TYPE_DEVICE as u32 => device = Some(phys),
                        _ => {}
                    }
                }
                None => unassigned = true,
            }
        }
        cap = next as usize;
    }

    if common.is_some() && notify.is_some() && isr.is_some() {
        common::info!(
            "vgpu: caps common={:#x} notify={:#x}+{} isr={:#x}",
            common.unwrap(), notify.unwrap(), notify_stride, isr.unwrap()
        );
    }
    if device.is_some() {
        common::info!("vgpu: device cfg at {:#x}", device.unwrap());
    }
    Some(CapRegions {
        common,
        notify,
        notify_stride,
        isr,
        referenced_bars: referenced,
        unassigned_bars: unassigned,
    })
}

/// Enable memory space + bus mastering for the device.
fn enable_device(loc: &PciLoc) {
    let cmd = pci_read32(loc.bus, loc.dev, loc.func, PCI_COMMAND);
    pci_write32(loc.bus, loc.dev, loc.func, PCI_COMMAND, cmd | 0x06);
}

// Per-arch PCI memory window the firmware/QEMU leaves free for BARs
// (from the device-tree `ranges` of the virt machine's PCIe node).
#[cfg(target_arch = "aarch64")]
const PCI_MEM_WINDOW: (usize, usize) = (0x1000_0000, 0x3eff_0000);
#[cfg(target_arch = "riscv64")]
const PCI_MEM_WINDOW: (usize, usize) = (0x4000_0000, 0x7fff_ffff);
#[cfg(target_arch = "loongarch64")]
const PCI_MEM_WINDOW: (usize, usize) = (0x4000_0000, 0x7fff_ffff);
#[cfg(target_arch = "x86_64")]
const PCI_MEM_WINDOW: (usize, usize) = (0xC000_0000, 0xFEFF_FFFF);

/// Allocation cursor for BARs we assign ourselves.
static mut BAR_CURSOR: usize = 0;

/// Assign a memory BAR: probe its size, allocate from the PCI memory
/// window (1 MiB granular, to match bridge window granularity) and write
/// the base address back. Returns the assigned base.
fn assign_bar(loc: &PciLoc, idx: usize) -> Option<usize> {
    let off = PCI_BAR_BASE + (idx as u16) * 4;
    let bar = pci_read32(loc.bus, loc.dev, loc.func, off);
    if bar & 1 != 0 {
        return None; // I/O space
    }
    let is64 = (bar >> 1) & 3 == 2; // type bits [2:1]
    common::info!(
        "vgpu: BAR{} raw lo={:#x} hi={:#x}",
        idx,
        bar,
        pci_read32(loc.bus, loc.dev, loc.func, off + 4)
    );

    // Probe the size by writing all-ones and reading back.
    pci_write32(loc.bus, loc.dev, loc.func, off, 0xFFFF_FFFF);
    let sz_lo = pci_read32(loc.bus, loc.dev, loc.func, off);
    let size: u64;
    if is64 {
        pci_write32(loc.bus, loc.dev, loc.func, off + 4, 0xFFFF_FFFF);
        let sz_hi = pci_read32(loc.bus, loc.dev, loc.func, off + 4);
        size = (!((sz_hi as u64) << 32 | (sz_lo & 0xFFFF_FFF0) as u64)) + 1;
        // Restore the upper half for now; re-written below.
        pci_write32(loc.bus, loc.dev, loc.func, off + 4, 0);
    } else {
        size = (!(sz_lo & 0xFFFF_FFF0) as u64) + 1;
    }
    if size == 0 || size > 0x1000_0000 {
        common::warn!("vgpu: BAR{} has bogus size {:#x}", idx, size);
        return None;
    }

    // Allocate (1 MiB-aligned).
    let base = unsafe {
        if BAR_CURSOR < PCI_MEM_WINDOW.0 {
            BAR_CURSOR = PCI_MEM_WINDOW.0;
        }
        let b = (BAR_CURSOR + 0xFFFFF) & !0xFFFFF;
        BAR_CURSOR = b + size as usize;
        b
    };
    if base + size as usize > PCI_MEM_WINDOW.1 {
        common::warn!("vgpu: PCI memory window exhausted");
        return None;
    }

    pci_write32(loc.bus, loc.dev, loc.func, off, base as u32 | (bar & 0xF));
    if is64 {
        pci_write32(loc.bus, loc.dev, loc.func, off + 4, (base >> 32) as u32);
    }
    common::info!("vgpu: assigned BAR{} = {:#x} (size {:#x})", idx, base, size);
    Some(base)
}

/// Program every root-port bridge on bus 0 to forward the PCI memory
/// window, so transactions reach devices behind the root ports.
fn program_root_ports() {
    for dev in 0u8..32 {
        for func in 0u8..8 {
            let id = pci_read32(0, dev, func, PCI_VENDOR_DEVICE);
            if id == 0xFFFF_FFFF {
                if func == 0 {
                    break;
                }
                continue;
            }
            if id == 0 {
                continue;
            }
            let class = pci_read32(0, dev, func, 0x08);
            let base_class = (class >> 24) & 0xFF;
            let sub_class = (class >> 16) & 0xFF;
            if base_class == 0x06 && sub_class == 0x04 {
                // PCI-to-PCI bridge: memory base/limit registers at 0x20/0x22.
                let b = (((PCI_MEM_WINDOW.0 >> 20) as u32) << 4) & 0xFFF0;
                let l = (((PCI_MEM_WINDOW.1 >> 20) as u32) << 4 | 0xF) & 0xFFF0;
                pci_write32(0, dev, func, 0x20, (l << 16) | b);
                // Enable memory forwarding in the bridge command register.
                let cmd = pci_read32(0, dev, func, PCI_COMMAND);
                pci_write32(0, dev, func, PCI_COMMAND, cmd | 0x06);
                common::info!(
                    "vgpu: root port {:02x}:{:02x}.{} window [{:#x},{:#x})",
                    0, dev, func, PCI_MEM_WINDOW.0, PCI_MEM_WINDOW.1
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Region access through the fixmap
// ---------------------------------------------------------------------------

#[inline(always)]
fn rr8(base: usize, off: usize) -> u8 {
    unsafe { ptr::read_volatile((base + off) as *const u8) }
}
#[inline(always)]
fn rr16(base: usize, off: usize) -> u16 {
    unsafe { ptr::read_volatile((base + off) as *const u16) }
}
#[inline(always)]
fn rr32(base: usize, off: usize) -> u32 {
    unsafe { ptr::read_volatile((base + off) as *const u32) }
}
#[inline(always)]
fn wr8(base: usize, off: usize, v: u8) {
    unsafe { ptr::write_volatile((base + off) as *mut u8, v) }
}
#[inline(always)]
fn wr16(base: usize, off: usize, v: u16) {
    unsafe { ptr::write_volatile((base + off) as *mut u16, v) }
}
#[inline(always)]
fn wr32(base: usize, off: usize, v: u32) {
    unsafe { ptr::write_volatile((base + off) as *mut u32, v) }
}
#[inline(always)]
fn wr64(base: usize, off: usize, v: u64) {
    unsafe { ptr::write_volatile((base + off) as *mut u64, v) }
}

/// Map one physical region into a fixmap entry, return the virtual address.
fn map_region(idx: FixmapIndex, phys: usize) -> Option<usize> {
    let page = phys & !0xFFF;
    fixmap::set_mapping(idx, page);
    Some(idx.virt_addr() + (phys & 0xFFF))
}

// ---------------------------------------------------------------------------
// Split virtqueue
// ---------------------------------------------------------------------------

/// Control virtqueue state. All buffers live in identity-mapped RAM;
/// `desc/avail/used` are physical addresses (written into the device's
/// common config) while CPU access goes through `arch::phys_to_virt`.
struct CtrlQueue {
    vaddr: usize,
    size: u16,
    notify_addr: usize, // virtual address of this queue's notify register
    next_avail: u16,
}

impl CtrlQueue {
    fn avail_flags(&self) -> usize {
        self.vaddr + self.size as usize * DESC_SIZE
    }
    fn avail_idx(&self) -> usize {
        self.avail_flags() + 2
    }
    fn avail_ring(&self) -> usize {
        // avail layout: flags(u16) @0, idx(u16) @2, ring[size] @4
        self.avail_flags() + 4
    }
    fn used_off(&self) -> usize {
        // used ring directly after the avail ring, 4-byte aligned
        let avail_bytes = 6 + self.size as usize * 2;
        let off = self.size as usize * DESC_SIZE + avail_bytes;
        (off + 3) & !3
    }
    fn used_idx(&self) -> usize {
        self.vaddr + self.used_off() + 2
    }
    fn used_ring(&self) -> usize {
        self.vaddr + self.used_off() + 4
    }

    /// Write one descriptor.
    unsafe fn set_desc(&self, i: u16, addr: u64, len: u32, flags: u16, next: u16) {
        let d = self.vaddr + (i as usize) * DESC_SIZE;
        wr64(d, 0, addr);
        wr32(d, 8, len);
        wr16(d, 12, flags);
        wr16(d, 14, next);
    }

    /// Submit a descriptor chain starting at `head` and notify the device.
    fn submit(&mut self) {
        // avail ring entry, then publish the new avail->idx
        let slot = (self.next_avail as usize) % self.size as usize;
        wr16(self.avail_ring(), slot * 2, 0);
        self.next_avail = self.next_avail.wrapping_add(1);
        fence(Ordering::Release);
        wr16(self.avail_idx(), 0, self.next_avail);

        // notify (value ignored by QEMU; the subregion selects the queue)
        fence(Ordering::SeqCst);
        wr16(self.notify_addr, 0, 0);
    }

    /// Poll the used ring until the device has consumed our submission.
    /// Returns after `max_polls` spins regardless (bounded wait).
    fn wait_used(&self, max_polls: usize) -> bool {
        let target = self.next_avail;
        for _ in 0..max_polls {
            if rr16(self.used_idx(), 0) == target {
                fence(Ordering::Acquire);
                let slot = target.wrapping_sub(1) as usize % self.size as usize;
                let head = rr32(self.used_ring(), slot * 8);
                let len = rr32(self.used_ring(), slot * 8 + 4) as usize;
                return head == 0 && (CTRL_HDR_SIZE..=PAGE_SIZE).contains(&len);
            }
            core::hint::spin_loop();
        }
        false
    }
}

// ---------------------------------------------------------------------------
// VirtioGpu driver
// ---------------------------------------------------------------------------

pub struct VirtioGpu {
    // common config virtual address
    common: usize,
    // notify region virtual base + per-queue stride
    notify: usize,
    notify_stride: usize,

    queue: Option<CtrlQueue>,

    // command/resp scratch pages (physical addresses)
    cmd_pages: Vec<usize>,
    resp_page: usize,

    // shadow framebuffer: one physical page per slice
    fb_pages: Vec<usize>,
    fb_bytes: usize,
    width: u32,
    height: u32,

    /// Sarasa-font text console over the shadow framebuffer (same font
    /// and metrics as the x86_64 `fbcon`).
    con: Option<TextConsole<GpuFb>>,

    ready: bool,
}

unsafe impl Send for VirtioGpu {}

impl VirtioGpu {
    pub fn new() -> Self {
        Self {
            common: 0,
            notify: 0,
            notify_stride: 0,
            queue: None,
            cmd_pages: Vec::new(),
            resp_page: 0,
            fb_pages: Vec::new(),
            fb_bytes: 0,
            width: 0,
            height: 0,
            con: None,
            ready: false,
        }
    }

    // --- common config helpers ---

    unsafe fn status(&self) -> u8 {
        rr8(self.common, CFG_DEVICE_STATUS)
    }
    unsafe fn set_status(&self, s: u8) {
        wr8(self.common, CFG_DEVICE_STATUS, s);
    }

    unsafe fn read_device_features(&self, sel: u32) -> u32 {
        wr32(self.common, CFG_DEVICE_FEATURES_SEL, sel);
        rr32(self.common, CFG_DEVICE_FEATURES)
    }
    unsafe fn write_driver_features(&self, sel: u32, val: u32) {
        wr32(self.common, CFG_DRIVER_FEATURES_SEL, sel);
        wr32(self.common, CFG_DRIVER_FEATURES, val);
    }

    unsafe fn select_queue(&self, i: u16) {
        wr16(self.common, CFG_QUEUE_SEL, i);
    }

    // --- command submission ---

    /// Write `data` into the command pages and return the number of
    /// descriptors it spans.
    unsafe fn store_payload(&self, data: &[u8]) -> Option<u16> {
        let mut written = 0usize;
        let mut desc = 0u16;
        while written < data.len() {
            if desc as usize >= self.cmd_pages.len() {
                return None;
            }
            let page = self.cmd_pages[desc as usize];
            let vaddr = arch::current::phys_to_virt(page);
            let chunk = core::cmp::min(PAGE_SIZE, data.len() - written);
            // Copy chunk into the page. The source may be non-contiguous
            // across pages, so copy per byte region directly.
            for k in 0..chunk {
                unsafe {
                    ptr::write_volatile((vaddr + k) as *mut u8, data[written + k]);
                }
            }
            written += chunk;
            desc += 1;
        }
        // Keep the rest of the chain: remaining descriptors get zero-length
        // padding? No — we only chain as many descriptors as we used. The
        // caller chains exactly `desc` descriptors.
        Some(desc)
    }

    /// Submit one control command and wait for its response.
    /// `payload` is the command body after the 24-byte header.
    /// Returns the response type field.
    unsafe fn send_cmd(&mut self, cmd: u32, payload: &[u8]) -> GpuResult<u32> {
        let total = CTRL_HDR_SIZE + payload.len();
        if total > self.cmd_pages.len() * PAGE_SIZE {
            return Err(GpuError::InvalidMode);
        }

        // Build the request in the command pages (header first).
        let mut req = Vec::with_capacity(total);
        req.push((cmd & 0xFF) as u8);
        req.push(((cmd >> 8) & 0xFF) as u8);
        req.push(((cmd >> 16) & 0xFF) as u8);
        req.push(((cmd >> 24) & 0xFF) as u8);
        // flags = 0
        req.extend_from_slice(&0u32.to_le_bytes());
        // fence_id = 0
        req.extend_from_slice(&0u64.to_le_bytes());
        // ctx_id = 0
        req.extend_from_slice(&0u32.to_le_bytes());
        // ring_idx + padding = 0
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(payload);

        let n_cmd = unsafe { self.store_payload(&req).ok_or(GpuError::NoMemory)? };

        let q = self.queue.as_mut().ok_or(GpuError::InitFailed)?;

        // Descriptor chain: n_cmd request descriptors (NEXT), then one
        // writable response descriptor.
        let mut i = 0u16;
        while (i as usize) < n_cmd as usize {
            let start = i as usize * PAGE_SIZE;
            let end = core::cmp::min(total, start + PAGE_SIZE);
            let len = (end - start) as u32;
            let addr = self.cmd_pages[i as usize] as u64;
            unsafe {
                q.set_desc(
                    i,
                    addr,
                    len,
                    DESC_FLAG_NEXT,
                    i + 1,
                );
            }
            i += 1;
        }
        // response descriptor (writable)
        unsafe {
            q.set_desc(
                i,
                self.resp_page as u64,
                PAGE_SIZE as u32,
                DESC_FLAG_WRITE,
                0,
            );
        }

        q.submit();
        if !q.wait_used(20_000_000) {
            let status = unsafe { self.status() };
            unsafe { self.set_status(status | STATUS_FAILED) };
            self.ready = false;
            arch::serial::write_str("vgpu: invalid or missing control queue completion\n");
            return Err(GpuError::InitFailed);
        }

        let resp_v = arch::current::phys_to_virt(self.resp_page);
        Ok(rr32(resp_v, 0))
    }

    // --- virtio-gpu commands ---

    unsafe fn get_display_info(&mut self) -> GpuResult<(u32, u32)> {
        let resp = unsafe { self.send_cmd(CMD_GET_DISPLAY_INFO, &[])? };
        if resp != RESP_OK_DISPLAY_INFO {
            common::warn!("vgpu: GET_DISPLAY_INFO resp={:#x}", resp);
            return Err(GpuError::InitFailed);
        }
        // resp_display_info: hdr(24) + pmodes[] (rect 16 + enabled 4 + flags 4)
        let v = arch::current::phys_to_virt(self.resp_page);
        let w = rr32(v, 24 + 8);
        let h = rr32(v, 24 + 12);
        let enabled = rr32(v, 24 + 16);
        if enabled == 0 || w == 0 || h == 0 {
            common::warn!(
                "vgpu: no enabled display ({}x{}, enabled={})",
                w, h, enabled
            );
            return Err(GpuError::NoDevice);
        }
        Ok((w, h))
    }

    unsafe fn resource_create_2d(&mut self, w: u32, h: u32) -> GpuResult<()> {
        let mut payload = [0u8; 16];
        payload[0..4].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        payload[4..8].copy_from_slice(&FORMAT_B8G8R8X8_UNORM.to_le_bytes());
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        let resp = unsafe { self.send_cmd(CMD_RESOURCE_CREATE_2D, &payload)? };
        if resp != RESP_OK_NODATA {
            common::warn!("vgpu: RESOURCE_CREATE_2D resp={:#x}", resp);
            return Err(GpuError::InitFailed);
        }
        Ok(())
    }

    unsafe fn resource_attach_backing(&mut self, pages: &[usize], page_bytes: usize) -> GpuResult<()> {
        // payload: hdr + resource_id + nr_entries + entries[]
        let mut payload = Vec::with_capacity(8 + 8 + pages.len() * 16);
        payload.extend_from_slice(&RESOURCE_ID.to_le_bytes());
        payload.extend_from_slice(&(pages.len() as u32).to_le_bytes());
        for &p in pages {
            payload.extend_from_slice(&(p as u64).to_le_bytes());
            payload.extend_from_slice(&(page_bytes as u32).to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes()); // padding
        }
        let resp = unsafe { self.send_cmd(CMD_RESOURCE_ATTACH_BACKING, &payload)? };
        if resp != RESP_OK_NODATA {
            common::warn!("vgpu: RESOURCE_ATTACH_BACKING resp={:#x}", resp);
            return Err(GpuError::InitFailed);
        }
        Ok(())
    }

    unsafe fn set_scanout(&mut self, w: u32, h: u32) -> GpuResult<()> {
        let mut payload = [0u8; 24];
        // rect
        payload[0..4].copy_from_slice(&0u32.to_le_bytes());
        payload[4..8].copy_from_slice(&0u32.to_le_bytes());
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        payload[16..20].copy_from_slice(&SCANOUT_ID.to_le_bytes());
        payload[20..24].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        let resp = unsafe { self.send_cmd(CMD_SET_SCANOUT, &payload)? };
        if resp != RESP_OK_NODATA {
            common::warn!("vgpu: SET_SCANOUT resp={:#x}", resp);
            return Err(GpuError::InitFailed);
        }
        Ok(())
    }

    /// Copy a region of the guest backing storage into the host-side image.
    ///
    /// QEMU's 2D scanout displays the host-side pixman image allocated at
    /// RESOURCE_CREATE_2D time; the guest backing memory is only read when a
    /// TRANSFER_TO_HOST_2D command copies it into that image. Every
    /// RESOURCE_FLUSH must therefore be preceded by a transfer, or the
    /// screen shows the (initially all-black) host image.
    unsafe fn transfer_toh_2d(&mut self, x: u32, y: u32, w: u32, h: u32) -> GpuResult<()> {
        // payload: rect(16) + offset(u64) + resource_id + padding
        let mut payload = [0u8; 32];
        payload[0..4].copy_from_slice(&x.to_le_bytes());
        payload[4..8].copy_from_slice(&y.to_le_bytes());
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        let off = ((y as usize) * (self.width as usize) + x as usize) * 4;
        payload[16..24].copy_from_slice(&(off as u64).to_le_bytes());
        payload[24..28].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        payload[28..32].copy_from_slice(&0u32.to_le_bytes()); // padding
        let resp = unsafe { self.send_cmd(CMD_TRANSFER_TO_HOST_2D, &payload)? };
        if resp != RESP_OK_NODATA {
            return Err(GpuError::InitFailed);
        }
        Ok(())
    }

    unsafe fn resource_flush(&mut self, x: u32, y: u32, w: u32, h: u32) -> GpuResult<()> {
        unsafe { self.transfer_toh_2d(x, y, w, h)? };
        let mut payload = [0u8; 24];
        payload[0..4].copy_from_slice(&x.to_le_bytes());
        payload[4..8].copy_from_slice(&y.to_le_bytes());
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        payload[16..20].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        payload[20..24].copy_from_slice(&0u32.to_le_bytes()); // padding
        let resp = unsafe { self.send_cmd(CMD_RESOURCE_FLUSH, &payload)? };
        if resp != RESP_OK_NODATA {
            return Err(GpuError::InitFailed);
        }
        Ok(())
    }

    // --- shadow framebuffer text rendering ---
}

/// Pixel sink over the scattered-page shadow framebuffer.
///
/// The shadow buffer is a `Vec` of independent physical pages, so a
/// contiguous slice does not exist; every access resolves through the
/// page table with a one-page lookaside cache (sequential access, as in
/// glyph blits and scroll copies, hits the same page for long runs).
struct GpuFb {
    pages: Vec<usize>,
    w: usize,
    h: usize,
    cache_idx: usize,
    cache_virt: usize,
}

impl GpuFb {
    fn new(pages: Vec<usize>, w: usize, h: usize) -> Self {
        GpuFb { pages, w, h, cache_idx: usize::MAX, cache_virt: 0 }
    }

    #[inline(always)]
    fn page_virt(&mut self, off: usize) -> Option<usize> {
        let page = off / PAGE_SIZE;
        if page >= self.pages.len() {
            return None;
        }
        if page != self.cache_idx {
            self.cache_virt = arch::current::phys_to_virt(self.pages[page]);
            self.cache_idx = page;
        }
        Some(self.cache_virt + off % PAGE_SIZE)
    }
}

impl FbSink for GpuFb {
    fn dims(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    fn write_pixel(&mut self, x: usize, y: usize, px: u32) {
        if x >= self.w || y >= self.h {
            return;
        }
        let off = (y * self.w + x) * 4;
        if let Some(v) = self.page_virt(off) {
            unsafe { ptr::write_volatile(v as *mut u32, px.to_le()) };
        }
    }

    fn read_pixel(&mut self, x: usize, y: usize) -> u32 {
        if x >= self.w || y >= self.h {
            return 0;
        }
        let off = (y * self.w + x) * 4;
        match self.page_virt(off) {
            Some(v) => unsafe { u32::from_le(ptr::read_volatile(v as *const u32)) },
            None => 0,
        }
    }
}

impl GpuDriver for VirtioGpu {
    fn name(&self) -> &'static str {
        "virtio-gpu"
    }

    fn init(&mut self) -> GpuResult<()> {
        // 1. Find the device on the PCI bus.
        let loc = find_virtio_gpu().ok_or(GpuError::NoDevice)?;
        enable_device(&loc);

        // 2. Parse the vendor capability list; assign any unassigned BARs
        //    it references (UEFI skips non-boot devices behind root ports),
        //    then program the root-port memory windows.
        let mut caps = parse_caps(&loc).ok_or(GpuError::NoDevice)?;
        if caps.common.is_none() || caps.notify.is_none() || caps.isr.is_none() {
            if !caps.unassigned_bars {
                common::warn!("vgpu: missing virtio-pci capabilities");
                return Err(GpuError::NoDevice);
            }
            common::info!("vgpu: assigning BARs and programming root ports");
            for idx in caps.referenced_bars.iter() {
                assign_bar(&loc, *idx);
            }
            program_root_ports();
            caps = parse_caps(&loc).ok_or(GpuError::NoDevice)?;
        }
        let caps_common = caps.common.ok_or(GpuError::NoDevice)?;
        let caps_notify = caps.notify.ok_or(GpuError::NoDevice)?;
        let caps_isr = caps.isr.ok_or(GpuError::NoDevice)?;
        let common = map_region(FixmapIndex::VirtGpuCommon, caps_common)
            .ok_or(GpuError::InitFailed)?;
        let notify = map_region(FixmapIndex::VirtGpuNotify, caps_notify)
            .ok_or(GpuError::InitFailed)?;
        let _isr = map_region(FixmapIndex::VirtGpuIsr, caps_isr)
            .ok_or(GpuError::InitFailed)?;
        self.common = common;
        self.notify = notify;
        self.notify_stride = caps.notify_stride;

        common::info!("vgpu: step3: reset device");
        // 3. Reset the device, then run the driver status state machine.
        unsafe { self.set_status(0) };
        let st = unsafe { self.status() };
        if st & STATUS_FAILED != 0 {
            return Err(GpuError::InitFailed);
        }
        unsafe { self.set_status(STATUS_ACKNOWLEDGE) };
        unsafe { self.set_status(STATUS_ACKNOWLEDGE | STATUS_DRIVER) };

        common::info!("vgpu: step4: feature negotiation");
        // 4. Feature negotiation: accept only VIRTIO_F_VERSION_1 (word 1).
        let dev_feat = unsafe { self.read_device_features(VIRTIO_F_VERSION_1_WORD) };
        if dev_feat & VIRTIO_F_VERSION_1_BIT == 0 {
            common::warn!("vgpu: device does not offer VERSION_1 (word1={:#x})", dev_feat);
            return Err(GpuError::InitFailed);
        }
        unsafe { self.write_driver_features(0, 0) };
        unsafe { self.write_driver_features(VIRTIO_F_VERSION_1_WORD, VIRTIO_F_VERSION_1_BIT) };
        unsafe { self.set_status(STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK) };
        let st = unsafe { self.status() };
        if st & STATUS_FEATURES_OK == 0 {
            common::warn!("vgpu: FEATURES_OK not accepted");
            return Err(GpuError::InitFailed);
        }

        common::info!("vgpu: step5: alloc scratch pages");
        // 5. Allocate command and response scratch pages.
        self.cmd_pages.clear();
        for _ in 0..CMD_PAGES {
            let p = crate::mm::mm_phys_alloc().ok_or(GpuError::NoMemory)?;
            self.cmd_pages.push(p);
        }
        self.resp_page = crate::mm::mm_phys_alloc().ok_or(GpuError::NoMemory)?;

        common::info!("vgpu: step6: setup ctrl queue");
        // Sanity check the common-config layout: virtio-gpu has two queues
        // (control + cursor); a wrong offset would read garbage here.
        let nq = rr16(self.common, CFG_NUM_QUEUES);
        if nq != 2 {
            common::warn!("vgpu: num_queues={} (expected 2) - layout mismatch?", nq);
        }
        // 6. Set up the control virtqueue (queue 0).
        unsafe { self.select_queue(0) };
        let max = rr16(self.common, CFG_QUEUE_SIZE);
        if max as usize <= self.cmd_pages.len() {
            common::warn!("vgpu: control queue unavailable");
            return Err(GpuError::InitFailed);
        }
        let size = if max < QUEUE_SIZE { max } else { QUEUE_SIZE };
        let notify_off = rr16(self.common, CFG_QUEUE_NOTIFY_OFF);

        // One page holds desc + avail + used for 64 entries.
        let q_phys = crate::mm::phys::alloc().ok_or(GpuError::NoMemory)?;
        let q_virt = arch::current::phys_to_virt(q_phys);
        unsafe {
            core::ptr::write_bytes(q_virt as *mut u8, 0, PAGE_SIZE);
        }

        let q = CtrlQueue {
            vaddr: q_virt,
            size,
            notify_addr: notify + notify_off as usize * self.notify_stride,
            next_avail: 0,
        };

        wr16(self.common, CFG_QUEUE_SIZE, size);
        wr64(self.common, CFG_QUEUE_DESC, q_phys as u64);
        wr64(self.common, CFG_QUEUE_AVAIL, (q_phys + q.avail_off_phys()) as u64);
        wr64(self.common, CFG_QUEUE_USED, (q_phys + q.used_off_phys()) as u64);
        wr16(self.common, CFG_QUEUE_ENABLE, 1);
        let mut tries = 0;
        while rr16(self.common, CFG_QUEUE_ENABLE) != 1 && tries < 1_000_000 {
            tries += 1;
            core::hint::spin_loop();
        }
        if rr16(self.common, CFG_QUEUE_ENABLE) != 1 {
            common::warn!("vgpu: queue enable failed");
            return Err(GpuError::InitFailed);
        }
        common::info!(
            "vgpu: ctrl queue size={} notify_off={} queue_page={:#x}",
            size, notify_off, q_phys
        );
        self.queue = Some(q);

        common::info!("vgpu: step7: DRIVER_OK");
        // 7. Go live.
        unsafe {
            self.set_status(
                STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
            )
        };

        common::info!("vgpu: step8: get display info");
        // 8. Query the display geometry.
        let (w, h) = unsafe { self.get_display_info()? };
        common::info!("vgpu: display {}x{}", w, h);

        // 9. Allocate the shadow framebuffer (page per 4 KiB slice).
        let fb_bytes = (w as usize) * (h as usize) * 4;
        let npages = (fb_bytes + PAGE_SIZE - 1) / PAGE_SIZE;
        self.fb_pages.clear();
        for _ in 0..npages {
            let p = crate::mm::mm_phys_alloc().ok_or(GpuError::NoMemory)?;
            self.fb_pages.push(p);
        }
        self.fb_bytes = fb_bytes;
        self.width = w;
        self.height = h;
        for &p in &self.fb_pages {
            let v = arch::current::phys_to_virt(p);
            unsafe { core::ptr::write_bytes(v as *mut u8, 0, PAGE_SIZE) };
        }

        // Sarasa-font text console over the shadow framebuffer — the same
        // font, size and colors as the x86_64 `fbcon`, so non-x86 console
        // output aligns with the x86_64 console.
        let sink = GpuFb::new(self.fb_pages.clone(), w as usize, h as usize);
        match TextConsole::new(sink) {
            Some(con) => self.con = Some(con),
            None => common::warn!("vgpu: font console unavailable; text output disabled"),
        }

        // 10. Bind the framebuffer to the scanout.
        unsafe { self.resource_create_2d(w, h)? };
        let pages = self.fb_pages.clone();
        unsafe { self.resource_attach_backing(&pages, PAGE_SIZE)? };
        unsafe { self.set_scanout(w, h)? };
        unsafe { self.resource_flush(0, 0, w, h)? };

        self.ready = true;
        common::info!("vgpu: console ready ({} pages)", npages);
        Ok(())
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn putc(&mut self, b: u8) {
        if !self.ready {
            return;
        }
        let Some(con) = self.con.as_mut() else {
            return;
        };
        con.putc(b);
        self.flush_dirty();
    }

    fn write_bytes(&mut self, buf: &[u8]) {
        if !self.ready {
            return;
        }
        let Some(con) = self.con.as_mut() else {
            return;
        };
        for &b in buf {
            con.putc(b);
        }
        // One flush per batch keeps the virtqueue load low.
        self.flush_dirty();
    }

    fn flush(&mut self) {
        if self.ready {
            self.flush_dirty();
        }
    }

    fn clear_screen(&mut self) {
        if self.ready {
            if let Some(con) = self.con.as_mut() {
                con.clear_screen();
            }
            self.flush_dirty();
        }
    }

    fn available(&self) -> bool {
        self.ready && self.con.is_some()
    }

    fn columns(&self) -> Option<usize> {
        self.con.as_ref().map(TextConsole::columns)
    }

    fn at_line_start(&self) -> bool {
        self.con.as_ref().map(|c| c.at_line_start()).unwrap_or(true)
    }
}

impl VirtioGpu {
    /// Push the console's dirty rectangle back to the scanout.
    fn flush_dirty(&mut self) {
        let Some(con) = self.con.as_mut() else {
            return;
        };
        if let Some((x, y, w, h)) = con.take_dirty() {
            let x = x.min(self.width.saturating_sub(1));
            let y = y.min(self.height.saturating_sub(1));
            let w = w.min(self.width - x).max(1);
            let h = h.min(self.height - y).max(1);
            if unsafe { self.resource_flush(x, y, w, h) }.is_err() {
                arch::serial::write_str("vgpu: failed to update the scanout\n");
            }
        }
    }
}

impl CtrlQueue {
    /// Offset of the avail ring within the queue page (physical view).
    fn avail_off_phys(&self) -> usize {
        self.size as usize * DESC_SIZE
    }
    /// Offset of the used ring within the queue page (physical view).
    fn used_off_phys(&self) -> usize {
        let avail_bytes = 6 + self.size as usize * 2;
        let off = self.size as usize * DESC_SIZE + avail_bytes;
        (off + 3) & !3
    }
}
