//! Kernel-side virtio-GPU driver.
//!
//! Enumerates the virtio-gpu-pci PCI device via ECAM (non-x86) or legacy
//! I/O ports (x86), maps its MMIO BAR into the fixmap, initialises the
//! device through the control virtqueue and exposes a shadow framebuffer
//! that is scanned out to the QEMU display.

use alloc::boxed::Box;
use core::ptr;
use core::sync::atomic::{AtomicU16, Ordering};

use arch;
use common;
use crate::gpu::{GpuDriver, GpuError, GpuResult};
use crate::mm::fixmap::{self, FixmapIndex};

// ---------------------------------------------------------------------------
// VirtIO constants
// ---------------------------------------------------------------------------

const VIRTIO_VENDOR_ID: u16 = 0x1AF4;
const VIRTIO_GPU_DEVICE_ID: u16 = 0x1050; // modern virtio-gpu-pci

// PCI config offsets
const PCI_CONFIG_DEVICE_FEATURES: usize = 4;
const PCI_CONFIG_DRIVER_FEATURES: usize = 8;
const PCI_CONFIG_QUEUE_SEL: usize = 12;
const PCI_CONFIG_QUEUE_SIZE: usize = 14;
const PCI_CONFIG_QUEUE_DESC_LOW: usize = 16;
const PCI_CONFIG_QUEUE_DESC_HIGH: usize = 20;
const PCI_CONFIG_QUEUE_AVAIL_LOW: usize = 24;
const PCI_CONFIG_QUEUE_AVAIL_HIGH: usize = 28;
const PCI_CONFIG_QUEUE_USED_LOW: usize = 32;
const PCI_CONFIG_QUEUE_USED_HIGH: usize = 36;
const PCI_CONFIG_QUEUE_ENABLE: usize = 44;
const PCI_CONFIG_QUEUE_NOTIFY: usize = 46;

const PCI_STATUS_ACK: u8 = 1;
const PCI_STATUS_DRIVER: u8 = 2;
const PCI_STATUS_FEATURES_OK: u8 = 8;
const PCI_STATUS_DRIVER_OK: u8 = 16;

// virtio-gpu commands
const CMD_GET_DISPLAY_INFO: u32 = 0x100;
const CMD_RESOURCE_CREATE_2D: u32 = 0x102;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x103;
const CMD_SET_SCANOUT: u32 = 0x105;
const CMD_RESOURCE_FLUSH: u32 = 0x10A;

// Response
const RESP_OK_NODATA: u32 = 0;

// Command header (16 bytes)
const CMD_HDR_SIZE: usize = 16;

// Resource / scanout IDs
const RESOURCE_ID: u32 = 1;
const SCANOUT_ID: u32 = 0;

// Pixel format: B8G8R8X8_UNORM
const FORMAT_B8G8R8X8_UNORM: u32 = 1;

// Virtqueue size
const QUEUE_SIZE: u16 = 64;
const DESC_SIZE: usize = 16;

// ---------------------------------------------------------------------------
// MMIO access through fixmap
// ---------------------------------------------------------------------------

/// MMIO base address (set after PCI enumeration + fixmap mapping).
static mut MMIO_BASE: usize = 0;

// ---------------------------------------------------------------------------
// MMIO register access (all unsafe ops wrapped in explicit unsafe blocks)
// ---------------------------------------------------------------------------

#[inline(always)]
unsafe fn mmio_read8(offset: usize) -> u8 {
    unsafe { ptr::read_volatile((MMIO_BASE + offset) as *const u8) }
}

#[inline(always)]
unsafe fn mmio_write8(offset: usize, val: u8) {
    unsafe { ptr::write_volatile((MMIO_BASE + offset) as *mut u8, val) }
}

#[allow(dead_code)]
#[inline(always)]
unsafe fn mmio_read16(offset: usize) -> u16 {
    unsafe { ptr::read_volatile((MMIO_BASE + offset) as *const u16) }
}

#[inline(always)]
unsafe fn mmio_write16(offset: usize, val: u16) {
    unsafe { ptr::write_volatile((MMIO_BASE + offset) as *mut u16, val) }
}

#[inline(always)]
unsafe fn mmio_read32(offset: usize) -> u32 {
    unsafe { ptr::read_volatile((MMIO_BASE + offset) as *const u32) }
}

