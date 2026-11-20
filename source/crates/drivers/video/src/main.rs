//! Video/Graphics Driver Framework
//!
//! The server provides a virtio-gpu text console and reports its geometry.
//! The VBE and DRM/KMS types are not active backends.
//!
//! # Graphics Architecture
//!
//! The graphics subsystem consists of:
//! - Framebuffer (video memory)
//! - Display Controller (GPU)
//! - Mode Settings (resolution, color depth, refresh rate)

#![no_std]
#![no_main]
#![allow(dead_code)]

extern crate alloc;

// DRM double buffering allocates framebuffers with `Vec`, so a real
// free-list allocator is required (long-lived server).
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

fn init_allocator() {
    unsafe {
        let base = core::ptr::addr_of_mut!(HEAP_SPACE) as *mut MaybeUninit<u8>;
        ALLOC.lock().init(base.cast::<u8>(), HEAP_SIZE);
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

mod drm;
mod virtgpu;
mod virtqueue;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const VIDEO_ENDPOINT: Endpoint = Endpoint::new(0x38);

/// The active virtio-gpu device (None when no GPU is present).
static VGPU: spin::Mutex<Option<virtgpu::VirtGpu>> = spin::Mutex::new(None);

/// Console-write message (sent by the tty driver): every batch of
/// TTY_WRITE output is mirrored to the GPU text console.
/// Layout: u32(4) = byte count, data[8..] = text bytes.
const VIDEO_CONSOLE_WRITE: u32 = 0x0007;

// Video constants
const VBE_MODE_PRESENT: u16 = 0x4F00;
const VBE_MODE_INFO: u16 = 0x4F01;
const VBE_SET_MODE: u16 = 0x4F02;
const VBE_GET_MODE: u16 = 0x4F03;
const VBE_GET_CRTC: u16 = 0x4F05;
const VBE_SET_CRTC: u16 = 0x4F06;
const VBE_GET_DISPLAY_START: u16 = 0x4F07;
const VBE_SET_DISPLAY_START: u16 = 0x4F07;
const VBE_GET_DAC: u16 = 0x4F08;
const VBE_SET_DAC: u16 = 0x4F09;
const VBE_GET_PERM_SCREEN: u16 = 0x4F0A;
const VBE_SET_PERM_SCREEN: u16 = 0x4F0B;
const VBE_GET_GMTR: u16 = 0x4F0C;
const VBE_SET_GMTR: u16 = 0x4F0D;
const VBE_GET_FONT: u16 = 0x4F30;
const VBE_SET_FONT: u16 = 0x4F31;

// VBE return codes
const VBE_OK: u16 = 0x004F;
const VBE_NOT_SUPPORTED: u16 = 0x004E;
const VBE_INVALID_MODE: u16 = 0x004D;
const VBE_OUT_OF_MEMORY: u16 = 0x004C;

// VBE mode attributes
const VBE_MODE_SUPPORTED: u16 = 0x0001;
const VBE_MODE_GRAPHICS: u16 = 0x0010;
const VBE_MODE_COLOR: u16 = 0x0008;
const VBE_MODE_LINEAR_FB: u16 = 0x0080;

// VBE memory model types
const VBE_MEMORY_PACKED: u8 = 0x04;
const VBE_MEMORY_DGROUP: u8 = 0x06;
const VBE_MEMORY_PLANAR: u8 = 0x04;
const VBE_MEMORY_RGB: u8 = 0x06;

// Color format
const COLOR_FORMAT_RGB15: u8 = 0x10;
const COLOR_FORMAT_RGB16: u8 = 0x11;
const COLOR_FORMAT_RGB24: u8 = 0x12;
const COLOR_FORMAT_RGB32: u8 = 0x13;

// Video IOCTL requests
const VIDEO_GET_INFO: u32 = 0x01;
const VIDEO_SET_MODE: u32 = 0x02;
const VIDEO_GET_MODE: u32 = 0x03;
const VIDEO_SET_PALETTE: u32 = 0x04;
const VIDEO_GET_PALETTE: u32 = 0x05;
const VIDEO_FB_COPY: u32 = 0x06;
const VIDEO_FB_FILL: u32 = 0x07;
const VIDEO_FB_LINE: u32 = 0x08;
const VIDEO_FB_RECT: u32 = 0x09;
const VIDEO_FB_SYNC: u32 = 0x0A;

// ─── VBE Structures ──────────────────────────────────────────────────────

/// VBE Controller Information (256 bytes)
#[derive(Debug)]
#[repr(C)]
pub struct VbeControllerInfo {
    pub vbe_signature: [u8; 4],
    pub vbe_version: u16,
    pub oem_string_ptr: u32,
    pub capabilities: u32,
    pub mode_ptr: u32,
    pub total_memory: u16,
    pub oem_software_rev: u16,
    pub oem_vendor_name_ptr: u32,
    pub oem_product_name_ptr: u32,
    pub oem_product_rev_ptr: u32,
    pub reserved: [u8; 222],
    pub oem_data: [u8; 256],
}

impl VbeControllerInfo {
    pub fn is_valid(&self) -> bool {
        &self.vbe_signature == b"VBE2"
    }

    pub fn version(&self) -> (u8, u8) {
        let major = (self.vbe_version >> 8) as u8;
        let minor = (self.vbe_version & 0xFF) as u8;
        (major, minor)
    }

    pub fn has_linear_framebuffer(&self) -> bool {
        (self.capabilities & 0x0001) != 0
    }

    pub fn has_vbe_dac(&self) -> bool {
        (self.capabilities & 0x0002) != 0
    }

    pub fn has_vbe_external_int(&self) -> bool {
        (self.capabilities & 0x0004) != 0
    }
}

/// VBE Mode Information (256 bytes)
#[derive(Debug)]
#[repr(C)]
pub struct VbeModeInfo {
    pub mode_attributes: u16,
    pub window_a_attributes: u8,
    pub window_b_attributes: u8,
    pub window_granularity: u16,
    pub window_size: u16,
    pub window_a_segment: u16,
    pub window_b_segment: u16,
    pub window_func_ptr: u32,
    pub bytes_per_scanline: u16,
    pub x_resolution: u16,
    pub y_resolution: u16,
    pub x_char_size: u8,
    pub y_char_size: u8,
    pub number_of_planes: u8,
    pub bits_per_pixel: u8,
    pub number_of_banks: u8,
    pub memory_model: u8,
    pub bank_size: u8,
    pub number_of_image_pages: u8,
    pub reserved1: u8,
    pub linear_red_mask: u8,
    pub linear_green_mask: u8,
    pub linear_blue_mask: u8,
    pub linear_rsvd_mask: u8,
    pub linear_direct_color_mode_info: u8,
    pub linear_base_address: u32,
    pub linear_bytes_per_scanline: u32,
    pub linear_number_of_image_pages: u8,
    pub linear_red_mask_size: u8,
    pub linear_red_field_position: u8,
    pub linear_green_mask_size: u8,
    pub linear_green_field_position: u8,
    pub linear_blue_mask_size: u8,
    pub linear_blue_field_position: u8,
    pub linear_rsvd_mask_size: u8,
    pub linear_rsvd_field_position: u8,
    pub max_pixel_clock: u32,
    pub reserved2: [u8; 189],
}

impl VbeModeInfo {
    pub fn is_supported(&self) -> bool {
        (self.mode_attributes & VBE_MODE_SUPPORTED) != 0
    }

    pub fn is_graphics(&self) -> bool {
        (self.mode_attributes & VBE_MODE_GRAPHICS) != 0
    }

    pub fn is_linear(&self) -> bool {
        (self.mode_attributes & VBE_MODE_LINEAR_FB) != 0
    }

    pub fn width(&self) -> u16 {
        self.x_resolution
    }

    pub fn height(&self) -> u16 {
        self.y_resolution
    }

    pub fn bpp(&self) -> u8 {
        self.bits_per_pixel
    }

    pub fn pitch(&self) -> u32 {
        if self.is_linear() {
            self.linear_bytes_per_scanline as u32
        } else {
            self.bytes_per_scanline as u32
        }
    }

    pub fn framebuffer_size(&self) -> u32 {
        self.pitch() * self.y_resolution as u32
    }
}

// ─── Video Device ─────────────────────────────────────────────────────────

/// Video device state
#[derive(Debug)]
pub struct VideoDevice {
    pub width: u32,
    pub height: u32,
    pub bpp: u32,
    pub pitch: u32,
    pub framebuffer: u32,
    pub mode: u16,
    pub double_buffer: bool,
    pub current_buffer: u32,
    pub dirty_rects: [DirtyRect; 64],
    pub dirty_count: usize,
}

impl DirtyRect {
    /// Constant counterpart of `Default::default()` for use in const fns.
    const EMPTY: Self = Self { x: 0, y: 0, width: 0, height: 0 };
}

impl VideoDevice {
    pub const fn new() -> Self {
        Self {
            width: 800,
            height: 600,
            bpp: 32,
            pitch: 3200,
            framebuffer: 0,
            mode: 0,
            double_buffer: false,
            current_buffer: 0,
            dirty_rects: [DirtyRect::EMPTY; 64],
            dirty_count: 0,
        }
    }

    pub fn set_mode(&mut self, width: u32, height: u32, bpp: u32) {
        self.width = width;
        self.height = height;
        self.bpp = bpp;
        self.pitch = (width * ((bpp + 7) / 8) + 3) & !3u32;
    }

    pub fn set_framebuffer(&mut self, fb: u32) {
        self.framebuffer = fb;
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DirtyRect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// Video mode
#[derive(Debug, Clone, Copy)]
pub struct VideoMode {
    pub mode_number: u16,
    pub width: u16,
    pub height: u16,
    pub bpp: u8,
    pub refresh_rate: u16,
}

impl VideoMode {
    pub fn new(mode: u16, width: u16, height: u16, bpp: u8) -> Self {
        Self {
            mode_number: mode,
            width,
            height,
            bpp,
            refresh_rate: 60,
        }
    }
}

/// Color structure (RGBA)
#[derive(Debug, Clone, Copy, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn to_rgb565(&self) -> u16 {
        let r = (self.r as u16 >> 3) & 0x1F;
        let g = (self.g as u16 >> 2) & 0x3F;
        let b = (self.b as u16 >> 3) & 0x1F;
        (r << 11) | (g << 5) | b
    }

    pub fn to_rgb888(&self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn to_bgr888(&self) -> u32 {
        ((self.b as u32) << 16) | ((self.g as u32) << 8) | (self.r as u32)
    }

    pub fn to_rgba8888(&self) -> u32 {
        ((self.r as u32) << 24) | ((self.g as u32) << 16) | 
        ((self.b as u32) << 8) | (self.a as u32)
    }

    pub fn to_bgra8888(&self) -> u32 {
        ((self.b as u32) << 24) | ((self.g as u32) << 16) | 
        ((self.r as u32) << 8) | (self.a as u32)
    }
}

/// Point structure
#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Rectangle structure
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self { x, y, width, height }
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.width as i32 &&
        py >= self.y && py < self.y + self.height as i32
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.x + other.width as i32 &&
        self.x + self.width as i32 > other.x &&
        self.y < other.y + other.height as i32 &&
        self.y + self.height as i32 > other.y
    }
}

/// Font structure
#[derive(Debug)]
pub struct Font {
    pub width: u8,
    pub height: u8,
    pub data: &'static [u8],
}

impl Font {
    pub fn new_8x8() -> Self {
        Self {
            width: 8,
            height: 8,
            data: include_bytes!("fonts/font8x8.bin"),
        }
    }

    pub fn new_8x16() -> Self {
        Self {
            width: 8,
            height: 16,
            data: include_bytes!("fonts/font8x16.bin"),
        }
    }
}

// ─── Graphics Primitives ─────────────────────────────────────────────────

/// Draw a pixel at (x, y) with the given color
pub fn draw_pixel(fb: &mut [u8], width: u32, height: u32, bpp: u32, 
                  x: i32, y: i32, color: &Color) {
    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
        return;
    }

    let pitch = ((width * ((bpp + 7) / 8) + 3) & !3u32) as usize;
    let offset = (y as usize * pitch) + (x as usize * (bpp as usize / 8));

    match bpp {
        8 => {
            fb[offset] = color.r;
        }
        16 => {
            let c = color.to_rgb565();
            fb[offset..offset + 2].copy_from_slice(&c.to_le_bytes());
        }
        24 => {
            fb[offset] = color.b;
            fb[offset + 1] = color.g;
            fb[offset + 2] = color.r;
        }
        32 => {
            let c = color.to_rgba8888();
            fb[offset..offset + 4].copy_from_slice(&c.to_le_bytes());
        }
        _ => {}
    }
}

