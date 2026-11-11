//! Video Driver - VBE/DRM Implementation
//!
//! This module provides complete graphics implementations:
//! - VBE (VESA BIOS Extensions) support
//! - DRM/KMS (Direct Rendering Manager) framework
//! - Framebuffer operations
//! - 2D graphics primitives

#![allow(dead_code)]

use alloc::vec;
use alloc::vec::Vec;
use crate::{
    VideoDevice, VideoMode, Color, Rect, Point, DirtyRect, VideoState, STATE,
    VbeControllerInfo, VbeModeInfo,
    VIDEO_GET_INFO, VIDEO_SET_MODE, VIDEO_GET_MODE,
    VIDEO_FB_COPY, VIDEO_FB_FILL, VIDEO_FB_LINE, VIDEO_FB_RECT,
    VBE_MODE_PRESENT, VBE_MODE_INFO, VBE_SET_MODE, VBE_GET_MODE,
};

/// DRM device state
#[derive(Debug)]
pub struct DrmDevice {
    pub device_name: &'static str,
    pub version: u32,
    pub fb_width: u32,
    pub fb_height: u32,
    pub fb_stride: u32,
    pub fb_bpp: u32,
    pub fb_format: DrmFormat,
    pub fb_base: u64,
    pub planes: Vec<DrmPlane>,
    pub connectors: Vec<DrmConnector>,
    pub encoders: Vec<DrmEncoder>,
    pub crtcs: Vec<DrmCrtc>,
}

impl DrmDevice {
    pub fn new(name: &'static str) -> Self {
        Self {
            device_name: name,
            version: 1,
            fb_width: 0,
            fb_height: 0,
            fb_stride: 0,
            fb_bpp: 0,
            fb_format: DrmFormat::Xrgb8888,
            fb_base: 0,
            planes: Vec::new(),
            connectors: Vec::new(),
            encoders: Vec::new(),
            crtcs: Vec::new(),
        }
    }

    /// Check if device is initialized
    pub fn is_initialized(&self) -> bool {
        self.fb_width > 0 && self.fb_height > 0
    }
}

/// DRM pixel formats
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrmFormat {
    Xrgb8888,
    Xrgb2101010,
    Rgb565,
    C8,
}

impl DrmFormat {
    /// Get bytes per pixel
    pub fn bytes_per_pixel(&self) -> u32 {
        match self {
            DrmFormat::Xrgb8888 => 4,
            DrmFormat::Xrgb2101010 => 4,
            DrmFormat::Rgb565 => 2,
            DrmFormat::C8 => 1,
        }
    }

    /// Get format fourcc code
    pub fn fourcc(&self) -> u32 {
        match self {
            DrmFormat::Xrgb8888 => 0x34324258, // 'XBGR' little endian
            DrmFormat::Xrgb2101010 => 0x32334258,
            DrmFormat::Rgb565 => 0x36314752,
            DrmFormat::C8 => 0x38434341,
        }
    }
}

/// DRM plane (layer)
#[derive(Debug)]
pub struct DrmPlane {
    pub id: u32,
    pub crtc_id: u32,
    pub fb_id: u32,
    pub src_x: u32,
    pub src_y: u32,
    pub src_w: u32,
    pub src_h: u32,
    pub crtc_x: i32,
    pub crtc_y: i32,
    pub crtc_w: u32,
    pub crtc_h: u32,
    pub alpha: u16,
}

impl DrmPlane {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            crtc_id: 0,
            fb_id: 0,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            crtc_x: 0,
            crtc_y: 0,
            crtc_w: 0,
            crtc_h: 0,
            alpha: 0xFFFF,
        }
    }
}