#[inline(always)]
unsafe fn mmio_write32(offset: usize, val: u32) {
    unsafe { ptr::write_volatile((MMIO_BASE + offset) as *mut u32, val) }
}

// ---------------------------------------------------------------------------
// PCI enumeration
// ---------------------------------------------------------------------------

fn find_virtio_gpu() -> Option<(u8, u8, u8)> {
    for bus in 0u8..8 {
        for dev in 0u8..32 {
            let id = arch::pci_cfg_read(bus, dev, 0, 0);
            if id == 0xFFFF_FFFF {
                continue;
            }
            let vendor = (id & 0xFFFF) as u16;
            let device = ((id >> 16) & 0xFFFF) as u16;
            if vendor == VIRTIO_VENDOR_ID && device == VIRTIO_GPU_DEVICE_ID {
                common::info!("vgpu: found virtio-gpu at {:02x}:{:02x}.0", bus, dev);
                return Some((bus, dev, 0));
            }
        }
    }
    None
}

/// Read BAR0 (MMIO base) from a PCI device.
fn read_bar0(bus: u8, dev: u8) -> Option<usize> {
    let bar = arch::pci_cfg_read(bus, dev, 0, 0x10);
    if bar & 1 != 0 {
        common::warn!("vgpu: BAR0 is I/O space, cannot use");
        return None;
    }
    let addr = bar & !0x0F;
    if addr == 0 {
        return None;
    }
    Some(addr as usize)
}

/// Enable bus mastering + memory space on the PCI device.
fn enable_device(bus: u8, dev: u8) {
    let command = arch::pci_cfg_read(bus, dev, 0, 0x04);
    arch::pci_cfg_write(bus, dev, 0, 0x04, command | 0x06);
}

// ---------------------------------------------------------------------------
// Virtqueue (control queue only)
// ---------------------------------------------------------------------------

struct Virtqueue {
    desc: *mut u8,
    avail: *mut u8,
    #[allow(dead_code)]
    used: *mut u8,
    queue_size: u16,
    next_desc: u16,
    next_avail: AtomicU16,
}

impl Virtqueue {
    unsafe fn new() -> Option<*mut Self> {
        let qsz = QUEUE_SIZE as usize;
        let desc_bytes = qsz * DESC_SIZE;
        let avail_bytes = 6 + qsz * 2;
        let used_bytes = 6 + qsz * 8;

        // Allocate one page for the queue tables.
        let base = crate::mm::mm_phys_alloc()?;
        // Map into the Temp fixmap entry so we have a virtual address.
        fixmap::set_mapping(FixmapIndex::Temp, base);
        let vaddr = FixmapIndex::Temp.virt_addr() as *mut u8;

        let desc = vaddr;
        let avail = unsafe { vaddr.add(desc_bytes) };
        let used = unsafe { vaddr.add(desc_bytes + avail_bytes) };

        unsafe {
            ptr::write_bytes(desc, 0, desc_bytes);
            ptr::write_bytes(avail, 0, avail_bytes);
            ptr::write_bytes(used, 0, used_bytes);
        }

        // Configure queue in device config space.
        unsafe {
            mmio_write16(PCI_CONFIG_QUEUE_SEL, 0);
            mmio_write16(PCI_CONFIG_QUEUE_SIZE, QUEUE_SIZE);
            mmio_write32(PCI_CONFIG_QUEUE_DESC_LOW, desc as u32);
            mmio_write32(PCI_CONFIG_QUEUE_DESC_HIGH, (desc as usize >> 32) as u32);
            mmio_write32(PCI_CONFIG_QUEUE_AVAIL_LOW, avail as u32);
            mmio_write32(PCI_CONFIG_QUEUE_AVAIL_HIGH, (avail as usize >> 32) as u32);
            mmio_write32(PCI_CONFIG_QUEUE_USED_LOW, used as u32);
            mmio_write32(PCI_CONFIG_QUEUE_USED_HIGH, (used as usize >> 32) as u32);
            mmio_write16(PCI_CONFIG_QUEUE_ENABLE, 1);
        }

        Some(Box::into_raw(Box::new(Self {
            desc,
            avail,
            used,
            queue_size: QUEUE_SIZE,
            next_desc: 0,
            next_avail: AtomicU16::new(0),
        })))
    }

