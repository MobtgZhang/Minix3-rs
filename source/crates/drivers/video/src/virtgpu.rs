//! virtio-gpu driver + text console renderer for the video server.
//!
//! Mirrors the virtio_blk driver's approach: direct PCI scan, the
//! virtio common configuration layout (`VIRTIO_PCI_COMMON_*` offsets),
//! the shared [`crate::virtqueue`] implementation and polled completion.
//!
//! The console keeps a shadow framebuffer (B8G8R8X8) in guest memory that
//! is attached to a virtio-gpu 2D resource; every batch of text output is
//! rendered into the shadow and then pushed to the host with
//! TRANSFER_TO_HOST_2D + RESOURCE_FLUSH on the dirty scanlines.
//!
//! This is the userspace counterpart of the kernel's `fbcon` early
//! console (which writes the BootInfo framebuffer left by the UEFI GOP).

#![allow(dead_code)]

use alloc::vec::Vec;
use common::info;

use crate::virtqueue::{Virtqueue, VirtqDmaAllocator};

// ─── PCI access ──────────────────────────────────────────────────────────

const PCI_ADDR_PORT: u16 = 0xCF8;
const PCI_DATA_PORT: u16 = 0xCFC;

const VIRTIO_VENDOR_ID: u16 = 0x1AF4;
const VIRTIO_GPU_DEVICE_ID: u16 = 0x1050; // modern virtio-gpu-pci

// ─── VirtIO PCI common configuration ─────────────────────────────────────

const VIRTIO_PCI_COMMON_STATUS: usize = 0x1C;
const VIRTIO_PCI_COMMON_DRIVER_FEATURES: usize = 0x10;
const VIRTIO_PCI_COMMON_Q_SELECT: usize = 0x1E;
const VIRTIO_PCI_COMMON_Q_SIZE: usize = 0x20;
const VIRTIO_PCI_COMMON_Q_ENABLE: usize = 0x24;
const VIRTIO_PCI_COMMON_Q_NOTIFY_OFF: usize = 0x26;
const VIRTIO_PCI_COMMON_Q_DESC_LOW: usize = 0x28;
const VIRTIO_PCI_COMMON_Q_DESC_HIGH: usize = 0x2C;
const VIRTIO_PCI_COMMON_Q_AVAIL_LOW: usize = 0x30;
const VIRTIO_PCI_COMMON_Q_AVAIL_HIGH: usize = 0x34;
const VIRTIO_PCI_COMMON_Q_USED_LOW: usize = 0x38;
const VIRTIO_PCI_COMMON_Q_USED_HIGH: usize = 0x3C;

const VIRTIO_PCI_STATUS_ACK: u8 = 1 << 0;
const VIRTIO_PCI_STATUS_DRIVER: u8 = 1 << 1;
const VIRTIO_PCI_STATUS_DRIVER_OK: u8 = 1 << 2;
const VIRTIO_PCI_STATUS_FEATURES_OK: u8 = 1 << 3;
const VIRTIO_PCI_STATUS_FAILED: u8 = 1 << 7;

// ─── virtio-gpu command set ──────────────────────────────────────────────

// Commands (virtio_gpu_ctrl_hdr.type)
const CMD_GET_DISPLAY_INFO: u32 = 0x0001;
const CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0104;
const CMD_SET_SCANOUT: u32 = 0x0105;
const CMD_TRANSFER_TO_HOST_2D: u32 = 0x0103;
const CMD_RESOURCE_FLUSH: u32 = 0x0108;

// Responses
const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const RESP_ERR_UNSPEC: u32 = 0x1200;

/// Size of the control header (virtio_gpu_ctrl_hdr).
const CTRL_HDR_SIZE: usize = 24;

/// 2D pixel formats (virtio_gpu_formats)
const FORMAT_B8G8R8X8_UNORM: u32 = 2; // little-endian: B, G, R, X bytes

/// Scanout we drive.
const SCANOUT_ID: u32 = 0;
/// Our single 2D resource.
const RESOURCE_ID: u32 = 1;

const CMD_BUF_SIZE: usize = 4096;

// ─── Text console ────────────────────────────────────────────────────────