/// Fill a rectangle with the given color
pub fn fill_rect(fb: &mut [u8], width: u32, height: u32, bpp: u32,
                 rect: &Rect, color: &Color) {
    let x1 = rect.x.max(0);
    let y1 = rect.y.max(0);
    let x2 = (rect.x + rect.width as i32).min(width as i32);
    let y2 = (rect.y + rect.height as i32).min(height as i32);

    if x2 <= x1 || y2 <= y1 {
        return;
    }

    let pitch = ((width * ((bpp + 7) / 8) + 3) & !3u32) as usize;
    let bytes_per_pixel = bpp as usize / 8;

    for y in y1..y2 {
        let row_offset = (y as usize * pitch) + (x1 as usize * bytes_per_pixel);
        for x in x1..x2 {
            let offset = row_offset + ((x - x1) as usize * bytes_per_pixel);
            match bpp {
                16 => {
                    let c = color.to_rgb565();
                    fb[offset..offset + 2].copy_from_slice(&c.to_le_bytes());
                }
                24 => {
                    fb[offset] = color.b;
                    fb[offset + 1] = color.g;
                    fb[offset + 2] = color.r;
                }
                32 => {
                    let c = color.to_rgba8888();
                    fb[offset..offset + 4].copy_from_slice(&c.to_le_bytes());
                }
                _ => {}
            }
        }
    }
}