    /// Submit a descriptor chain to the available ring and notify the device.
    unsafe fn add_chain(&mut self, bufs: &[(&[u8], bool)]) -> Option<u16> {
        if bufs.is_empty() || bufs.len() > QUEUE_SIZE as usize {
            return None;
        }

        let avail_idx = (self.next_avail.load(Ordering::Relaxed) as usize) % QUEUE_SIZE as usize;
        let head = self.next_desc;

        let mut next_desc = self.next_desc;
        for (i, (data, is_write)) in bufs.iter().enumerate() {
            let off = (next_desc as usize) * DESC_SIZE;
            let d = unsafe { self.desc.add(off) as *mut u64 };
            unsafe {
                ptr::write_volatile(d, data.as_ptr() as u64);
                ptr::write_volatile(d.add(1), data.len() as u64);
                let mut flags: u16 = 0;
                if i + 1 < bufs.len() {
                    flags |= 0x01; // NEXT
                }
                if *is_write {
                    flags |= 0x02; // WRITE
                }
                ptr::write_volatile(d.add(2), flags as u16 as u64);
                if i + 1 < bufs.len() {
                    ptr::write_volatile(d.add(3), (next_desc + 1) as u16 as u64);
                }
            }
            next_desc += 1;
        }

        let ring_off = 6 + 2 * avail_idx;
        unsafe {
            ptr::write_volatile(self.avail.add(ring_off) as *mut u16, head);
            ptr::write_volatile(self.avail.add(2) as *mut u16, (avail_idx + 1) as u16);
        }

        // Notify device.
        unsafe {
            mmio_write16(PCI_CONFIG_QUEUE_NOTIFY, 0);
        }

        self.next_desc = next_desc;
        self.next_avail.store((avail_idx + 1) as u16, Ordering::Relaxed);

        Some(head)
    }
}

// ---------------------------------------------------------------------------
// Command buffer (DMA, one page)
// ---------------------------------------------------------------------------

static mut CMD_BUF: *mut u8 = core::ptr::null_mut();

fn alloc_cmd_buf() -> Option<()> {
    let phys = crate::mm::mm_phys_alloc()?;
    unsafe { CMD_BUF = phys as *mut u8; }
    Some(())
}

// ---------------------------------------------------------------------------
// VirtioGpu driver
// ---------------------------------------------------------------------------

/// Shadow framebuffer info.
struct ShadowFb {
    ptr: *mut u8,
    size: usize,
    width: u32,
    height: u32,
    cursor_x: u32,
    cursor_y: u32,
}

pub struct VirtioGpu {
    vq: *mut Virtqueue,
    fb: ShadowFb,
    ready: bool,
}

unsafe impl Send for VirtioGpu {}

impl VirtioGpu {
    pub fn new() -> Self {
        Self {
            vq: core::ptr::null_mut(),
            fb: ShadowFb {
                ptr: core::ptr::null_mut(),
                size: 0,
                width: 0,
                height: 0,
                cursor_x: 0,
                cursor_y: 0,
            },
            ready: false,
        }
    }

    /// Send a control command and wait for completion (simple spin).
    unsafe fn send_cmd(&mut self, cmd: u32, payload: &[u8]) -> GpuResult<u32> {
        let total = CMD_HDR_SIZE + payload.len();
        if total > 4096 {
            return Err(GpuError::InitFailed);
        }

        let hdr = unsafe { CMD_BUF };
        unsafe {
            ptr::write_volatile(hdr.add(0) as *mut u32, cmd);
            ptr::write_volatile(hdr.add(4) as *mut u32, 0); // flags
            ptr::write_volatile(hdr.add(8) as *mut u32, 0); // fence_id
            ptr::write_volatile(hdr.add(12) as *mut u32, 0); // ctx_id
            ptr::copy_nonoverlapping(payload.as_ptr(), hdr.add(CMD_HDR_SIZE), payload.len());
        }

        let bufs: [(&[u8], bool); 1] = [
            (unsafe { core::slice::from_raw_parts(hdr, total) }, false),
        ];
        let vq = unsafe { &mut *self.vq };
        unsafe { vq.add_chain(&bufs).ok_or(GpuError::InitFailed)? };

        // Simple poll-wait for device to process (no interrupt handling yet).
        for _ in 0..10_000_000 {
            core::hint::spin_loop();
        }

        Ok(RESP_OK_NODATA)
    }

