//! Kernel-side virtio-input (keyboard) driver — modern virtio-pci, device
//! ID 0x1052.
//!
//! Gives the non-x86 consoles a real input path: QEMU's `virtio-keyboard-pci`
//! sits on a PCIe root port just like virtio-gpu; this driver enumerates it
//! through ECAM, maps the virtio-pci common/notify/isr regions through the
//! fixmap, posts a ring of event buffers on the `eventq` and polls the used
//! ring on every timer tick (polling keeps us off the platform interrupt
//! controller — the GIC/PLIC lines are not routed yet).
//!
//! Events are `virtio_input_event { type: u16, code: u16, value: u32 }`.
//! EV_KEY uses Linux input codes and reports release, press and repeat.

use alloc::vec::Vec;
use core::ptr;
use core::sync::atomic::{fence, Ordering};

use arch;
use common;
use crate::mm::fixmap::{self, FixmapIndex};

// ---------------------------------------------------------------------------
// PCI / virtio constants (mirrors gpu::virtio)
// ---------------------------------------------------------------------------

const VIRTIO_VENDOR_ID: u32 = 0x1AF4;
const VIRTIO_INPUT_DEVICE_ID: u32 = 0x1052; // modern virtio-input-pci (0x1040 + VIRTIO_ID_INPUT 18)

const PCI_VENDOR_DEVICE: u16 = 0x00;
const PCI_COMMAND: u16 = 0x04;
const PCI_BAR_BASE: u16 = 0x10;
const PCI_CAP_PTR: u16 = 0x34;

const PCI_CAP_VENDOR: u8 = 0x09;

const CAP_TYPE_COMMON: u8 = 1;
const CAP_TYPE_NOTIFY: u8 = 2;
const CAP_TYPE_ISR: u8 = 3;

const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;
const STATUS_FAILED: u8 = 128;

const VIRTIO_F_VERSION_1_WORD: u32 = 1;
const VIRTIO_F_VERSION_1_BIT: u32 = 1 << 0;

// Common config field offsets (virtio spec 1.0, section 4.1.4.3)
const CFG_DEVICE_FEATURES_SEL: usize = 0x00;
const CFG_DEVICE_FEATURES: usize = 0x04;
const CFG_DRIVER_FEATURES_SEL: usize = 0x08;
const CFG_DRIVER_FEATURES: usize = 0x0c;
const CFG_NUM_QUEUES: usize = 0x12;
const CFG_DEVICE_STATUS: usize = 0x14;
const CFG_QUEUE_SEL: usize = 0x16;
const CFG_QUEUE_SIZE: usize = 0x18;
const CFG_QUEUE_ENABLE: usize = 0x1c;
const CFG_QUEUE_NOTIFY_OFF: usize = 0x1e;
const CFG_QUEUE_DESC: usize = 0x20;
const CFG_QUEUE_AVAIL: usize = 0x28;
const CFG_QUEUE_USED: usize = 0x30;

// virtio-input event types (Linux uapi)
const EV_KEY: u16 = 0x01;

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

// ---------------------------------------------------------------------------
// PCI configuration access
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

#[derive(Debug, Clone, Copy)]
struct PciLoc {
    bus: u8,
    dev: u8,
    func: u8,
}

fn find_virtio_input() -> Option<PciLoc> {
    for bus in 0u8..8 {
        for dev in 0u8..32 {
            let id = pci_read32(bus, dev, 0, PCI_VENDOR_DEVICE);
            if id == 0xFFFF_FFFF || id == 0 {
                continue;
            }
            let vendor = id & 0xFFFF;
            let device = (id >> 16) & 0xFFFF;
            if vendor == VIRTIO_VENDOR_ID && device == VIRTIO_INPUT_DEVICE_ID {
                common::info!(
                    "vkey: found virtio-keyboard at {:02x}:{:02x}.0",
                    bus,
                    dev
                );
                return Some(PciLoc { bus, dev, func: 0 });
            }
        }
    }
    None
}