/// Draw a horizontal line
pub fn draw_hline(fb: &mut [u8], width: u32, height: u32, bpp: u32,
                   x1: i32, x2: i32, y: i32, color: &Color) {
    let rect = Rect::new(x1, y, (x2 - x1) as u32, 1);
    fill_rect(fb, width, height, bpp, &rect, color);
}

/// Draw a vertical line
pub fn draw_vline(fb: &mut [u8], width: u32, height: u32, bpp: u32,
                   x: i32, y1: i32, y2: i32, color: &Color) {
    let rect = Rect::new(x, y1, 1, (y2 - y1) as u32);
    fill_rect(fb, width, height, bpp, &rect, color);
}

/// Draw a rectangle outline
pub fn draw_rect(fb: &mut [u8], width: u32, height: u32, bpp: u32,
                 rect: &Rect, color: &Color) {
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = rect.x + rect.width as i32 - 1;
    let y2 = rect.y + rect.height as i32 - 1;

    draw_hline(fb, width, height, bpp, x1, x2 + 1, y1, color);
    draw_hline(fb, width, height, bpp, x1, x2 + 1, y2, color);
    draw_vline(fb, width, height, bpp, x1, y1, y2 + 1, color);
    draw_vline(fb, width, height, bpp, x2, y1, y2 + 1, color);
}