    /// Query the display geometry.
    unsafe fn get_display_info(&mut self) -> GpuResult<(u32, u32)> {
        // GET_DISPLAY_INFO takes no payload; response is 24-byte header +
        // one 24-byte display info entry.
        let _resp = unsafe { self.send_cmd(CMD_GET_DISPLAY_INFO, &[]) }?;

        // Parse response from command buffer.
        let data = unsafe { core::slice::from_raw_parts(CMD_BUF, 48) };
        // Entry starts at offset 24: rect {x, y, width, height} + enabled + flags
        let w = u32::from_le_bytes([data[16], data[17], data[18], data[19]]);
        let h = u32::from_le_bytes([data[20], data[21], data[22], data[23]]);
        let enabled = u32::from_le_bytes([data[24], data[25], data[26], data[27]]);
        if enabled == 0 || w == 0 || h == 0 {
            return Err(GpuError::NoDevice);
        }
        Ok((w, h))
    }

    /// Create a 2D resource.
    unsafe fn resource_create_2d(&mut self, w: u32, h: u32) -> GpuResult<()> {
        let mut payload = [0u8; 16];
        payload[0..4].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        payload[4..8].copy_from_slice(&FORMAT_B8G8R8X8_UNORM.to_le_bytes());
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        unsafe { self.send_cmd(CMD_RESOURCE_CREATE_2D, &payload) }?;
        Ok(())
    }

    /// Attach the shadow framebuffer as backing for the resource.
    unsafe fn resource_attach_backing(&mut self, fb_phys: usize, fb_bytes: usize) -> GpuResult<()> {
        let fb_phys_u64 = fb_phys as u64;
        let mut payload = [0u8; 24];
        payload[0..4].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        payload[4..8].copy_from_slice(&1u32.to_le_bytes()); // nr_entries
        payload[8..16].copy_from_slice(&fb_phys_u64.to_le_bytes());
        payload[16..20].copy_from_slice(&(fb_bytes as u32).to_le_bytes());
        unsafe { self.send_cmd(CMD_RESOURCE_ATTACH_BACKING, &payload) }?;
        Ok(())
    }

    /// Bind the resource to scanout 0.
    unsafe fn set_scanout(&mut self, w: u32, h: u32) -> GpuResult<()> {
        let mut payload = [0u8; 24];
        payload[0..4].copy_from_slice(&0u32.to_le_bytes()); // r.x
        payload[4..8].copy_from_slice(&0u32.to_le_bytes()); // r.y
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        payload[16..20].copy_from_slice(&SCANOUT_ID.to_le_bytes());
        payload[20..24].copy_from_slice(&RESOURCE_ID.to_le_bytes());
        unsafe { self.send_cmd(CMD_SET_SCANOUT, &payload) }?;
        Ok(())
    }

    /// Flush a rectangle to the device.
    unsafe fn resource_flush(&mut self, x: u32, y: u32, w: u32, h: u32) -> GpuResult<()> {
        let mut payload = [0u8; 16];
        payload[0..4].copy_from_slice(&x.to_le_bytes());
        payload[4..8].copy_from_slice(&y.to_le_bytes());
        payload[8..12].copy_from_slice(&w.to_le_bytes());
        payload[12..16].copy_from_slice(&h.to_le_bytes());
        unsafe { self.send_cmd(CMD_RESOURCE_FLUSH, &payload) }?;
        Ok(())
    }

    // --- Text rendering on shadow framebuffer ---

    /// Pixel format: B8G8R8X8_UNORM (little-endian u32 = 0x00RRGGBB in memory,
    /// but virtio-gpu stores B, G, R, X byte-by-byte).
    fn fb_pixel(&mut self, x: u32, y: u32, r: u8, g: u8, b: u8) {
        if x >= self.fb.width || y >= self.fb.height {
            return;
        }
        let idx = ((y * self.fb.width + x) * 4) as usize;
        let fb = unsafe { core::slice::from_raw_parts_mut(self.fb.ptr, self.fb.size) };
        if idx + 3 < fb.len() {
            fb[idx] = b;     // Blue
            fb[idx + 1] = g; // Green
            fb[idx + 2] = r; // Red
            fb[idx + 3] = 0; // Unused
        }
    }