/// DRM connector (display output)
#[derive(Debug)]
pub struct DrmConnector {
    pub id: u32,
    pub name: &'static str,
    pub connector_type: ConnectorType,
    pub state: ConnectorState,
    pub possible_encoders: Vec<u32>,
    pub possible_crtcs: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectorType {
    Vga,
    Dvi,
    Hdmi,
    DisplayPort,
    Lvds,
    Embedded,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectorState {
    Disconnected,
    Connected,
    Unknown,
}

/// DRM encoder
#[derive(Debug)]
pub struct DrmEncoder {
    pub id: u32,
    pub encoder_type: EncoderType,
    pub possible_crtcs: Vec<u32>,
    pub possible_clones: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EncoderType {
    None,
    Dac,
    Tmds,
    Lvds,
    Tvdac,
}

/// DRM CRTC (display controller)
#[derive(Debug)]
pub struct DrmCrtc {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub mode: Option<DrmMode>,
    pub gamma_size: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct DrmMode {
    pub clock: u32,
    pub hdisplay: u16,
    pub hsync_start: u16,
    pub hsync_end: u16,
    pub htotal: u16,
    pub vdisplay: u16,
    pub vsync_start: u16,
    pub vsync_end: u16,
    pub vtotal: u16,
    pub flags: u32,
    pub hskew: u16,
    pub vscan: u16,
}

impl DrmMode {
    pub fn new(width: u16, height: u16, refresh: u16) -> Self {
        let vtotal = (height as f32 * 1.05) as u16;
        let htotal = (width as f32 * 1.2) as u16;
        Self {
            clock: ((width as u32 * height as u32 * refresh as u32) as f32 / 1e6) as u32,
            hdisplay: width,
            hsync_start: (width as f32 * 1.05) as u16,
            hsync_end: (width as f32 * 1.08) as u16,
            htotal,
            vdisplay: height,
            vsync_start: vtotal - 3,
            vsync_end: vtotal - 1,
            vtotal,
            flags: 0,
            hskew: 0,
            vscan: 0,
        }
    }

    pub fn vrefresh(&self) -> u16 {
        if self.vtotal > 0 && self.htotal > 0 {
            ((self.clock as u64 * 1000) / (self.htotal as u64 * self.vtotal as u64)) as u16
        } else {
            0
        }
    }

    pub fn hsync() -> u16 {
        0 // Would be calculated from timing
    }
}

/// DRM framebuffer
#[derive(Debug)]
pub struct DrmFramebuffer {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub format: DrmFormat,
    pub pitches: [u32; 4],
    pub offsets: [u32; 4],
    pub handles: [u32; 4],
    pub base: u64,
}

impl DrmFramebuffer {
    pub fn new(id: u32, width: u32, height: u32, format: DrmFormat) -> Self {
        let bpp = format.bytes_per_pixel();
        let pitch = ((width * bpp + 3) & !3u32);
        
        Self {
            id,
            width,
            height,
            format,
            pitches: [pitch, 0, 0, 0],
            offsets: [0, 0, 0, 0],
            handles: [0, 0, 0, 0],
            base: 0,
        }
    }

    pub fn size(&self) -> u64 {
        self.pitches[0] as u64 * self.height as u64
    }
}

/// VBE mode list parser
pub fn parse_vbe_mode_list(mode_ptr: u32) -> Vec<u16> {
    let mut modes = Vec::new();
    let mut addr = mode_ptr as *const u16;
    
    // Read modes until we hit 0xFFFF
    loop {
        let mode = unsafe { core::ptr::read_volatile(addr) };
        if mode == 0xFFFF {
            break;
        }
        modes.push(mode);
        addr = addr.wrapping_offset(1);
    }
    
    modes
}

/// VBE mode information
#[derive(Debug)]
pub struct VbeModeDetail {
    pub mode: u16,
    pub width: u16,
    pub height: u16,
    pub bpp: u8,
    pub linear: bool,
    pub lfb: u32,
    pub pitch: u32,
}

impl VbeModeDetail {
    pub fn from_info(mode: u16, info: &VbeModeInfo) -> Self {
        Self {
            mode,
            width: info.x_resolution,
            height: info.y_resolution,
            bpp: info.bits_per_pixel,
            linear: (info.mode_attributes & 0x80) != 0,
            lfb: info.linear_base_address,
            pitch: if (info.mode_attributes & 0x80) != 0 {
                info.linear_bytes_per_scanline as u32
            } else {
                info.bytes_per_scanline as u32
            },
        }
    }

    pub fn is_graphic(&self) -> bool {
        self.bpp >= 8
    }
}

/// Framebuffer operations
pub fn fb_copy_area(fb: &mut [u8], src_x: usize, src_y: usize, 
                    dst_x: usize, dst_y: usize, width: usize, height: usize,
                    stride: usize, bpp: usize) {
    if width == 0 || height == 0 {
        return;
    }
    
    let bytes_per_pixel = bpp / 8;
    let copy_bytes = width * bytes_per_pixel;
    
    // Copy line by line
    for i in 0..height {
        let src_row = if src_y + i < dst_y { src_y + i } else { src_y + i };
        let dst_row = if dst_y + i > src_y { dst_y + i } else { dst_y + i };
        
        let src_offset = src_row * stride + src_x * bytes_per_pixel;
        let dst_offset = dst_row * stride + dst_x * bytes_per_pixel;
        
        if dst_offset + copy_bytes <= fb.len() && src_offset + copy_bytes <= fb.len() {
            // copy_within handles overlapping regions correctly (memmove).
            fb.copy_within(
                src_offset..src_offset + copy_bytes,
                dst_offset,
            );
        }
    }
}

pub fn fb_fill_rect(fb: &mut [u8], x: usize, y: usize, 
                    width: usize, height: usize, color: u32, 
                    stride: usize, bpp: usize) {
    if width == 0 || height == 0 {
        return;
    }
    
    let bytes_per_pixel = bpp / 8;
    
    // Fill row by row
    for row in 0..height {
        let row_offset = (y + row) * stride + x * bytes_per_pixel;
        
        for col in 0..width {
            let offset = row_offset + col * bytes_per_pixel;
            if offset + bytes_per_pixel <= fb.len() {
                match bytes_per_pixel {
                    2 => {
                        fb[offset] = (color & 0xFF) as u8;
                        fb[offset + 1] = ((color >> 8) & 0xFF) as u8;
                    }
                    3 => {
                        fb[offset] = (color & 0xFF) as u8;
                        fb[offset + 1] = ((color >> 8) & 0xFF) as u8;
                        fb[offset + 2] = ((color >> 16) & 0xFF) as u8;
                    }
                    4 => {
                        fb[offset] = (color & 0xFF) as u8;
                        fb[offset + 1] = ((color >> 8) & 0xFF) as u8;
                        fb[offset + 2] = ((color >> 16) & 0xFF) as u8;
                        fb[offset + 3] = ((color >> 24) & 0xFF) as u8;
                    }
                    _ => {}
                }
            }
        }
    }
}

pub fn fb_draw_line(fb: &mut [u8], x0: usize, y0: usize,
                    x1: usize, y1: usize, color: u32,
                    stride: usize, bpp: usize) {
    // Bresenham's line algorithm
    let dx = (x1 as i32 - x0 as i32).abs() as usize;
    let dy = (y1 as i32 - y0 as i32).abs() as usize;
    let sx = if x0 < x1 { 1 } else { 0usize.wrapping_neg() };
    let sy = if y0 < y1 { 1 } else { 0usize.wrapping_neg() };
    let mut err = dx as i32 - dy as i32;
    
    let mut x = x0;
    let mut y = y0;
    
    loop {
        fb_put_pixel(fb, x, y, color, stride, bpp);
        
        if x == x1 && y == y1 {
            break;
        }
        
        let e2 = 2 * err;
        if e2 > -(dy as i32) {
            err -= dy as i32;
            x = x.wrapping_add(sx);
        }
        if e2 < dx as i32 {
            err += dx as i32;
            y = y.wrapping_add(sy);
        }
    }
}

fn fb_put_pixel(fb: &mut [u8], x: usize, y: usize, color: u32,
                stride: usize, bpp: usize) {
    let bytes_per_pixel = bpp / 8;
    let offset = y * stride + x * bytes_per_pixel;
    
    if offset + bytes_per_pixel <= fb.len() {
        match bytes_per_pixel {
            2 => {
                fb[offset] = (color & 0xFF) as u8;
                fb[offset + 1] = ((color >> 8) & 0xFF) as u8;
            }
            3 => {
                fb[offset] = (color & 0xFF) as u8;
                fb[offset + 1] = ((color >> 8) & 0xFF) as u8;
                fb[offset + 2] = ((color >> 16) & 0xFF) as u8;
            }
            4 => {
                fb[offset] = (color & 0xFF) as u8;
                fb[offset + 1] = ((color >> 8) & 0xFF) as u8;
                fb[offset + 2] = ((color >> 16) & 0xFF) as u8;
                fb[offset + 3] = ((color >> 24) & 0xFF) as u8;
            }
            _ => {}
        }
    }
}

pub fn fb_get_pixel(fb: &[u8], x: usize, y: usize,
                    stride: usize, bpp: usize) -> u32 {
    let bytes_per_pixel = bpp / 8;
    let offset = y * stride + x * bytes_per_pixel;
    
    if offset + bytes_per_pixel > fb.len() {
        return 0;
    }
    
    match bytes_per_pixel {
        1 => fb[offset] as u32,
        2 => (fb[offset] as u32) | ((fb[offset + 1] as u32) << 8),
        3 => (fb[offset] as u32) | ((fb[offset + 1] as u32) << 8) | ((fb[offset + 2] as u32) << 16),
        4 => (fb[offset] as u32) | ((fb[offset + 1] as u32) << 8) | 
             ((fb[offset + 2] as u32) << 16) | ((fb[offset + 3] as u32) << 24),
        _ => 0,
    }
}

/// Blt operations (bit block transfer)
#[derive(Debug)]
pub struct BltOperation {
    pub operation: BltOp,
    pub src_x: i32,
    pub src_y: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub width: u32,
    pub height: u32,
    pub rop: RasterOp,
}

#[derive(Debug, Clone, Copy)]
pub enum BltOp {
    Copy,
    Fill,
    Pattern,
    Scroll,
}

#[derive(Debug, Clone, Copy)]
pub enum RasterOp {
    Copy,
    Or,
    And,
    Xor,
    Invert,
    Clear,
    Set,
}

/// f32 powf for no_std: exp2(y * log2(x)) via ln/exp series.
fn powf_no_std(x: f32, y: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    // ln(x) via atanh series: ln(x) = 2*atanh((x-1)/(x+1))
    let t = (x - 1.0) / (x + 1.0);
    let t2 = t * t;
    let mut sum = 0.0f32;
    let mut term = t;
    let mut n = 1;
    while n < 30 {
        sum += term / (2 * n - 1) as f32;
        term *= t2;
        n += 1;
    }
    let ln_x = 2.0 * sum;
    // exp(y*ln_x) via series on exp
    let z = y * ln_x;
    let mut sum_e = 1.0f32;
    let mut term_e = 1.0f32;
    let mut k = 1;
    while k < 20 {
        term_e *= z / k as f32;
        sum_e += term_e;
        k += 1;
    }
    sum_e
}

/// Color space conversion
pub mod colorspace {
    use super::powf_no_std;

    /// sRGB to linear RGB conversion
    pub fn srgb_to_linear(c: u8) -> f32 {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            powf_no_std((c + 0.055) / 1.055, 2.4)
        }
    }

    /// Linear RGB to sRGB conversion
    pub fn linear_to_srgb(c: f32) -> u8 {
        let c = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * powf_no_std(c, 1.0 / 2.4) - 0.055
        };
        (c.clamp(0.0, 1.0) * 255.0) as u8
    }

    /// RGB to HSV conversion
    pub fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
        let r = r as f32 / 255.0;
        let g = g as f32 / 255.0;
        let b = b as f32 / 255.0;

        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;

        let h = if delta == 0.0 {
            0.0
        } else if max == r {
            60.0 * (((g - b) / delta) % 6.0)
        } else if max == g {
            60.0 * (((b - r) / delta) + 2.0)
        } else {
            60.0 * (((r - g) / delta) + 4.0)
        };

        let s = if max == 0.0 { 0.0 } else { delta / max };
        let v = max;

        (h, s, v)
    }

    /// HSV to RGB conversion
    pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;

        let (r, g, b) = if h < 60.0 {
            (c, x, 0.0)
        } else if h < 120.0 {
            (x, c, 0.0)
        } else if h < 180.0 {
            (0.0, c, x)
        } else if h < 240.0 {
            (0.0, x, c)
        } else if h < 300.0 {
            (x, 0.0, c)
        } else {
            (c, 0.0, x)
        };

        (
            ((r + m) * 255.0) as u8,
            ((g + m) * 255.0) as u8,
            ((b + m) * 255.0) as u8,
        )
    }
}

