//! Glyph outline extraction and Bézier flattening.
//!
//! Extracts device-space polyline contours from `glyf` outlines
//! (simple glyphs and composites with affine component transforms) into
//! the fixed-capacity [`OutlineBuf`]. Quadratic Bézier segments are
//! flattened adaptively (de Casteljau subdivision with a squared-distance
//! flatness test, so no square roots are needed).

use crate::font::Font;
use crate::{be16, bei16};

/// Maximum number of flattened points (device space) per glyph.
pub const MAX_PTS: usize = 2048;
/// Maximum number of contours per glyph.
pub const MAX_CONTOURS: usize = 128;
/// Maximum raw points in a single simple glyph.
const MAX_RAW_PTS: usize = 512;

/// Accumulates flattened device-space contours.
///
/// Contours are stored as `(start, end)` ranges into the shared point
/// arrays; the rasterizer closes each range implicitly (last point →
/// first point).
pub struct OutlineBuf {
    pub xs: [f32; MAX_PTS],
    pub ys: [f32; MAX_PTS],
    pub n: usize,
    /// `(start, end)` per contour; `end` is exclusive.
    pub contours: [(u16, u16); MAX_CONTOURS],
    pub n_contours: usize,
    /// Set when a glyph did not fit; the glyph is then skipped.
    pub overflow: bool,
}

impl OutlineBuf {
    pub const fn new() -> Self {
        Self {
            xs: [0.0; MAX_PTS],
            ys: [0.0; MAX_PTS],
            n: 0,
            contours: [(0, 0); MAX_CONTOURS],
            n_contours: 0,
            overflow: false,
        }
    }

    pub fn reset(&mut self) {
        self.n = 0;
        self.n_contours = 0;
        self.overflow = false;
    }

    fn begin_contour(&mut self) {
        if self.n_contours < MAX_CONTOURS {
            self.contours[self.n_contours] = (self.n as u16, self.n as u16);
        }
        self.n_contours += 1;
    }

    fn end_contour(&mut self) {
        if self.n_contours > 0 && self.n_contours <= MAX_CONTOURS {
            let (s, _) = self.contours[self.n_contours - 1];
            self.contours[self.n_contours - 1] = (s, self.n as u16);
        }
    }

    fn push(&mut self, x: f32, y: f32) {
        if self.n < MAX_PTS {
            self.xs[self.n] = x;
            self.ys[self.n] = y;
            self.n += 1;
        } else {
            self.overflow = true;
        }
    }
}