// ─── Video Message Handlers ─────────────────────────────────────────────

fn video_open() -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0001);
    reply.set_u32(4, 0);
    reply
}

fn video_close() -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0002);
    reply.set_u32(4, 0);
    reply
}

fn video_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0003);
    reply.set_u32(4, 0);
    let _ = msg;
    reply
}

fn video_write(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0004);
    reply.set_u32(4, 0);
    let _ = msg;
    reply
}

fn video_ioctl(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0005);
    
    let request = msg.get_u32(4);
    
    match request {
        VIDEO_GET_INFO => {
            if let Some(dev) = VGPU.lock().as_ref() {
                reply.set_u32(8, dev.width);   // width
                reply.set_u32(12, dev.height); // height
                reply.set_u32(16, 32);         // bpp (B8G8R8X8)
                reply.set_u32(20, dev.width * 4); // pitch
                reply.set_u32(24, 0);          // framebuffer (shadow-backed)
            } else {
                reply.set_u32(4, Error::NoDev.errno() as u32);
            }
        }
        VIDEO_SET_MODE | VIDEO_GET_MODE | VIDEO_SET_PALETTE | VIDEO_GET_PALETTE
        | VIDEO_FB_COPY | VIDEO_FB_FILL | VIDEO_FB_LINE | VIDEO_FB_RECT | VIDEO_FB_SYNC => {
            reply.set_u32(4, Error::NoSys.errno() as u32);
        }
        _ => {
            reply.set_u32(4, Error::Inval.errno() as u32);
        }
    }
    
    reply
}