/// Font rendering support
pub mod font {
    use super::*;

    /// Draw a character at position
    pub fn draw_char(fb: &mut [u8], x: i32, y: i32, 
                     ch: char, color: u32, 
                     font_data: &[u8], font_width: u8, font_height: u8,
                     stride: usize, bpp: usize) {
        let glyph_idx = ch as usize;
        let glyph_bytes = ((font_width as usize * font_height as usize) + 7) / 8;
        
        for row in 0..font_height {
            let row_offset = glyph_idx * glyph_bytes + (row as usize * ((font_width as usize + 7) / 8));
            
            for col in 0..font_width {
                let byte_idx = row_offset + (col as usize / 8);
                let bit_idx = 7 - (col as usize % 8);
                
                if byte_idx < font_data.len() {
                    let bit = (font_data[byte_idx] >> bit_idx) & 1;
                    if bit != 0 {
                        fb_put_pixel(fb, 
                            (x + col as i32) as usize, 
                            (y + row as i32) as usize, 
                            color, stride, bpp);
                    }
                }
            }
        }
    }

    /// Calculate text width in pixels
    pub fn text_width(text: &str, font_width: u8, spacing: u8) -> u32 {
        (text.len() as u32 * font_width as u32) + ((text.len() - 1) as u32 * spacing as u32)
    }