/// Affine transform in font units: `x' = a·x + c·y + e; y' = b·x + d·y + f`.
#[derive(Clone, Copy)]
pub struct Xform {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Xform {
    pub const IDENTITY: Xform = Xform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    #[inline]
    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// Compose `self ∘ child` (child applied first).
    fn compose(&self, ch: &Xform) -> Xform {
        Xform {
            a: self.a * ch.a + self.c * ch.b,
            b: self.b * ch.a + self.d * ch.b,
            c: self.a * ch.c + self.c * ch.d,
            d: self.b * ch.c + self.d * ch.d,
            e: self.a * ch.e + self.c * ch.f + self.e,
            f: self.b * ch.e + self.d * ch.f + self.f,
        }
    }
}

/// Per-glyph scratch space (reused across glyphs; never retained).
pub struct GlyphTemp {
    /// Raw simple-glyph points (device space).
    px: [f32; MAX_RAW_PTS],
    py: [f32; MAX_RAW_PTS],
    on: [bool; MAX_RAW_PTS],
    /// Number of raw points decoded (valid after `decode_points`).
    np: usize,
    /// Expanded contour (implied midpoints inserted).
    qx: [f32; 2 * MAX_RAW_PTS],
    qy: [f32; 2 * MAX_RAW_PTS],
    qon: [bool; 2 * MAX_RAW_PTS],
    nq: usize,
    /// Pending off-curve chain before the next anchor.
    pend_x: [f32; MAX_RAW_PTS],
    pend_y: [f32; MAX_RAW_PTS],
    n_pend: usize,
}

impl GlyphTemp {
    pub const fn new() -> Self {
        Self {
            px: [0.0; MAX_RAW_PTS],
            py: [0.0; MAX_RAW_PTS],
            on: [false; MAX_RAW_PTS],
            np: 0,
            qx: [0.0; 2 * MAX_RAW_PTS],
            qy: [0.0; 2 * MAX_RAW_PTS],
            qon: [false; 2 * MAX_RAW_PTS],
            nq: 0,
            pend_x: [0.0; MAX_RAW_PTS],
            pend_y: [0.0; MAX_RAW_PTS],
            n_pend: 0,
        }
    }
}

/// Flattening tolerance (device pixels) — squared.
const TOL2: f32 = 0.09; // 0.3 px

/// Extract the outline of glyph `gi` into `buf` in device space, with the
/// glyph origin (baseline start) at `(origin_x, origin_y)` and
/// `size` = em size in pixels. Returns false when the glyph cannot be
/// represented (overflow).
pub fn glyph_outline(
    font: &Font,
    gi: u16,
    size: f32,
    origin_x: f32,
    origin_y: f32,
    buf: &mut OutlineBuf,
    tmp: &mut GlyphTemp,
) -> bool {
    let scale = size / font.units_per_em() as f32;
    // Font space is y-up; device space is y-down — flip here.
    let xf = Xform {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: -scale,
        e: origin_x,
        f: origin_y,
    };
    buf.reset();
    outline_xf(font, gi, &xf, buf, tmp, 0)
}

/// Recursive outline extraction with a full affine font-unit transform.
fn outline_xf(
    font: &Font,
    gi: u16,
    xf: &Xform,
    buf: &mut OutlineBuf,
    tmp: &mut GlyphTemp,
    depth: u8,
) -> bool {
    if depth > 4 || gi >= font.num_glyphs() {
        return true; // treat as empty
    }
    let range = font.glyph_data(gi);
    if range.is_empty() {
        return true; // empty glyph (e.g. space)
    }
    let d = font.data();
    let base = range.start;
    if base + 10 > d.len() {
        return false;
    }
    let nc = bei16(d, base);
    if nc >= 0 {
        simple_glyph(d, base, range.end, nc as usize, xf, buf, tmp)
    } else {
        composite_glyph(font, base, range.end, xf, buf, tmp, depth)
    }
}

/// Decode a simple glyph's points, transformed to device space by `xf`.
/// Returns the number of contours.
fn decode_points(
    d: &[u8],
    base: usize,
    end: usize,
    nc: usize,
    xf: &Xform,
    tmp: &mut GlyphTemp,
) -> Option<usize> {
    if nc == 0 || base + 10 + 2 * nc + 2 > end {
        return None;
    }
    // endPtsOfContours: last entry gives the total point count.
    let np = be16(d, base + 10 + 2 * (nc - 1)) as usize + 1;
    if np > MAX_RAW_PTS {
        return None;
    }
    let instr_len = be16(d, base + 10 + 2 * nc) as usize;
    let mut p = base + 10 + 2 * nc + 2 + instr_len;
    if p > end {
        return None;
    }

    // Flags (with repeats).
    let mut flags = [0u8; MAX_RAW_PTS];
    let mut i = 0usize;
    while i < np {
        if p >= end {
            return None;
        }
        let f = d[p];
        p += 1;
        flags[i] = f;
        i += 1;
        if f & 0x08 != 0 {
            // REPEAT: the same flag byte repeats `rep` more times.
            if p >= end {
                return None;
            }
            let rep = d[p] as usize;
            p += 1;
            for _ in 0..rep {
                if i < np {
                    flags[i] = f;
                    i += 1;
                }
            }
        }
    }

    // X coordinates (delta coded).
    let mut x = 0i32;
    for fi in flags.iter().take(np) {
        let dx: i32 = if fi & 0x02 != 0 {
            // X_SHORT (positive unless X_SAME is clear).
            if p >= end {
                return None;
            }
            let v = d[p] as i32;
            p += 1;
            if fi & 0x10 != 0 {
                v
            } else {
                -v
            }
        } else if fi & 0x10 == 0 {
            // 16-bit delta
            if p + 2 > end {
                return None;
            }
            let v = i32::from(i16::from_be_bytes([d[p], d[p + 1]]));
            p += 2;
            v
        } else {
            0 // X_SAME
        };
        x = x.wrapping_add(dx);
        let (xx, _) = xf.apply(x as f32, 0.0);
        tmp.px[tmp.np] = xx;
        tmp.np += 1;
    }
    // Y coordinates.
    let mut y = 0i32;
    for (i, fi) in flags.iter().take(np).enumerate() {
        let dy: i32 = if fi & 0x04 != 0 {
            if p >= end {
                return None;
            }
            let v = d[p] as i32;
            p += 1;
            if fi & 0x20 != 0 {
                v
            } else {
                -v
            }
        } else if fi & 0x20 == 0 {
            if p + 2 > end {
                return None;
            }
            let v = i32::from(i16::from_be_bytes([d[p], d[p + 1]]));
            p += 2;
            v
        } else {
            0
        };
        y = y.wrapping_add(dy);
        let (_, yy) = xf.apply(0.0, y as f32);
        tmp.py[i] = yy;
        tmp.on[i] = fi & 0x01 != 0;
    }
    Some(nc)
}

/// Build the flattened contours of a simple glyph into `buf`.
fn simple_glyph(
    d: &[u8],
    base: usize,
    end: usize,
    nc: usize,
    xf: &Xform,
    buf: &mut OutlineBuf,
    tmp: &mut GlyphTemp,
) -> bool {
    tmp.np = 0;
    let ncont = match decode_points(d, base, end, nc, xf, tmp) {
        Some(n) => n,
        None => return false,
    };
    let mut prev_end = 0usize;
    for c in 0..ncont {
        let e = be16(d, base + 10 + 2 * c) as usize; // inclusive index
        if e >= tmp.np || e < prev_end {
            return false;
        }
        emit_contour(prev_end, e, buf, tmp);
        prev_end = e + 1;
        if buf.overflow {
            return false;
        }
    }
    true
}

/// Expand a contour (raw indices `s..=e`) with implied midpoints and
/// flatten its quadratic segments into `buf`.
fn emit_contour(s: usize, e: usize, buf: &mut OutlineBuf, tmp: &mut GlyphTemp) {
    let n = e - s + 1;
    if n < 2 {
        return; // degenerate
    }

    // Expand: insert implied on-curve midpoints between consecutive
    // off-curve points (with wrap-around).
    tmp.nq = 0;
    for i in 0..n {
        let idx = s + i;
        let (x, y, on) = (tmp.px[idx], tmp.py[idx], tmp.on[idx]);
        if tmp.nq < tmp.qx.len() {
            tmp.qx[tmp.nq] = x;
            tmp.qy[tmp.nq] = y;
            tmp.qon[tmp.nq] = on;
            tmp.nq += 1;
        }
        let nxt = s + (i + 1) % n;
        if !on && !tmp.on[nxt] {
            if tmp.nq < tmp.qx.len() {
                tmp.qx[tmp.nq] = (x + tmp.px[nxt]) * 0.5;
                tmp.qy[tmp.nq] = (y + tmp.py[nxt]) * 0.5;
                tmp.qon[tmp.nq] = true;
                tmp.nq += 1;
            }
        }
    }
    let m = tmp.nq;

    // Rotation offset so iteration starts at an on-curve anchor.
    let mut rot = None;
    for i in 0..m {
        if tmp.qon[i] {
            rot = Some(i);
            break;
        }
    }

    match rot {
        Some(r) => {
            let sx = tmp.qx[r];
            let sy = tmp.qy[r];
            buf.begin_contour();
            buf.push(sx, sy);
            let mut curx = sx;
            let mut cury = sy;
            tmp.n_pend = 0;
            for i in 1..m {
                let idx = (r + i) % m;
                let x = tmp.qx[idx];
                let y = tmp.qy[idx];
                if tmp.qon[idx] {
                    if tmp.n_pend == 0 {
                        buf.push(x, y); // straight line
                    } else {
                        // Flush the off-curve chain ending at this anchor.
                        let (_, _) = flush_chain(curx, cury, x, y, buf, tmp);
                    }
                    curx = x;
                    cury = y;
                } else {
                    if tmp.n_pend < tmp.pend_x.len() {
                        tmp.pend_x[tmp.n_pend] = x;
                        tmp.pend_y[tmp.n_pend] = y;
                        tmp.n_pend += 1;
                    }
                }
                if buf.overflow {
                    buf.end_contour();
                    return;
                }
            }
            // Close the contour back to the starting anchor.
            if tmp.n_pend > 0 {
                let (_, _) = flush_chain(curx, cury, sx, sy, buf, tmp);
            }
            buf.end_contour();
        }
        None => {            // All points off-curve: anchors are the implied midpoints.
            let mut curx = (tmp.qx[m - 1] + tmp.qx[0]) * 0.5;
            let mut cury = (tmp.qy[m - 1] + tmp.qy[0]) * 0.5;
            buf.begin_contour();
            buf.push(curx, cury);
            for i in 0..m {
                let nm = (i + 1) % m;
                let nx = (tmp.qx[i] + tmp.qx[nm]) * 0.5;
                let ny = (tmp.qy[i] + tmp.qy[nm]) * 0.5;
                add_quad(buf, curx, cury, tmp.qx[i], tmp.qy[i], nx, ny, 0);
                curx = nx;
                cury = ny;
                if buf.overflow {
                    buf.end_contour();
                    return;
                }
            }
            buf.end_contour();
        }
    }
}

/// Emit quads through the pending off-curve chain, ending at anchor
/// `(ax, ay)`. Returns the new pen position (= anchor).
fn flush_chain(
    curx: f32,
    cury: f32,
    ax: f32,
    ay: f32,
    buf: &mut OutlineBuf,
    tmp: &mut GlyphTemp,
) -> (f32, f32) {
    let k = tmp.n_pend;
    let mut px = curx;
    let mut py = cury;
    for j in 0..k {
        let cpx = tmp.pend_x[j];
        let cpy = tmp.pend_y[j];
        let (ex, ey) = if j + 1 < k {
            (
                (cpx + tmp.pend_x[j + 1]) * 0.5,
                (cpy + tmp.pend_y[j + 1]) * 0.5,
            )
        } else {
            (ax, ay)
        };
        add_quad(buf, px, py, cpx, cpy, ex, ey, 0);
        px = ex;
        py = ey;
    }
    tmp.n_pend = 0;
    (ax, ay)
}

/// Flatten quadratic `(p0, ctrl, p1)` and append `p1` (and intermediates).
fn add_quad(buf: &mut OutlineBuf, p0x: f32, p0y: f32, cx: f32, cy: f32, p1x: f32, p1y: f32, depth: u8) {
    // Flatness: squared distance of the control point from the chord midpoint.
    let mx = (p0x + p1x) * 0.5;
    let my = (p0y + p1y) * 0.5;
    let dx = cx - mx;
    let dy = cy - my;
    if depth >= 8 || dx * dx + dy * dy <= TOL2 {
        buf.push(p1x, p1y);
        return;
    }
    // de Casteljau at t = 0.5.
    let ax = (p0x + cx) * 0.5;
    let ay = (p0y + cy) * 0.5;
    let bx = (cx + p1x) * 0.5;
    let by = (cy + p1y) * 0.5;
    let rx = (ax + bx) * 0.5;
    let ry = (ay + by) * 0.5;
    add_quad(buf, p0x, p0y, ax, ay, rx, ry, depth + 1);
    add_quad(buf, rx, ry, bx, by, p1x, p1y, depth + 1);
}

/// Composite glyph: recurse into each component with a composed transform.
fn composite_glyph(
    font: &Font,
    base: usize,
    end: usize,
    xf: &Xform,
    buf: &mut OutlineBuf,
    tmp: &mut GlyphTemp,
    depth: u8,
) -> bool {
    let d = font.data();
    let mut p = base + 10;
    loop {
        if p + 4 > end {
            return false;
        }
        let flags = be16(d, p);
        let cgi = be16(d, p + 2);
        p += 4;
        // Component args.
        let words = flags & 0x0001 != 0;
        let xy_values = flags & 0x0002 != 0;
        let mut dx = 0i32;
        let mut dy = 0i32;
        if words {
            if p + 4 > end {
                return false;
            }
            let a1 = bei16(d, p) as i32;
            let a2 = bei16(d, p + 2) as i32;
            p += 4;
            if xy_values {
                dx = a1;
                dy = a2;
            }
        } else {
            if p + 2 > end {
                return false;
            }
            let a1 = d[p] as i8 as i32;
            let a2 = d[p + 1] as i8 as i32;
            p += 2;
            if xy_values {
                dx = a1;
                dy = a2;
            }
        }

        let mut sub = Xform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: dx as f32,
            f: dy as f32,
        };
        if flags & 0x0008 != 0 {
            // WE_HAVE_A_SCALE (f2.14)
            if p + 2 > end {
                return false;
            }
            let s = f2_14(be16(d, p));
            p += 2;
            sub.a = s;
            sub.d = s;
        } else if flags & 0x0040 != 0 {
            // WE_HAVE_AN_X_AND_Y_SCALE
            if p + 4 > end {
                return false;
            }
            sub.a = f2_14(be16(d, p));
            sub.d = f2_14(be16(d, p + 2));
            p += 4;
        } else if flags & 0x0080 != 0 {
            // WE_HAVE_A_TWO_BY_TWO: xscale, scale01, scale10, yscale
            if p + 8 > end {
                return false;
            }
            sub.a = f2_14(be16(d, p));
            sub.b = f2_14(be16(d, p + 2));
            sub.c = f2_14(be16(d, p + 4));
            sub.d = f2_14(be16(d, p + 6));
            p += 8;
        }
        // (Point-matched args are approximated as pure offsets.)

        let total = xf.compose(&sub);
        outline_xf(font, cgi, &total, buf, tmp, depth + 1);
        if buf.overflow {
            return false;
        }
        if flags & 0x0020 == 0 {
            // no MORE_COMPONENTS
            break;
        }
    }
    true
}

#[inline]
fn f2_14(v: u16) -> f32 {
    (v as i32 as f32) / 16384.0
}
