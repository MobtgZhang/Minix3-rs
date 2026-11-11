//! Scanline coverage rasterizer (non-zero winding, 8-bit AA).
//!
//! For every output pixel row the outline is sampled on 4 vertical
//! sub-scanlines; per sub-scanline the winding number is evaluated at 2
//! horizontal sample positions per pixel. Combined this gives 8 samples
//! per pixel, accumulated into an 8-bit coverage mask.

use crate::outline::{OutlineBuf, GlyphTemp, MAX_PTS};
use crate::font::Font;
use crate::{fceil, ffloor};

/// Coverage buffer width (maximum glyph bitmap width).
pub const COV_W: usize = 80;
/// Coverage buffer height (maximum glyph bitmap height).
pub const COV_H: usize = 112;

const SUBY: usize = 4;
const SUBX: usize = 2;

/// Per-renderer scratch (no allocation).
pub struct RasterScratch {
    ev_x: [f32; MAX_PTS],
    ev_d: [i8; MAX_PTS],
    n_ev: usize,
    acc: [f32; COV_W],
}

impl RasterScratch {
    pub const fn new() -> Self {
        Self {
            ev_x: [0.0; MAX_PTS],
            ev_d: [0; MAX_PTS],
            n_ev: 0,
            acc: [0.0; COV_W],
        }
    }
}

/// A complete fixed-capacity rendering workspace: outline extraction,
/// flattening scratch and the coverage buffer.
pub struct Renderer {
    pub buf: OutlineBuf,
    pub tmp: GlyphTemp,
    pub scr: RasterScratch,
    pub cov: [u8; COV_W * COV_H],
}

impl Renderer {
    pub const fn new() -> Self {
        Self {
            buf: OutlineBuf::new(),
            tmp: GlyphTemp::new(),
            scr: RasterScratch::new(),
            cov: [0; COV_W * COV_H],
        }
    }

    /// Render glyph `gi` at em size `size` with the pen (baseline origin)
    /// at device position `(pen_x, pen_y)`.
    ///
    /// Returns the 8-bit coverage bitmap together with its absolute
    /// window origin `(x0, y0)` and the glyph's advance in pixels.
    /// Returns `None` when the glyph does not fit the coverage buffer or
    /// the outline could not be extracted.
    pub fn render(
        &mut self,
        font: &Font,
        gi: u16,
        size: f32,
        pen_x: f32,
        pen_y: f32,
    ) -> Option<GlyphOut<'_>> {
        let scale = size / font.units_per_em() as f32;
        let adv = font.advance_units(gi) as f32 * scale;
        let (xmn, ymn, xmx, ymx) = font.glyph_bbox(gi);

        // Device-space window of the glyph (y grows downward).
        let fx0 = pen_x + xmn * scale;
        let fx1 = pen_x + xmx * scale;
        let fy0 = pen_y - ymx * scale; // top
        let fy1 = pen_y - ymn * scale; // bottom
        let x0 = ffloor(fx0);
        let y0 = ffloor(fy0);
        let w = (fceil(fx1) - x0).max(0) as usize;
        let h = (fceil(fy1) - y0).max(0) as usize;
        if w == 0 || h == 0 {
            // No ink (e.g. space) – still report the advance.
            let a = (adv + 0.5) as u32;
            return Some(GlyphOut {
                cov: &self.cov[..0],
                w: 0,
                h: 0,
                x0,
                y0,
                advance: a,
            });
        }
        if w > COV_W || h > COV_H {
            return None;
        }

        if !crate::outline::glyph_outline(
            font,
            gi,
            size,
            pen_x,
            pen_y,
            &mut self.buf,
            &mut self.tmp,
        ) {
            return None;
        }

        for v in self.cov.iter_mut() {
            *v = 0;
        }
        raster_window(
            &self.buf,
            x0,
            y0,
            w,
            h,
            &mut self.scr,
            &mut self.cov,
            w,
        );