use fontlib::draw::{self, blit_coverage, Cell};
use fontlib::raster::Renderer;
use fontlib::text::Utf8Decoder;
use fontlib::{builtin, Font};

/// Em size (pixels) of the terminal font.
const FONT_SIZE: f32 = 28.0;

// Colors as BGRX bytes in memory: B, G, R, X (u32 LE = 0x00RRGGBB).
const COLOR_BG: u32 = 0x00000000; // black
const COLOR_FG: u32 = 0x00C8C8C8; // light grey

// ─── Register access (I/O ports below 0x10000, else MMIO) ───────────────

// ─── x86 port I/O (absent on other ISAs; those boards hand out MMIO) ────

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn portio_read8(port: u16) -> u8 {
    let value: u8;
    unsafe {
core::arch::asm!(
        "inb %dx, %al",
        out("al") value,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
    value
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn portio_read8(_port: u16) -> u8 { 0xFF }

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn portio_write8(port: u16, value: u8) {
    unsafe {
core::arch::asm!(
        "outb %al, %dx",
        in("al") value,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn portio_write8(_port: u16, _value: u8) {}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn portio_read16(port: u16) -> u16 {
    let value: u16;
    unsafe {
core::arch::asm!(
        "inw %dx, %ax",
        out("ax") value,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
    value
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn portio_read16(_port: u16) -> u16 { 0xFFFF }

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn portio_write16(port: u16, value: u16) {
    unsafe {
core::arch::asm!(
        "outw %ax, %dx",
        in("ax") value,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn portio_write16(_port: u16, _value: u16) {}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn portio_read32(port: u16) -> u32 {
    let value: u32;
    unsafe {
core::arch::asm!(
        "inl %dx, %eax",
        out("eax") value,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
    value
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn portio_read32(_port: u16) -> u32 { 0xFFFF_FFFF }

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn portio_write32(port: u16, value: u32) {
    unsafe {
core::arch::asm!(
        "outl %eax, %dx",
        in("eax") value,
        in("dx") port,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn portio_write32(_port: u16, _value: u32) {}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn pci_config_read(address: u32) -> u32 {
    unsafe {
core::arch::asm!(
        "outl %eax, %dx",
        in("eax") address,
        in("dx") PCI_ADDR_PORT,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
    let data: u32;
    unsafe {
core::arch::asm!(
        "inl %dx, %eax",
        out("eax") data,
        in("dx") PCI_DATA_PORT,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
    data
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn pci_config_read(_address: u32) -> u32 { 0xFFFF_FFFF }

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn pci_config_write(address: u32, value: u32) {
    unsafe {
core::arch::asm!(
        "outl %eax, %dx",
        in("eax") address,
        in("dx") PCI_ADDR_PORT,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
    unsafe {
core::arch::asm!(
        "outl %eax, %dx",
        in("eax") value,
        in("dx") PCI_DATA_PORT,
        options(att_syntax, nostack, preserves_flags, nomem)
    )
    };
}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn pci_config_write(_address: u32, _value: u32) {}

#[inline(always)]
unsafe fn read8(base: usize, offset: usize) -> u8 {
    if base < 0x10000 {
        unsafe { portio_read8(base as u16 + offset as u16) }
    } else {
        unsafe { core::ptr::read_volatile((base + offset) as *const u8) }
    }
}

#[inline(always)]
unsafe fn write8(base: usize, offset: usize, value: u8) {
    if base < 0x10000 {
        unsafe { portio_write8(base as u16 + offset as u16, value) }
    } else {
        unsafe { core::ptr::write_volatile((base + offset) as *mut u8, value) };
    }
}

#[inline(always)]
unsafe fn read16(base: usize, offset: usize) -> u16 {
    if base < 0x10000 {
        unsafe { portio_read16(base as u16 + offset as u16) }
    } else {
        unsafe { core::ptr::read_volatile((base + offset) as *const u16) }
    }
}

#[inline(always)]
unsafe fn write16(base: usize, offset: usize, value: u16) {
    if base < 0x10000 {
        unsafe { portio_write16(base as u16 + offset as u16, value) }
    } else {
        unsafe { core::ptr::write_volatile((base + offset) as *mut u16, value) };
    }
}

#[inline(always)]
unsafe fn read32(base: usize, offset: usize) -> u32 {
    if base < 0x10000 {
        unsafe { portio_read32(base as u16 + offset as u16) }
    } else {
        unsafe { core::ptr::read_volatile((base + offset) as *const u32) }
    }
}

#[inline(always)]
unsafe fn write32(base: usize, offset: usize, value: u32) {
    if base < 0x10000 {
        unsafe { portio_write32(base as u16 + offset as u16, value) }
    } else {
        unsafe { core::ptr::write_volatile((base + offset) as *mut u32, value) };
    }
}

// ─── PCI configuration access ────────────────────────────────────────────

fn pci_read_config(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let address = (bus as u32) << 16
        | ((dev as u32 & 0x1F) << 11)
        | ((func as u32 & 0x07) << 8)
        | (reg as u32 & 0xFC)
        | 0x80000000;
    unsafe { pci_config_read(address) }
}

fn pci_write_config(bus: u8, dev: u8, func: u8, reg: u8, value: u32) {
    let address = (bus as u32) << 16
        | ((dev as u32 & 0x1F) << 11)
        | ((func as u32 & 0x07) << 8)
        | (reg as u32 & 0xFC)
        | 0x80000000;
    unsafe { pci_config_write(address, value) }
}

// ─── Device state ────────────────────────────────────────────────────────

/// Device state
pub struct VirtGpu {
    base: usize,
    vq: Option<Virtqueue>,
    cmd_buf: usize,
    cmd_buf_phys: usize,
    /// Display geometry from GET_DISPLAY_INFO.
    pub width: u32,
    pub height: u32,
    /// Shadow framebuffer (B8G8R8X8), attached to the 2D resource.
    shadow: Vec<u8>,
    /// Built-in terminal font: Sarasa Gothic (Fixed SC).
    font: Font<'static>,
    /// Fixed-capacity rasterizer workspace.
    ren: Renderer,
    /// Incremental UTF-8 decoder for the console byte stream.
    dec: Utf8Decoder,
    /// Monospace cell metrics at FONT_SIZE.
    cell: Cell,
    /// Text console geometry.
    pub cols: usize,
    pub rows: usize,
    col: usize,
    row: usize,
    ready: bool,
}

// The video server is single-threaded; the raw pointers inside Virtqueue
// (its DMA region) are only touched under the VGPU mutex.
unsafe impl Send for VirtGpu {}

impl VirtGpu {
    /// Submit a control command and wait (polled) for the response.
    ///
    /// `req` is the full request bytes (already starting with the ctrl
    /// header); the response header is written back into the response area
    /// and its `type` returned.
    fn ctrl_cmd(&mut self, req: &[u8], resp_len: usize) -> u32 {
        let vq = match self.vq.as_mut() {
            Some(vq) => vq,
            None => return RESP_ERR_UNSPEC,
        };

        unsafe {
            // Request into the first half of the DMA buffer.
            let req_ptr = self.cmd_buf as *mut u8;
            core::ptr::copy_nonoverlapping(req.as_ptr(), req_ptr, req.len());

            // Response into the second half.
            let resp_off = CMD_BUF_SIZE / 2;
            let resp_ptr = req_ptr.add(resp_off);
            core::ptr::write_bytes(resp_ptr, 0xFF, resp_len);
            // Preset resp type to error so we can detect a stale response.
            core::ptr::write_volatile(resp_ptr.cast::<u32>(), RESP_ERR_UNSPEC);

            let req_phys = (self.cmd_buf_phys) as u64;
            let resp_phys = (self.cmd_buf_phys + resp_off) as u64;

            let req_desc = match vq.add_buffer(req_phys, req.len() as u32, false) {
                Some(i) => i,
                None => return RESP_ERR_UNSPEC,
            };
            let resp_desc = match vq.add_buffer(resp_phys, resp_len as u32, true) {
                Some(i) => i,
                None => return RESP_ERR_UNSPEC,
            };
            if let Some(d) = vq.get_descriptor_mut(req_desc) {
                d.set_next(resp_desc);
            }

            vq.kick(req_desc);

            // Poll for completion.
            let mut timeout = 5_000_000u32;
            loop {
                if let Some((_id, _len)) = vq.get_completed() {
                    break;
                }
                timeout -= 1;
                if timeout == 0 {
                    return RESP_ERR_UNSPEC;
                }
            }

            core::ptr::read_volatile(resp_ptr.cast::<u32>())
        }
    }

    /// Build a request: ctrl header + payload.
    fn make_req(cmd: u32, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(CTRL_HDR_SIZE + payload.len());
        v.extend_from_slice(&cmd.to_le_bytes());
        // flags: u32, fence_id: u64, ctx_id: u32, padding: u32
        v.extend_from_slice(&[0u8; 4]); // flags
        v.extend_from_slice(&[0u8; 8]); // fence_id
        v.extend_from_slice(&[0u8; 4]); // ctx_id
        v.extend_from_slice(&[0u8; 4]); // padding
        v.extend_from_slice(payload);
        v
    }
}

// ─── Initialization ──────────────────────────────────────────────────────

/// Probe for the virtio-gpu PCI device, bring it up, create the 2D
/// resource for a text console and paint it black.
/// Returns the device, or None when no GPU is present / init failed.
pub fn init() -> Option<VirtGpu> {
    // Scan the PCI bus.
    let mut found: Option<(usize, bool)> = None;
    'outer: for b in 0..255u8 {
        for d in 0..32u8 {
            let id = pci_read_config(b, d, 0, 0x00);
            let vendor = (id & 0xFFFF) as u16;
            let device = ((id >> 16) & 0xFFFF) as u16;
            if vendor == VIRTIO_VENDOR_ID && device == VIRTIO_GPU_DEVICE_ID {
                let bar0 = pci_read_config(b, d, 0, 0x10);
                if bar0 & 1 != 0 {
                    found = Some(((bar0 & !0x03) as usize, false));
                } else {
                    found = Some(((bar0 & !0x0F) as usize, true));
                }
                // Enable bus mastering + memory/IO space.
                let command = pci_read_config(b, d, 0, 0x04);
                pci_write_config(b, d, 0, 0x04, command | 0x06);
                info!(
                    "virtgpu: found virtio-gpu at {:02x}:{:02x}.0 (BAR0 {:#x}, {})",
                    b,
                    d,
                    found.unwrap().0,
                    if found.unwrap().1 { "mmio" } else { "pio" }
                );
                break 'outer;
            }
            if id == 0xFFFFFFFF {
                break;
            }
        }
    }
    let (base, _is_mmio) = match found {
        Some(f) => f,
        None => {
            info!("virtgpu: no virtio-gpu device found");
            return None;
        }
    };

    unsafe {
        // 1. Reset.
        write8(base, VIRTIO_PCI_COMMON_STATUS, 0);

        // 2. ACK + DRIVER.
        let mut status = read8(base, VIRTIO_PCI_COMMON_STATUS);
        status |= VIRTIO_PCI_STATUS_ACK;
        write8(base, VIRTIO_PCI_COMMON_STATUS, status);
        status |= VIRTIO_PCI_STATUS_DRIVER;
        write8(base, VIRTIO_PCI_COMMON_STATUS, status);

        // 3. Features: negotiate none.
        let device_features = read32(base, VIRTIO_PCI_COMMON_DRIVER_FEATURES);
        info!("virtgpu: device features: {:#x}", device_features);
        write32(base, VIRTIO_PCI_COMMON_DRIVER_FEATURES, 0);

        // 4. FEATURES_OK.
        status |= VIRTIO_PCI_STATUS_FEATURES_OK;
        write8(base, VIRTIO_PCI_COMMON_STATUS, status);
        status = read8(base, VIRTIO_PCI_COMMON_STATUS);
        if status & VIRTIO_PCI_STATUS_FEATURES_OK == 0 {
            info!("virtgpu: features not accepted");
            return None;
        }

        // 5. Create the control virtqueue (queue 0).
        write16(base, VIRTIO_PCI_COMMON_Q_SELECT, 0);
        let queue_size = read16(base, VIRTIO_PCI_COMMON_Q_SIZE) as usize;
        if queue_size == 0 {
            info!("virtgpu: queue size 0");
            return None;
        }
        let vq = Virtqueue::new(queue_size.min(64), 0)?;

        let desc_phys = vq.desc_phys_addr();
        let avail_phys = vq.avail_phys_addr();
        let used_phys = vq.used_phys_addr();

        write16(base, VIRTIO_PCI_COMMON_Q_SELECT, 0);
        write32(base, VIRTIO_PCI_COMMON_Q_DESC_LOW, desc_phys as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_DESC_HIGH, (desc_phys >> 32) as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_AVAIL_LOW, avail_phys as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_AVAIL_HIGH, (avail_phys >> 32) as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_USED_LOW, used_phys as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_USED_HIGH, (used_phys >> 32) as u32);
        write16(base, VIRTIO_PCI_COMMON_Q_ENABLE, 1);

        // 6. DRIVER_OK.
        status = read8(base, VIRTIO_PCI_COMMON_STATUS);
        status |= VIRTIO_PCI_STATUS_DRIVER_OK;
        write8(base, VIRTIO_PCI_COMMON_STATUS, status);

        // 7. Allocate the command DMA buffer.
        let mut dma = VirtqDmaAllocator::new();
        dma.init();
        let (cmd_buf, cmd_buf_phys) = dma.alloc_buffer(CMD_BUF_SIZE)?;

        let mut dev = VirtGpu {
            base,
            vq: Some(vq),
            cmd_buf,
            cmd_buf_phys,
            width: 0,
            height: 0,
            shadow: Vec::new(),
            font: match Font::from_bytes(builtin::SARASA_MONO) {
                Some(f) => f,
                None => {
                    info!("virtgpu: builtin font parse failed");
                    return None;
                }
            },
            ren: Renderer::new(),
            dec: Utf8Decoder::new(),
            cell: Cell { w: 1, h: 1, baseline: 0 },
            cols: 0,
            rows: 0,
            col: 0,
            row: 0,
            ready: false,
        };

        // 8. Query the display geometry.
        let req = VirtGpu::make_req(CMD_GET_DISPLAY_INFO, &[]);
        let resp_type = dev.ctrl_cmd(&req, 24 + 24);
        if resp_type != RESP_OK_DISPLAY_INFO {
            info!("virtgpu: GET_DISPLAY_INFO failed ({:#x})", resp_type);
            return None;
        }
        // resp_display_info: hdr (24B) + one dentry (24B):
        //   rect { x, y, width, height } + enabled + flags
        {
            let base_p = (dev.cmd_buf + CMD_BUF_SIZE / 2) as *const u32;
            let w = core::ptr::read_volatile(base_p.add(2));
            let h = core::ptr::read_volatile(base_p.add(3));
            let enabled = core::ptr::read_volatile(base_p.add(4));
            if enabled == 0 || w == 0 || h == 0 {
                info!("virtgpu: scanout {} disabled ({}x{})", SCANOUT_ID, w, h);
                return None;
            }
            dev.width = w;
            dev.height = h;
        }
        info!(
            "virtgpu: display {}x{} B8G8R8X8",
            dev.width, dev.height
        );

        // 9. Shadow framebuffer (zeroed = black).
        let fb_bytes = (dev.width as usize) * (dev.height as usize) * 4;
        let mut shadow = Vec::new();
        shadow.resize(fb_bytes, 0u8);
        dev.shadow = shadow;

        // 10. Create the 2D resource and attach the shadow as backing.
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&RESOURCE_ID.to_le_bytes());
        payload.extend_from_slice(&FORMAT_B8G8R8X8_UNORM.to_le_bytes());
        payload.extend_from_slice(&dev.width.to_le_bytes());
        payload.extend_from_slice(&dev.height.to_le_bytes());
        let req = VirtGpu::make_req(CMD_RESOURCE_CREATE_2D, &payload);
        let resp = dev.ctrl_cmd(&req, 24);
        if resp != RESP_OK_NODATA {
            info!("virtgpu: RESOURCE_CREATE_2D failed ({:#x})", resp);
            return None;
        }

        // attach_backing: resource_id, nr_entries, then memory entries.
        let shadow_phys = crate::virtqueue::virt_to_phys(dev.shadow.as_ptr() as usize);
        let mut payload = Vec::with_capacity(8 + 16);
        payload.extend_from_slice(&RESOURCE_ID.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes()); // nr_entries
        payload.extend_from_slice(&(shadow_phys as u64).to_le_bytes());
        payload.extend_from_slice(&(fb_bytes as u32).to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes()); // padding
        let req = VirtGpu::make_req(CMD_RESOURCE_ATTACH_BACKING, &payload);
        let resp = dev.ctrl_cmd(&req, 24);
        if resp != RESP_OK_NODATA {
            info!("virtgpu: RESOURCE_ATTACH_BACKING failed ({:#x})", resp);
            return None;
        }

        // 11. Bind the resource to scanout 0, full screen.
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&0u32.to_le_bytes()); // r.x
        payload.extend_from_slice(&0u32.to_le_bytes()); // r.y
        payload.extend_from_slice(&dev.width.to_le_bytes());
        payload.extend_from_slice(&dev.height.to_le_bytes());
        payload.extend_from_slice(&SCANOUT_ID.to_le_bytes());
        payload.extend_from_slice(&RESOURCE_ID.to_le_bytes());
        let req = VirtGpu::make_req(CMD_SET_SCANOUT, &payload);
        let resp = dev.ctrl_cmd(&req, 24);
        if resp != RESP_OK_NODATA {
            info!("virtgpu: SET_SCANOUT failed ({:#x})", resp);
            return None;
        }

        // 12. Text console geometry from the font's cell metrics.
        dev.cell = draw::cell_metrics(&dev.font, FONT_SIZE);
        if dev.cell.w == 0 || dev.cell.h == 0 {
            info!("virtgpu: invalid cell metrics");
            return None;
        }
        dev.cols = (dev.width as usize) / dev.cell.w as usize;
        dev.rows = (dev.height as usize) / dev.cell.h as usize;
        dev.col = 0;
        dev.row = 0;
        dev.ready = true;

        // 13. Paint the screen black once.
        dev.flush_rect(0, 0, dev.width, dev.height);

        info!(
            "virtgpu: console ready ({}x{} chars, Sarasa Fixed SC {}px)",
            dev.cols, dev.rows, FONT_SIZE as u32
        );
        Some(dev)
    }
}

impl VirtGpu {
    /// Push a rectangle of the shadow framebuffer to the host and flush
    /// it to the display.
    fn flush_rect(&mut self, x: u32, y: u32, w: u32, h: u32) {
        if !self.ready {
            return;
        }
        let pitch = self.width * 4;
        let offset = y * pitch + x * 4;

        // transfer_to_host_2d: rect + resource_id + offset
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&x.to_le_bytes());
        payload.extend_from_slice(&y.to_le_bytes());
        payload.extend_from_slice(&w.to_le_bytes());
        payload.extend_from_slice(&h.to_le_bytes());
        payload.extend_from_slice(&RESOURCE_ID.to_le_bytes());
        payload.extend_from_slice(&offset.to_le_bytes());
        let req = VirtGpu::make_req(CMD_TRANSFER_TO_HOST_2D, &payload);
        let resp = self.ctrl_cmd(&req, 24);
        if resp != RESP_OK_NODATA {
            info!("virtgpu: TRANSFER_TO_HOST_2D failed ({:#x})", resp);
            return;
        }

        // resource_flush: rect + resource_id + padding
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&x.to_le_bytes());
        payload.extend_from_slice(&y.to_le_bytes());
        payload.extend_from_slice(&w.to_le_bytes());
        payload.extend_from_slice(&h.to_le_bytes());
        payload.extend_from_slice(&RESOURCE_ID.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        let req = VirtGpu::make_req(CMD_RESOURCE_FLUSH, &payload);
        let resp = self.ctrl_cmd(&req, 24);
        if resp != RESP_OK_NODATA {
            info!("virtgpu: RESOURCE_FLUSH failed ({:#x})", resp);
        }
    }

    /// Write a pixel into the shadow framebuffer.
    fn put_pixel(&mut self, x: usize, y: usize, c: u32) {
        if x >= self.width as usize || y >= self.height as usize {
            return;
        }
        let off = y * (self.width as usize) * 4 + x * 4;
        unsafe {
            core::ptr::copy_nonoverlapping(
                c.to_le_bytes().as_ptr(),
                self.shadow.as_mut_ptr().add(off),
                4,
            );
        }
    }

    /// Fill one text cell with the background color.
    fn clear_cell(&mut self, col: usize, row: usize) {
        let x = col * self.cell.w as usize;
        let y = row * self.cell.h as usize;
        let cw = self.cell.w as usize;
        let ch = self.cell.h as usize;
        for yy in y..(y + ch).min(self.height as usize) {
            for xx in x..(x + cw).min(self.width as usize) {
                self.put_pixel(xx, yy, COLOR_BG);
            }
        }
    }

    /// Draw one character (cell-indexed) into the shadow framebuffer with
    /// the vector rasterizer (8-bit anti-aliased coverage blending).
    /// Returns the advance in cells (CJK glyphs are double-width).
    fn draw_char(&mut self, col: usize, row: usize, ch: char) -> usize {
        let Some(gi) = self.font.glyph_index(ch) else {
            return 1;
        };
        let x = (col * self.cell.w as usize) as i32;
        let y = (row * self.cell.h as usize) as i32 + self.cell.baseline as i32;
        let Some(g) = self.ren.render(&self.font, gi, FONT_SIZE, x as f32, y as f32) else {
            return 1;
        };
        let stride = (self.width as usize) * 4;
        blit_coverage(
            &mut self.shadow,
            stride,
            self.width as usize,
            self.height as usize,
            g.x0,
            g.y0,
            g.cov,
            g.w,
            g.h,
            COLOR_FG,
            COLOR_BG,
        );
        ((g.advance as usize + self.cell.w as usize / 2) / self.cell.w as usize).max(1)
    }

    fn newline(&mut self) {
        self.col = 0;
        self.row += 1;
        if self.row >= self.rows {
            self.row = self.rows - 1;
            // Scroll the shadow up by one text line.
            let pitch = (self.width as usize) * 4;
            let line_h = self.cell.h as usize;
            let line_bytes = line_h * pitch;
            let last = (self.rows - 1) * line_bytes;
            self.shadow.copy_within(line_bytes..last + line_bytes, 0);
            // Clear the final line.
            self.fill_rect(0, (self.rows - 1) * line_h, self.width as usize, line_h, COLOR_BG);
        }
    }

    /// Fill a pixel rectangle in the shadow framebuffer.
    fn fill_rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: u32) {
        let xmax = (x0 + w).min(self.width as usize);
        let ymax = (y0 + h).min(self.height as usize);
        for y in y0..ymax {
            for x in x0..xmax {
                self.put_pixel(x, y, c);
            }
        }
    }

    /// Write a batch of console bytes (with \n, \r, \b, \t handling) to
    /// the virtual GPU text console, then push the dirty scanlines out.
    pub fn console_write(&mut self, bytes: &[u8]) {
        if !self.ready {
            return;
        }
        let mut min_row = self.row;
        let mut max_row = self.row;

        for &b in bytes {
            match b {
                b'\n' => self.newline(),
                b'\r' => self.col = 0,
                0x08 => {
                    if self.col > 0 {
                        self.col -= 1;
                        self.clear_cell(self.col, self.row);
                    }
                }
                b'\t' => {
                    let target = (self.col + 8) & !7;
                    while self.col < target.min(self.cols) {
                        self.putc_raw(b' ');
                    }
                }
                _ => {
                    // UTF-8 incremental decode: complete chars only.
                    let Some(ch) = self.dec.feed(b) else {
                        continue;
                    };
                    if self.col >= self.cols {
                        self.newline();
                    }
                    self.col += self.draw_char(self.col, self.row, ch);
                }
            }
            if self.row < min_row {
                min_row = self.row;
            }
            if self.row > max_row {
                max_row = self.row;
            }
        }

        // Push all scanlines the cursor touched (plus one for the
        // scrolled content) to the host.
        if max_row >= min_row {
            let line_h = self.cell.h as usize;
            let y = (min_row * line_h) as u32;
            let h = ((max_row - min_row + 1) * line_h) as u32;
            self.flush_rect(0, y, self.width, h);
        }
    }

    /// Putc without dirty tracking (internal use).
    fn putc_raw(&mut self, b: u8) {
        let Some(ch) = self.dec.feed(b) else {
            return;
        };
        if self.col >= self.cols {
            self.newline();
        }
        self.col += self.draw_char(self.col, self.row, ch);
    }
}