fn bar_phys(loc: &PciLoc, idx: usize) -> Option<usize> {
    let off = PCI_BAR_BASE + (idx as u16) * 4;
    let bar = pci_read32(loc.bus, loc.dev, loc.func, off);
    if bar & 1 != 0 {
        return None; // I/O space
    }
    let mut base = (bar & 0xFFFF_FFF0) as usize;
    if (bar >> 1) & 3 == 2 {
        let hi = pci_read32(loc.bus, loc.dev, loc.func, off + 4);
        base |= (hi as usize) << 32;
    }
    if base == 0 {
        return None;
    }
    Some(base)
}

struct CapRegions {
    common: Option<usize>,
    notify: Option<usize>,
    notify_stride: usize,
    isr: Option<usize>,
    referenced_bars: Vec<usize>,
    unassigned_bars: bool,
}

fn parse_caps(loc: &PciLoc) -> Option<CapRegions> {
    let mut common = None;
    let mut notify = None;
    let mut notify_stride = 0;
    let mut isr = None;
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
        if cap_id == PCI_CAP_VENDOR as u32 {
            let d1 = pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 4);
            let bar_idx = (d1 & 0xFF) as usize;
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
                            notify_stride = pci_read32(loc.bus, loc.dev, loc.func, cap as u16 + 12)
                                as usize;
                        }
                        t if t == CAP_TYPE_ISR as u32 => isr = Some(phys),
                        _ => {}
                    }
                }
                None => unassigned = true,
            }
        }
        cap = next as usize;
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

fn enable_device(loc: &PciLoc) {
    let cmd = pci_read32(loc.bus, loc.dev, loc.func, PCI_COMMAND);
    pci_write32(loc.bus, loc.dev, loc.func, PCI_COMMAND, cmd | 0x06);
}

// Per-arch PCI memory window (same values as the GPU driver).
#[cfg(target_arch = "aarch64")]
const PCI_MEM_WINDOW: (usize, usize) = (0x1000_0000, 0x3eff_0000);
#[cfg(target_arch = "riscv64")]
const PCI_MEM_WINDOW: (usize, usize) = (0x4000_0000, 0x7fff_ffff);
#[cfg(target_arch = "loongarch64")]
const PCI_MEM_WINDOW: (usize, usize) = (0x4000_0000, 0x7fff_ffff);
#[cfg(target_arch = "x86_64")]
const PCI_MEM_WINDOW: (usize, usize) = (0xC000_0000, 0xFEFF_FFFF);

fn assign_bar(loc: &PciLoc, idx: usize, cursor: &mut usize) -> Option<usize> {
    let off = PCI_BAR_BASE + (idx as u16) * 4;
    let bar = pci_read32(loc.bus, loc.dev, loc.func, off);
    if bar & 1 != 0 {
        return None;
    }
    let is64 = (bar >> 1) & 3 == 2;

    // Probe the size by writing all-ones and reading back.
    pci_write32(loc.bus, loc.dev, loc.func, off, 0xFFFF_FFFF);
    let sz_lo = pci_read32(loc.bus, loc.dev, loc.func, off);
    let size: u64;
    if is64 {
        pci_write32(loc.bus, loc.dev, loc.func, off + 4, 0xFFFF_FFFF);
        let sz_hi = pci_read32(loc.bus, loc.dev, loc.func, off + 4);
        size = (!((sz_hi as u64) << 32 | (sz_lo & 0xFFFF_FFF0) as u64)) + 1;
        pci_write32(loc.bus, loc.dev, loc.func, off + 4, 0);
    } else {
        size = (!(sz_lo & 0xFFFF_FFF0)).wrapping_add(1) as u64;
    }
    if size == 0 || size > 0x1000_0000 {
        common::warn!("vkey: BAR{} has bogus size {:#x}", idx, size);
        return None;
    }

    let alignment = (size as usize).max(0x100000);
    let base = (*cursor + alignment - 1) & !(alignment - 1);
    if base + size as usize > PCI_MEM_WINDOW.1 {
        common::warn!("vkey: PCI memory window exhausted");
        return None;
    }

    pci_write32(loc.bus, loc.dev, loc.func, off, base as u32 | (bar & 0xF));
    if is64 {
        pci_write32(loc.bus, loc.dev, loc.func, off + 4, (base >> 32) as u32);
    }
    *cursor = base + size as usize;
    common::info!("vkey: assigned BAR{} = {:#x} (size {:#x})", idx, base, size);
    Some(base)
}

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
                let b = (((PCI_MEM_WINDOW.0 >> 20) as u32) << 4) & 0xFFF0;
                let l = (((PCI_MEM_WINDOW.1 >> 20) as u32) << 4 | 0xF) & 0xFFF0;
                pci_write32(0, dev, func, 0x20, (l << 16) | b);
                let cmd = pci_read32(0, dev, func, PCI_COMMAND);
                pci_write32(0, dev, func, PCI_COMMAND, cmd | 0x06);
                common::info!(
                    "vkey: root port {:02x}:{:02x}.{} window [{:#x},{:#x})",
                    0,
                    dev,
                    func,
                    PCI_MEM_WINDOW.0,
                    PCI_MEM_WINDOW.1
                );
            }
        }
    }
}