fn video_getstat() -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0006);
    reply.set_u32(4, 0);
    reply
}

// ─── Main Entry Point ─────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("video: video driver starting (endpoint {:?})", VIDEO_ENDPOINT);

    // Initialize the heap (used by DRM double buffering and the
    // virtio-gpu shadow framebuffer).
    init_allocator();

    // Probe the virtio-gpu (virtual GPU under QEMU). When present it
    // provides the real display; the kernel's fbcon early console output
    // continues here through the tty mirror.
    match virtgpu::init() {
        Some(dev) => {
            info!(
                "video: virtio-gpu display {}x{}, text console {}x{} chars",
                dev.width,
                dev.height,
                dev.cols,
                dev.rows
            );
            *VGPU.lock() = Some(dev);
        }
        None => {
            info!("video: no virtio-gpu present");
        }
    }

    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(call);

    match call {
        0x0001 => {
            reply = video_open();
        }
        0x0002 => {
            reply = video_close();
        }
        0x0003 => {
            reply = video_read(msg);
        }
        0x0004 => {
            reply = video_write(msg);
        }
        0x0005 => {
            reply = video_ioctl(msg);
        }
        0x0006 => {
            reply = video_getstat();
        }
        VIDEO_CONSOLE_WRITE => {
            reply = video_console_write(msg);
        }
        _ => {
            reply.set_u32(4, Error::NoSys.errno() as u32);
        }
    }
    
    Some(reply)
}

/// Console bytes written through the tty mirror.
///
/// Message layout: u32(4) = byte count, data[8..] = text bytes.
fn video_console_write(msg: &RawMessage) -> RawMessage {
    let count = msg.get_u32(4) as usize;
    // Payload area: data[8..MSG_SIZE].
    let count = count.min(common::consts::MSG_SIZE - 8);
    let bytes: &[u8] = if count > 0 {
        &msg.data[8..8 + count]
    } else {
        &[]
    };

    if let Some(dev) = VGPU.lock().as_mut() {
        dev.console_write(bytes);
    } else {
        // No GPU: keep the serial console as the only output.
    }

    let mut reply = RawMessage::zeroed();
    reply.set_m_type(VIDEO_CONSOLE_WRITE);
    reply.set_u32(4, 0);
    reply
}
