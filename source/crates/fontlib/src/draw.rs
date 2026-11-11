//! Display layer: coverage blitting, cell metrics and text layout.
//!
//! Targets are BGRX 32-bit framebuffers (memory byte order B, G, R, X,
//! i.e. little-endian u32 = 0x00RRGGBB) — the layout produced by the
//! UEFI GOP, the kernel's BootInfo framebuffer and the virtio-gpu
//! shadow framebuffer.

use crate::font::Font;
use crate::raster::Renderer;

/// Blend `fg` over an existing BGRX pixel with 8-bit alpha `a`.
#[inline]
pub fn blend_over(cur: u32, fg: u32, a: u32) -> u32 {
    if a >= 255 {
        return fg;
    }
    if a == 0 {
        return cur;
    }
    let inv = 255 - a;
    let blend = |f: u32, c: u32| (c * inv + f * a + 127) / 255;
    let r = blend((fg >> 16) & 0xFF, (cur >> 16) & 0xFF);
    let g = blend((fg >> 8) & 0xFF, (cur >> 8) & 0xFF);
    let b = blend(fg & 0xFF, cur & 0xFF);
    (r << 16) | (g << 8) | b
}

/// Blend `fg` over a solid `bg` color with 8-bit alpha `a`.
#[inline]
pub fn blend_solid(bg: u32, fg: u32, a: u32) -> u32 {
    blend_over(bg, fg, a)
}
/// Blit a coverage bitmap onto a BGRX framebuffer, blending `fg` over
/// `bg` (the caller's cleared background) with the glyph's coverage.
///
/// `dst` is a byte slice of the whole framebuffer (`dst_stride` bytes per
/// scanline, `dst_w × dst_h` pixels); clipping is applied.
pub fn blit_coverage(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: usize,
    dst_h: usize,
    x: i32,
    y: i32,
    cov: &[u8],
    w: usize,
    h: usize,
    fg: u32,
    bg: u32,
) {
    for row in 0..h {
        let dy = y + row as i32;
        if dy < 0 || dy >= dst_h as i32 {
            continue;
        }
        let line = dy as usize * dst_stride;
        for col in 0..w {
            let dx = x + col as i32;
            if dx < 0 || dx >= dst_w as i32 {
                continue;
            }
            let a = cov[row * w + col] as u32;
            let off = line + dx as usize * 4;
            let px = if a == 0 {
                bg
            } else if a >= 255 {
                fg
            } else {
                blend_solid(bg, fg, a)
            };
            dst[off..off + 4].copy_from_slice(&px.to_le_bytes());
        }
    }
}

/// Blit a coverage bitmap blending `fg` over the framebuffer's *current*
/// contents (for rendering text over arbitrary backgrounds, e.g. the
/// boot menu).
pub fn blit_over(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: usize,
    dst_h: usize,
    x: i32,
    y: i32,
    cov: &[u8],
    w: usize,
    h: usize,
    fg: u32,
) {
    for row in 0..h {
        let dy = y + row as i32;
        if dy < 0 || dy >= dst_h as i32 {
            continue;
        }
        let line = dy as usize * dst_stride;
        for col in 0..w {
            let dx = x + col as i32;
            if dx < 0 || dx >= dst_w as i32 {
                continue;
            }
            let a = cov[row * w + col] as u32;
            if a == 0 {
                continue;
            }
            let off = line + dx as usize * 4;
            let cur = u32::from_le_bytes([dst[off], dst[off + 1], dst[off + 2], dst[off + 3]]);
            let px = blend_over(cur, fg, a);
            dst[off..off + 4].copy_from_slice(&px.to_le_bytes());
        }
    }
}

/// Monospace cell metrics for a font at a given em size.
#[derive(Copy, Clone, Debug)]
pub struct Cell {
    /// Cell width in pixels (advance of the space glyph, rounded up).
    pub w: u32,
    /// Cell height (line height) in pixels.
    pub h: u32,
    /// Baseline offset from the cell's top edge, in pixels.
    pub baseline: u32,
}