    /// Calculate text height in pixels
    pub fn text_height(_text: &str, font_height: u8) -> u32 {
        font_height as u32
    }
}

/// Double buffering support
pub struct DoubleBuffer {
    pub front: Vec<u8>,
    pub back: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bpp: u32,
}

impl DoubleBuffer {
    pub fn new(width: u32, height: u32, bpp: u32) -> Self {
        let bytes_per_pixel = bpp / 8;
        let stride = ((width * bytes_per_pixel + 3) & !3u32);
        let buffer_size = (stride * height) as usize;
        
        Self {
            front: vec![0u8; buffer_size],
            back: vec![0u8; buffer_size],
            width,
            height,
            stride,
            bpp,
        }
    }

    /// Get mutable reference to back buffer
    pub fn back_buffer(&mut self) -> &mut [u8] {
        &mut self.back
    }

    /// Swap front and back buffers
    pub fn flip(&mut self) {
        core::mem::swap(&mut self.front, &mut self.back);
    }

    /// Copy dirty regions from back to front
    pub fn update_dirty(&mut self, rects: &[DirtyRect]) {
        for rect in rects {
            let x1 = rect.x as usize;
            let y1 = rect.y as usize;
            let x2 = (rect.x + rect.width) as usize;
            let y2 = (rect.y + rect.height) as usize;
            
            for y in y1..y2 {
                let src_row = y * self.stride as usize;
                let dst_row = y * self.stride as usize;
                let width = ((x2 - x1) * self.bpp as usize / 8);
                
                if src_row + width <= self.back.len() && 
                   dst_row + width <= self.front.len() {
                    self.front[dst_row..dst_row + width]
                        .copy_from_slice(&self.back[src_row..src_row + width]);
                }
            }
        }
    }
}

/// VBE PMM (Protected Mode Model) interface
pub struct VbePmm {
    pub allocate: fn(u16) -> u32,
    pub free: fn(u32) -> i32,
}

impl VbePmm {
    /// Allocate memory
    pub fn alloc(&self, size: u16) -> u32 {
        (self.allocate)(size)
    }

    /// Free memory
    pub fn dealloc(&self, ptr: u32) -> i32 {
        (self.free)(ptr)
    }
}