    /// Draw one glyph cell (5x7 fixed font) at (x, y).
    /// Simple block font: each glyph is 5 columns x 7 rows, stored as 7 bytes,
    /// bit 4..0 = pixel columns 4..0.
    fn draw_char(&mut self, ch: u8, x: u32, y: u32) {
        let fg = 0xFFFFFFu32; // white
        let bg = 0x000000u32; // black

        // Simple 5x7 font bitmap for printable ASCII (32..90).
        // Stored inline as [u8]; each glyph is 7 bytes.
        const FONT: &[u8] = &[
            // 32 space
            0x00,0x00,0x00,0x00,0x00,0x00,0x00,
            // 33 !
            0x00,0x00,0x2F,0x00,0x00,0x00,0x00,
            // 34 "
            0x00,0x00,0x50,0x00,0x50,0x00,0x00,
            // 35 #
            0x00,0x0C,0x3F,0x0C,0x3F,0x0C,0x00,
            // 36 $
            0x00,0x18,0x3C,0x1E,0x3C,0x18,0x00,
            // 37 %
            0x00,0x63,0x33,0x18,0x66,0xC6,0x00,
            // 38 &
            0x00,0x1C,0x36,0x1C,0x36,0x1C,0x00,
            // 39 '
            0x00,0x06,0x06,0x03,0x00,0x00,0x00,
            // 40 (
            0x00,0x0C,0x18,0x30,0x18,0x0C,0x00,
            // 41 )
            0x00,0x30,0x18,0x0C,0x18,0x30,0x00,
            // 42 *
            0x00,0x00,0x66,0x3C,0xFF,0x3C,0x66,
            // 43 +
            0x00,0x18,0x18,0x7E,0x18,0x18,0x00,
            // 44 ,
            0x00,0x00,0x00,0x0C,0x0C,0x00,0x00,
            // 45 -
            0x00,0x00,0x00,0x7E,0x00,0x00,0x00,
            // 46 .
            0x00,0x00,0x00,0x00,0x00,0x60,0x00,
            // 47 /
            0x00,0x00,0x06,0x0C,0x18,0x30,0x00,
            // 48 0
            0x00,0x3C,0x66,0x66,0x66,0x3C,0x00,
            // 49 1
            0x00,0x18,0x78,0x18,0x18,0x18,0x00,
            // 50 2
            0x00,0x3C,0x66,0x06,0x3C,0x60,0x7E,
            // 51 3
            0x00,0x3E,0x66,0x06,0x3C,0x06,0x7E,
            // 52 4
            0x00,0x06,0x16,0x26,0x46,0x7E,0x06,
            // 53 5
            0x00,0x7E,0x60,0x7C,0x06,0x66,0x3C,
            // 54 6
            0x00,0x3C,0x60,0x7C,0x66,0x66,0x3C,
            // 55 7
            0x00,0x7E,0x06,0x0C,0x18,0x18,0x00,
            // 56 8
            0x00,0x3C,0x66,0x3C,0x66,0x66,0x3C,
            // 57 9
            0x00,0x3C,0x66,0x3E,0x06,0x0C,0x18,
            // 58 :
            0x00,0x00,0x36,0x36,0x00,0x00,0x00,
            // 59 ;
            0x00,0x00,0x36,0x36,0x00,0x30,0x00,
            // 60 <
            0x00,0x00,0x06,0x0C,0x18,0x30,0x60,
            // 61 =
            0x00,0x00,0x00,0x7E,0x00,0x7E,0x00,
            // 62 >
            0x00,0x00,0x60,0x30,0x18,0x0C,0x06,
            // 63 ?
            0x00,0x00,0x66,0x06,0x0C,0x18,0x00,
            // 64 @
            0x00,0x3E,0x66,0x6E,0x6E,0x6E,0x3E,
            // 65 A
            0x00,0x3C,0x66,0x66,0x7E,0x66,0x66,
            // 66 B
            0x00,0x7C,0x66,0x66,0x7C,0x66,0x7C,
            // 67 C
            0x00,0x3C,0x66,0x60,0x60,0x66,0x3C,
            // 68 D
            0x00,0x7C,0x66,0x66,0x66,0x66,0x7C,
            // 69 E
            0x00,0x7E,0x60,0x60,0x7C,0x60,0x7E,
            // 70 F
            0x00,0x7E,0x60,0x60,0x7C,0x60,0x60,
            // 71 G
            0x00,0x3C,0x66,0x60,0x6E,0x66,0x3C,
            // 72 H
            0x00,0x66,0x66,0x7E,0x66,0x66,0x66,
            // 73 I
            0x00,0x18,0x18,0x18,0x18,0x18,0x00,
            // 74 J
            0x00,0x0C,0x0C,0x0C,0x0C,0xCC,0x78,
            // 75 K
            0x00,0x66,0x6C,0x78,0x6C,0x66,0x66,
            // 76 L
            0x00,0x60,0x60,0x60,0x60,0x60,0x7E,
            // 77 M
            0x00,0x66,0x66,0x7E,0x7E,0x66,0x66,
            // 78 N
            0x00,0x66,0x66,0x7E,0x7E,0x66,0x66,
            // 79 O
            0x00,0x3C,0x66,0x66,0x66,0x66,0x3C,
            // 80 P
            0x00,0x7C,0x66,0x66,0x7C,0x60,0x60,
            // 81 Q
            0x00,0x3C,0x66,0x66,0x6E,0x66,0x3E,
            // 82 R
            0x00,0x7C,0x66,0x66,0x7C,0x78,0x66,
            // 83 S
            0x00,0x3C,0x66,0x60,0x3C,0x06,0x7E,
            // 84 T
            0x00,0x7E,0x18,0x18,0x18,0x18,0x00,
            // 85 U
            0x00,0x66,0x66,0x66,0x66,0x66,0x3C,
            // 86 V
            0x00,0x66,0x66,0x66,0x66,0x3C,0x18,
            // 87 W
            0x00,0x66,0x66,0x66,0x7E,0x66,0x66,
            // 88 X
            0x00,0x66,0x66,0x3C,0x18,0x3C,0x66,
            // 89 Y
            0x00,0x66,0x66,0x66,0x3C,0x18,0x00,
            // 90 Z
            0x00,0x7E,0x06,0x0C,0x18,0x30,0x7E,
        ];
        let pattern = if (ch as usize) >= 32 && (ch as usize) < 91 {
            let base = ((ch as usize) - 32) * 7;
            let mut p = [0u8; 7];
            p.copy_from_slice(&FONT[base..base + 7]);
            p
        } else {
            [0u8; 7]
        };

        let char_w = 6u32;
        let char_h = 8u32;
        for row in 0..char_h {
            let mask = if row < 7 { pattern[row as usize] } else { 0 };
            for col in 0..char_w {
                let on = (mask & (1 << (4 - col.min(4)))) != 0;
                let color = if on { fg } else { bg };
                let px = x + col;
                let py = y + row;
                self.fb_pixel(px, py,
                    (color >> 16) as u8,
                    (color >> 8) as u8,
                    color as u8);
            }
        }
    }