/// Compute cell metrics. The line height is capped at 1.3 em (CJK fonts
/// often report very generous hhea metrics); when capped the baseline is
/// scaled proportionally so glyphs stay vertically centered.
pub fn cell_metrics(font: &Font, size: f32) -> Cell {
    let scale = size / font.units_per_em() as f32;
    let sp = font.glyph_index(' ').unwrap_or(0);
    let adv = font.advance_units(sp) as f32 * scale;
    let asc = font.ascender() as f32 * scale;
    let desc = font.descender() as f32 * scale; // negative
    let w = (adv + 0.9999) as u32;

    let natural = asc - desc; // positive line height in px
    let cap = size * 1.3;
    let (h, base) = if natural > cap && natural > 0.0 {
        let k = cap / natural;
        (cap, asc * k)
    } else {
        (natural, asc)
    };
    let h = (h + 0.9999) as u32;
    let baseline = (base + 0.9999) as u32;
    Cell { w, h, baseline }
}

/// Draw a proportional text run with the pen origin at `(x, y_baseline)`
/// (device coordinates). Unmapped characters advance by the space width.
/// Returns the pen x after the last character.
pub fn draw_text(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: usize,
    dst_h: usize,
    font: &Font,
    size: f32,
    mut x: f32,
    y_baseline: f32,
    s: &str,
    fg: u32,
    bg: u32,
    ren: &mut Renderer,
) -> f32 {
    let scale = size / font.units_per_em() as f32;
    let sp = font.glyph_index(' ').unwrap_or(0);
    let space_adv = font.advance_units(sp) as f32 * scale;

    for ch in s.chars() {
        if ch == ' ' {
            x += space_adv;
            continue;
        }
        match font.glyph_index(ch) {
            Some(gi) => {
                if let Some(g) = ren.render(font, gi, size, x, y_baseline) {
                    blit_coverage(
                        dst,
                        dst_stride,
                        dst_w,
                        dst_h,
                        g.x0,
                        g.y0,
                        g.cov,
                        g.w,
                        g.h,
                        fg,
                        bg,
                    );
                    x += g.advance as f32;
                } else {
                    x += space_adv;
                }
            }
            None => x += space_adv,
        }
    }
    x
}

/// Draw a proportional text run blending `fg` over the framebuffer's
/// *current* contents (text over arbitrary backgrounds). The pen origin
/// is `(x, y_baseline)` in device coordinates. Returns the pen x after
/// the last character.
pub fn draw_text_over(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: usize,
    dst_h: usize,
    font: &Font,
    size: f32,
    mut x: f32,
    y_baseline: f32,
    s: &str,
    fg: u32,
    ren: &mut Renderer,
) -> f32 {
    let scale = size / font.units_per_em() as f32;
    let sp = font.glyph_index(' ').unwrap_or(0);
    let space_adv = font.advance_units(sp) as f32 * scale;

    for ch in s.chars() {
        if ch == ' ' {
            x += space_adv;
            continue;
        }
        match font.glyph_index(ch) {
            Some(gi) => {
                if let Some(g) = ren.render(font, gi, size, x, y_baseline) {
                    blit_over(
                        dst,
                        dst_stride,
                        dst_w,
                        dst_h,
                        g.x0,
                        g.y0,
                        g.cov,
                        g.w,
                        g.h,
                        fg,
                    );
                    x += g.advance as f32;
                } else {
                    x += space_adv;
                }
            }
            None => x += space_adv,
        }
    }
    x
}

/// Measure the width of a proportional text run in pixels.
pub fn measure_text(font: &Font, size: f32, s: &str) -> f32 {
    let scale = size / font.units_per_em() as f32;
    let sp = font.glyph_index(' ').unwrap_or(0);
    let space_adv = font.advance_units(sp) as f32 * scale;
    let mut w = 0.0f32;
    for ch in s.chars() {
        match font.glyph_index(ch) {
            Some(gi) => {
                let a = font.advance_units(gi) as f32 * scale;
                w += if a > 0.0 { a } else { space_adv };
            }
            None => w += space_adv,
        }
    }
    w
}