        let a = (adv + 0.5) as u32;
        Some(GlyphOut {
            cov: &self.cov[..w * h],
            w,
            h,
            x0,
            y0,
            advance: a,
        })
    }
}

/// Rendered glyph: coverage bitmap + placement + advance.
pub struct GlyphOut<'r> {
    /// Coverage values, `w × h` row-major.
    pub cov: &'r [u8],
    pub w: usize,
    pub h: usize,
    /// Absolute device x of the bitmap's left column.
    pub x0: i32,
    /// Absolute device y of the bitmap's top row.
    pub y0: i32,
    /// Horizontal advance in pixels.
    pub advance: u32,
}

/// Rasterize `buf` into the coverage window at `(win_x, win_y)`.
fn raster_window(
    buf: &OutlineBuf,
    win_x: i32,
    win_y: i32,
    w: usize,
    h: usize,
    scr: &mut RasterScratch,
    cov: &mut [u8],
    cov_stride: usize,
) {
    let wx = win_x as f32;
    let wy = win_y as f32;
    let inv = 1.0 / (SUBY * SUBX) as f32;

    for row in 0..h {
        for v in scr.acc.iter_mut().take(w) {
            *v = 0.0;
        }
        for sub in 0..SUBY {
            let y = wy + row as f32 + (sub as f32 + 0.5) / SUBY as f32;

            // Collect edge events (x of crossing + direction).
            scr.n_ev = 0;
            for c in 0..buf.n_contours {
                let (s, e) = buf.contours[c];
                let n = (e - s) as usize;
                if n < 2 {
                    continue;
                }
                for i in 0..n {
                    let si = s as usize;
                    let j = i + 1;
                    let jj = if j == n { si } else { si + j };
                    let x1 = buf.xs[si + i];
                    let y1 = buf.ys[si + i];
                    let x2 = buf.xs[jj];
                    let y2 = buf.ys[jj];
                    // Crossing test (top-edge-inclusive).
                    if (y1 <= y) != (y2 <= y) {
                        if scr.n_ev < MAX_PTS {
                            let t = (y - y1) / (y2 - y1);
                            scr.ev_x[scr.n_ev] = x1 + t * (x2 - x1);
                            scr.ev_d[scr.n_ev] = if y2 > y1 { 1 } else { -1 };
                            scr.n_ev += 1;
                        }
                    }
                }
            }
            if scr.n_ev == 0 {
                continue;
            }

            // Insertion sort events by x.
            let n_ev = scr.n_ev;
            for i in 1..n_ev {
                let x = scr.ev_x[i];
                let dir = scr.ev_d[i];
                let mut j = i;
                while j > 0 && scr.ev_x[j - 1] > x {
                    scr.ev_x[j] = scr.ev_x[j - 1];
                    scr.ev_d[j] = scr.ev_d[j - 1];
                    j -= 1;
                }
                scr.ev_x[j] = x;
                scr.ev_d[j] = dir;
            }

            // Sweep samples left-to-right, dropping events as we pass them.
            let mut sum: i32 = 0;
            for i in 0..n_ev {
                sum += scr.ev_d[i] as i32;
            }
            let mut j = 0usize;
            for px in 0..w {
                for sx in 0..SUBX {
                    let xs = wx + px as f32 + (sx as f32 + 0.5) / SUBX as f32;
                    while j < n_ev && scr.ev_x[j] <= xs {
                        sum -= scr.ev_d[j] as i32;
                        j += 1;
                    }
                    if sum != 0 {
                        scr.acc[px] += inv;
                    }
                }
            }
        }
        // Quantize the accumulated coverage.
        for px in 0..w {
            let v = scr.acc[px] * 255.0 + 0.5;
            let v = if v < 0.0 {
                0u32
            } else if v > 255.0 {
                255
            } else {
                v as u32
            };
            cov[row * cov_stride + px] = v as u8;
        }
    }
}