fn map_region(idx: FixmapIndex, phys: usize) -> Option<usize> {
    let page = phys & !0xFFF;
    crate::mm::fixmap::set_mapping(idx, page);
    Some(idx.virt_addr() + (phys & 0xFFF))
}

// ---------------------------------------------------------------------------
// Split virtqueue (driver side; the device consumes our posted buffers)
// ---------------------------------------------------------------------------

const DESC_SIZE: usize = 16;
const DESC_FLAG_WRITE: u16 = 2;

struct EventQueue {
    vaddr: usize,
    size: u16,
    notify_addr: usize,
    next_avail: u16,
    last_used: u16,
}

impl EventQueue {
    fn avail_flags(&self) -> usize {
        self.vaddr + self.size as usize * DESC_SIZE
    }
    fn avail_idx(&self) -> usize {
        self.avail_flags() + 2
    }
    fn avail_ring(&self) -> usize {
        self.avail_flags() + 4
    }
    /// Byte offset of the used ring from the descriptor-table base, for a
    /// queue of `size` entries (shared with the init-time device config).
    fn used_off_for(size: usize) -> usize {
        let avail_bytes = 6 + size * 2;
        let off = size * DESC_SIZE + avail_bytes;
        (off + 3) & !3
    }
    fn used_off(&self) -> usize {
        Self::used_off_for(self.size as usize)
    }
    fn used_idx_addr(&self) -> usize {
        self.vaddr + self.used_off() + 2
    }
    fn used_ring(&self) -> usize {
        self.vaddr + self.used_off() + 4
    }

    unsafe fn set_desc(&self, i: u16, addr: u64, len: u32, flags: u16, next: u16) {
        let d = self.vaddr + (i as usize) * DESC_SIZE;
        wr64(d, 0, addr);
        wr32(d, 8, len);
        wr16(d, 12, flags);
        wr16(d, 14, next);
    }

    /// Publish descriptor `head` on the avail ring.
    unsafe fn submit(&mut self, head: u16) {
        let slot = (self.next_avail as usize) % self.size as usize;
        wr16(self.avail_ring(), slot * 2, head);
        self.next_avail = self.next_avail.wrapping_add(1);
        fence(Ordering::Release);
        wr16(self.avail_idx(), 0, self.next_avail);
    }

    fn kick(&self) {
        fence(Ordering::SeqCst);
        wr16(self.notify_addr, 0, 0);
    }

    /// True while the device has unconsumed (used) completions.
    fn has_used(&self) -> bool {
        rr16(self.used_idx_addr(), 0) != self.last_used
    }