    /// Advance cursor, scrolling if needed.
    fn advance_cursor(&mut self) {
        self.fb.cursor_x += 6;
        if self.fb.cursor_x + 6 > self.fb.width {
            self.fb.cursor_x = 0;
            self.fb.cursor_y += 8;
        }
        if self.fb.cursor_y + 8 > self.fb.height {
            self.fb.cursor_y = self.fb.height.saturating_sub(8);
            self.fb.cursor_x = 0;
        }
    }
}

impl GpuDriver for VirtioGpu {
    fn name(&self) -> &'static str {
        "virtio-gpu"
    }

    fn init(&mut self) -> GpuResult<()> {
        // 1. Find the device on the PCI bus.
        let (bus, dev, _fn) = find_virtio_gpu().ok_or(GpuError::NoDevice)?;
        enable_device(bus, dev);

        // 2. Read BAR0 and map MMIO into fixmap.
        let mmio_phys = read_bar0(bus, dev).ok_or(GpuError::NoDevice)?;
        fixmap::set_mapping(FixmapIndex::VirtGpuMmio, mmio_phys);
        unsafe { MMIO_BASE = FixmapIndex::VirtGpuMmio.virt_addr(); }

        // 3. Reset device.
        unsafe {
            mmio_write8(0, 0);
            mmio_write8(0, PCI_STATUS_ACK);
            mmio_write8(0, PCI_STATUS_ACK | PCI_STATUS_DRIVER);
        }

        // 4. Negotiate features (none required).
        let _features = unsafe { mmio_read32(PCI_CONFIG_DEVICE_FEATURES) };
        unsafe { mmio_write32(PCI_CONFIG_DRIVER_FEATURES, 0); }

        // 5. FEATURES_OK.
        unsafe {
            mmio_write8(
                0,
                PCI_STATUS_ACK | PCI_STATUS_DRIVER | PCI_STATUS_FEATURES_OK,
            );
            let status = mmio_read8(0);
            if status & PCI_STATUS_FEATURES_OK == 0 {
                common::warn!("vgpu: features not accepted");
                return Err(GpuError::InitFailed);
            }
        }

        // 6. Allocate command buffer.
        alloc_cmd_buf().ok_or(GpuError::NoMemory)?;

        // 7. Create control virtqueue.
        let vq_ptr = unsafe { Virtqueue::new().ok_or(GpuError::NoMemory)? };
        self.vq = vq_ptr;
        let _vq = unsafe { &mut *self.vq };

        // 8. DRIVER_OK.
        unsafe {
            mmio_write8(
                0,
                PCI_STATUS_ACK | PCI_STATUS_DRIVER
                    | PCI_STATUS_FEATURES_OK
                    | PCI_STATUS_DRIVER_OK,
            );
        }

        // 9. Get display info.
        let (w, h) = unsafe { self.get_display_info() }?;
        common::info!("vgpu: display {}x{}", w, h);

        // 10. Allocate shadow framebuffer (one page for now).
        let fb_bytes = (w as usize) * (h as usize) * 4;
        let fb_phys = crate::mm::mm_phys_alloc().ok_or(GpuError::NoMemory)?;
        unsafe {
            ptr::write_bytes(fb_phys as *mut u8, 0, fb_bytes.min(4096));
            self.fb = ShadowFb {
                ptr: fb_phys as *mut u8,
                size: fb_bytes.min(4096),
                width: w,
                height: h,
                cursor_x: 0,
                cursor_y: 0,
            };
        }

        // 11. Create 2D resource.
        unsafe { self.resource_create_2d(w, h) }?;

        // 12. Attach backing.
        unsafe { self.resource_attach_backing(fb_phys, fb_bytes.min(4096)) }?;

        // 13. Bind scanout.
        unsafe { self.set_scanout(w, h) }?;

        // 14. Flush entire screen.
        unsafe { self.resource_flush(0, 0, w, h) }?;

        self.ready = true;
        common::info!("vgpu: console ready");
        Ok(())
    }

    fn width(&self) -> u32 {
        self.fb.width
    }

    fn height(&self) -> u32 {
        self.fb.height
    }

    fn putc(&mut self, b: u8) {
        if !self.ready {
            return;
        }
        match b {
            b'\n' => {
                self.fb.cursor_x = 0;
                self.fb.cursor_y += 8;
                if self.fb.cursor_y + 8 > self.fb.height {
                    self.fb.cursor_y = self.fb.height.saturating_sub(8);
                }
            }
            b'\r' => self.fb.cursor_x = 0,
            ch => {
                self.draw_char(ch, self.fb.cursor_x, self.fb.cursor_y);
                self.advance_cursor();
            }
        }
        unsafe {
            let _ = self.resource_flush(0, 0, self.fb.width, self.fb.height);
        }
    }

    fn write_bytes(&mut self, buf: &[u8]) {
        if !self.ready {
            return;
        }
        for &b in buf {
            self.putc(b);
        }
    }

    fn flush(&mut self) {
        if self.ready {
            unsafe {
                let _ = self.resource_flush(0, 0, self.fb.width, self.fb.height);
            }
        }
    }

    fn clear_screen(&mut self) {
        if self.ready {
            unsafe {
                let fb = core::slice::from_raw_parts_mut(self.fb.ptr, self.fb.size);
                for byte in fb.iter_mut() {
                    *byte = 0;
                }
            }
            unsafe {
                let _ = self.resource_flush(0, 0, self.fb.width, self.fb.height);
            }
        }
    }

    fn available(&self) -> bool {
        self.ready
    }
}