    /// Pop one used-ring entry; returns (desc_head, written_bytes).
    unsafe fn pop_used(&mut self) -> Option<(u32, u32)> {
        if !self.has_used() {
            return None;
        }
        fence(Ordering::Acquire);
        let slot = (self.last_used as usize) % self.size as usize;
        let head = rr32(self.used_ring(), slot * 8);
        let len = rr32(self.used_ring(), slot * 8 + 4);
        self.last_used = self.last_used.wrapping_add(1);
        Some((head, len))
    }
}

// ---------------------------------------------------------------------------
// Global driver state
// ---------------------------------------------------------------------------

/// Number of 8-byte event buffers kept posted on the eventq.
const EVENT_BUFS: u16 = 32;
/// virtio_input_event size (type u16, code u16, value u32).
const EVENT_SIZE: usize = 8;

struct VirtInput {
    queue: EventQueue,
    /// Physical page of the event-buffers scratch (EVENT_BUFS * 8 bytes).
    event_page: usize,
}

static DRIVER: spin::Mutex<Option<VirtInput>> = spin::Mutex::new(None);

/// Initialise the virtio-keyboard. Safe to call even when the device is
/// absent (e.g. other machine types): everything is skipped gracefully.
pub fn init() {
    let Some(loc) = find_virtio_input() else {
        common::info!("vkey: no virtio-keyboard-pci device");
        return;
    };
    enable_device(&loc);

    let mut caps = match parse_caps(&loc) {
        Some(c) => c,
        None => return,
    };
    if caps.common.is_none() || caps.notify.is_none() || caps.isr.is_none() {
        if !caps.unassigned_bars {
            common::warn!("vkey: missing virtio-pci capabilities");
            return;
        }
        common::info!("vkey: assigning BARs and programming root ports");
        let mut cursor = PCI_MEM_WINDOW.0;
        for idx in caps.referenced_bars.iter() {
            assign_bar(&loc, *idx, &mut cursor);
        }
        program_root_ports();
        caps = match parse_caps(&loc) {
            Some(c) => c,
            None => return,
        };
    }
    let caps_common = match caps.common {
        Some(p) => p,
        None => return,
    };
    let caps_notify = match caps.notify {
        Some(p) => p,
        None => return,
    };
    let caps_isr = match caps.isr {
        Some(p) => p,
        None => return,
    };
    let common = match map_region(FixmapIndex::VirtInputCommon, caps_common) {
        Some(v) => v,
        None => return,
    };
    let notify = match map_region(FixmapIndex::VirtInputNotify, caps_notify) {
        Some(v) => v,
        None => return,
    };
    let _isr = match map_region(FixmapIndex::VirtInputIsr, caps_isr) {
        Some(v) => v,
        None => return,
    };
    let notify_stride = if caps.notify_stride == 0 { 4 } else { caps.notify_stride };

    // Reset + status state machine (mirrors the GPU driver).
    wr8(common, CFG_DEVICE_STATUS, 0);
    if rr8(common, CFG_DEVICE_STATUS) & STATUS_FAILED != 0 {
        return;
    }
    wr8(common, CFG_DEVICE_STATUS, STATUS_ACKNOWLEDGE);
    wr8(common, CFG_DEVICE_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);

    // Require the modern (virtio-1.0) layout.
    wr32(common, CFG_DEVICE_FEATURES_SEL, VIRTIO_F_VERSION_1_WORD);
    let dev_feat = rr32(common, CFG_DEVICE_FEATURES);
    if dev_feat & VIRTIO_F_VERSION_1_BIT == 0 {
        common::warn!("vkey: device lacks VIRTIO_F_VERSION_1");
        return;
    }
    wr32(common, CFG_DRIVER_FEATURES_SEL, VIRTIO_F_VERSION_1_WORD);
    wr32(common, CFG_DRIVER_FEATURES, VIRTIO_F_VERSION_1_BIT);
    wr8(common, CFG_DEVICE_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK);
    if rr8(common, CFG_DEVICE_STATUS) & STATUS_FEATURES_OK == 0 {
        common::warn!("vkey: feature negotiation failed");
        return;
    }

    // The device offers eventq (0) + statusq (1); we only use eventq.
    let nqueues = rr16(common, CFG_NUM_QUEUES) as usize;
    if nqueues < 1 {
        common::warn!("vkey: no eventq");
        return;
    }
    wr16(common, CFG_QUEUE_SEL, 0);
    let qsize = rr16(common, CFG_QUEUE_SIZE);
    if qsize < EVENT_BUFS {
        common::warn!("vkey: eventq too small ({})", qsize);
        return;
    }
    let qsize = EVENT_BUFS;
    wr16(common, CFG_QUEUE_SIZE, qsize);

    // Queue page (desc + avail + used rings) and event buffers.
    let qpage = match crate::mm::mm_phys_alloc() {
        Some(p) => p,
        None => return,
    };
    let event_page = match crate::mm::mm_phys_alloc() {
        Some(p) => p,
        None => {
            crate::mm::phys::free(qpage);
            return;
        }
    };
    let qv = arch::current::phys_to_virt(qpage);
    unsafe { core::ptr::write_bytes(qv as *mut u8, 0, fixmap::FIXMAP_SIZE) };

    // virtio-pci modern: DESC/AVAIL/USED are the absolute base addresses of
    // each structure (no implied vring layout). Offset them exactly as the
    // EventQueue accessors do, or the device reads avail.idx at qpage+2 and
    // never sees posted buffers (GPU's CtrlQueue does the same offsetting).
    wr64(common, CFG_QUEUE_DESC, qpage as u64);
    wr64(
        common,
        CFG_QUEUE_AVAIL,
        (qpage + qsize as usize * DESC_SIZE) as u64,
    );
    wr64(
        common,
        CFG_QUEUE_USED,
        (qpage + EventQueue::used_off_for(qsize as usize)) as u64,
    );
    wr16(common, CFG_QUEUE_ENABLE, 1);
    let notify_off = rr16(common, CFG_QUEUE_NOTIFY_OFF);
    let notify_addr = notify + (notify_off as usize) * notify_stride;

    let mut q = EventQueue {
        vaddr: qv,
        size: qsize,
        notify_addr,
        next_avail: 0,
        last_used: 0,
    };
    wr16(q.avail_flags(), 0, 1);

    // Post EVENT_BUFS device-writable 8-byte event buffers.
    let ev_v = arch::current::phys_to_virt(event_page);
    unsafe { core::ptr::write_bytes(ev_v as *mut u8, 0, fixmap::FIXMAP_SIZE) };
    for i in 0..EVENT_BUFS {
        let buf_phys = event_page + (i as usize) * EVENT_SIZE;
        unsafe { q.set_desc(i, buf_phys as u64, EVENT_SIZE as u32, DESC_FLAG_WRITE, 0) };
        unsafe { q.submit(i) };
    }

    // Go live.
    wr8(
        common,
        CFG_DEVICE_STATUS,
        STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
    );

    q.kick();
    *DRIVER.lock() = Some(VirtInput { queue: q, event_page });
    common::info!("vkey: virtio-keyboard ready (eventq {} bufs)", EVENT_BUFS);
}

/// Poll the eventq used ring and deliver key events. Called from the
/// timer tick hook (polling model — no platform IRQ routing needed).
pub fn poll() {
    let Some(mut driver) = DRIVER.try_lock() else { return };
    let Some(driver) = driver.as_mut() else { return };
    let queue = &mut driver.queue;
    let events = arch::current::phys_to_virt(driver.event_page);
    let mut reposted = false;
    unsafe {
        for _ in 0..EVENT_BUFS {
            let Some((head, len)) = queue.pop_used() else { break };
            if head >= u32::from(EVENT_BUFS) {
                continue;
            }
            let event = events + head as usize * EVENT_SIZE;
            if len == EVENT_SIZE as u32 && u16::from_le(rr16(event, 0)) == EV_KEY {
                crate::keyboard::ev_key(u16::from_le(rr16(event, 2)), u32::from_le(rr32(event, 4)));
            }
            queue.submit(head as u16);
            reposted = true;
        }
    }
    if reposted {
        queue.kick();
    }
}
