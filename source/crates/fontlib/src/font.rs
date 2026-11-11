//! sfnt / TrueType font file parsing.
//!
//! Supports plain single-font sfnt files (`0x00010000` / `'true'`).
//! TTC collections are rejected. All tables needed for outline
//! rendering are located and their key fields cached at parse time.

use core::ops::Range;

use crate::{be16, be32, bei16};

/// A parsed TrueType font borrowing the underlying file bytes.
pub struct Font<'a> {
    data: &'a [u8],
    hmtx: usize,
    cmap_fmt: u16,
    cmap_sub: usize,
    loca: usize,
    glyf: usize,
    upem: u16,
    num_glyphs: u16,
    loca_long: bool,
    num_hmetrics: u16,
    ascender: i16,
    descender: i16,
    line_gap: i16,
}

impl<'a> Font<'a> {
    /// Parse a font file. Returns `None` for unsupported/malformed data.
    pub fn from_bytes(data: &'a [u8]) -> Option<Self> {
        if data.len() < 12 {
            return None;
        }
        let sfnt = be32(data, 0);
        if sfnt != 0x0001_0000 && sfnt != 0x7472_7565 {
            return None; // not a plain TrueType font (ttcf/OTTO unsupported)
        }
        let num_tables = be16(data, 4) as usize;
        let find = |tag: &[u8; 4]| -> Option<usize> {
            for i in 0..num_tables {
                let rec = 12 + i * 16;
                if rec + 16 > data.len() {
                    return None;
                }
                if &data[rec..rec + 4] == tag {
                    let off = be32(data, rec + 8) as usize;
                    let len = be32(data, rec + 12) as usize;
                    if off + len <= data.len() {
                        return Some(off);
                    }
                    return None;
                }
            }
            None
        };
        let head = find(b"head")?;
        let hhea = find(b"hhea")?;
        let maxp = find(b"maxp")?;
        let hmtx = find(b"hmtx")?;
        let cmap = find(b"cmap")?;
        let loca = find(b"loca")?;
        let glyf = find(b"glyf")?;
        if head + 54 > data.len() || hhea + 36 > data.len() || maxp + 6 > data.len() {
            return None;
        }

        let upem = be16(data, head + 18);
        if upem == 0 {
            return None;
        }
        let loca_long = be16(data, head + 50) != 0;
        let num_glyphs = be16(data, maxp + 4);
        let ascender = bei16(data, hhea + 4);
        let descender = bei16(data, hhea + 6);
        let line_gap = bei16(data, hhea + 8);
        let num_hmetrics = be16(data, hhea + 34);

        let (cmap_fmt, cmap_sub) = Self::pick_cmap(data, cmap)?;

        Some(Self {
            data,
            hmtx,
            cmap_fmt,
            cmap_sub,
            loca,
            glyf,
            upem,
            num_glyphs,
            loca_long,
            num_hmetrics,
            ascender,
            descender,
            line_gap,
        })
    }

    /// Choose the best Unicode cmap subtable: (3,10)/(0,4) > (3,1)/(0,*) > any.
    fn pick_cmap(data: &'a [u8], cmap: usize) -> Option<(u16, usize)> {
        if cmap + 4 > data.len() {
            return None;
        }
        let n = be16(data, cmap + 2) as usize;
        let mut best: (i32, u16, usize) = (0, 0, 0);
        for i in 0..n {
            let rec = cmap + 4 + i * 8;
            if rec + 8 > data.len() {
                break;
            }
            let plat = be16(data, rec) as i32;
            let enc = be16(data, rec + 2) as i32;
            let off = cmap + be32(data, rec + 4) as usize;
            if off + 2 > data.len() {
                continue;
            }
            let fmt = be16(data, off);
            let score = match (plat, enc) {
                (3, 10) => 5,
                (0, 4) => 4,
                (3, 1) => 3,
                (0, _) => 2,
                _ => 1,
            };
            // Prefer larger score; among equals prefer larger format (12 > 4 > 6 > 0).
            let fmt_score = match fmt {
                12 => 4,
                4 => 3,
                6 => 2,
                0 => 1,
                _ => 0,
            };
            let total = score * 10 + fmt_score;
            if total > best.0 {
                best = (total, fmt, off);
            }
        }
        if best.0 == 0 {
            return None;
        }
        Some((best.1, best.2))
    }

    pub fn units_per_em(&self) -> u16 {
        self.upem
    }

    /// hhea ascender (positive, font units).
    pub fn ascender(&self) -> i16 {
        self.ascender
    }

    /// hhea descender (negative, font units).
    pub fn descender(&self) -> i16 {
        self.descender
    }

    pub fn line_gap(&self) -> i16 {
        self.line_gap
    }

    pub fn num_glyphs(&self) -> u16 {
        self.num_glyphs
    }

    /// Map a Unicode scalar to a glyph id (0 when unmapped).
    pub fn glyph_index(&self, ch: char) -> Option<u16> {
        let c = ch as u32;
        match self.cmap_fmt {
            4 => self.cmap4_lookup(c),
            12 => self.cmap12_lookup(c),
            6 => self.cmap6_lookup(c),
            0 => self.cmap0_lookup(c),
            _ => None,
        }
    }

    fn cmap4_lookup(&self, c: u32) -> Option<u16> {
        if c > 0xFFFF {
            return None;
        }
        let d = self.data;
        let base = self.cmap_sub;
        if base + 14 > d.len() {
            return None;
        }
        let seg_x2 = be16(d, base + 6) as usize;
        let seg = seg_x2 / 2;
        if seg == 0 {
            return None;
        }
        let ends = base + 14;
        // reservedPad (u16) separates endCode from startCode.
        let starts = ends + seg_x2 + 2;
        let deltas = starts + seg_x2;
        let ranges = deltas + seg_x2;
        if ranges + seg_x2 > d.len() {
            return None;
        }
        for s in 0..seg {
            let end = be16(d, ends + 2 * s);
            if c > end as u32 {
                continue;
            }
            let start = be16(d, starts + 2 * s) as u32;
            if c < start {
                return None;
            }
            let delta = bei16(d, deltas + 2 * s) as i32;
            let range_off = be16(d, ranges + 2 * s) as usize;
            let g = if range_off == 0 {
                ((c as i32 + delta) as u32 & 0xFFFF) as u16
            } else {
                let addr = ranges + 2 * s + range_off + 2 * (c - start) as usize;
                if addr + 2 > d.len() {
                    return None;
                }
                let val = be16(d, addr);
                if val == 0 {
                    0
                } else {
                    ((val as i32 + delta) as u32 & 0xFFFF) as u16
                }
            };
            if g == 0 {
                return None;
            }
            return Some(g);
        }
        None
    }

    fn cmap12_lookup(&self, c: u32) -> Option<u16> {
        let d = self.data;
        let base = self.cmap_sub;
        if base + 16 > d.len() {
            return None;
        }
        let n = be32(d, base + 12) as usize;
        // Binary search over the groups.
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let g = base + 16 + mid * 12;
            if g + 12 > d.len() {
                return None;
            }
            let s = be32(d, g);
            let e = be32(d, g + 4);
            if c < s {
                hi = mid;
            } else if c > e {
                lo = mid + 1;
            } else {
                let gid = be32(d, g + 8);
                if gid == 0 {
                    return None;
                }
                return Some(gid as u16);
            }
        }
        None
    }

    fn cmap6_lookup(&self, c: u32) -> Option<u16> {
        if c > 0xFFFF {
            return None;
        }
        let d = self.data;
        let base = self.cmap_sub;
        if base + 8 > d.len() {
            return None;
        }
        let first = be16(d, base + 6) as u32;
        let count = be16(d, base + 8) as u32;
        if c < first || c >= first + count {
            return None;
        }
        let addr = base + 10 + 2 * (c - first) as usize;
        if addr + 2 > d.len() {
            return None;
        }
        let g = be16(d, addr);
        if g == 0 {
            None
        } else {
            Some(g)
        }
    }

    fn cmap0_lookup(&self, c: u32) -> Option<u16> {
        if c > 0xFF {
            return None;
        }
        let addr = self.cmap_sub + 6 + c as usize;
        if addr >= self.data.len() {
            return None;
        }
        let g = self.data[addr] as u16;
        if g == 0 {
            None
        } else {
            Some(g)
        }
    }

    /// Horizontal advance of a glyph, in font units.
    pub fn advance_units(&self, gi: u16) -> u16 {
        if self.num_hmetrics == 0 {
            return 0;
        }
        let idx = if gi >= self.num_hmetrics {
            self.num_hmetrics - 1
        } else {
            gi
        };
        let addr = self.hmtx + 4 * idx as usize;
        if addr + 2 > self.data.len() {
            return 0;
        }
        be16(self.data, addr)
    }

    /// The `glyf` byte range of a glyph (empty range for empty glyphs).
    pub fn glyph_data(&self, gi: u16) -> Range<usize> {
        let idx = (gi as usize).min(self.num_glyphs as usize);
        let (a, b) = if self.loca_long {
            (
                be32(self.data, self.loca + 4 * idx) as usize,
                be32(self.data, self.loca + 4 * idx + 4) as usize,
            )
        } else {
            (
                be16(self.data, self.loca + 2 * idx) as usize * 2,
                be16(self.data, self.loca + 2 * idx + 2) as usize * 2,
            )
        };
        if a >= b {
            return Range { start: 0, end: 0 };
        }
        let s = self.glyf + a;
        let e = self.glyf + b;
        if e > self.data.len() {
            return Range { start: 0, end: 0 };
        }
        Range { start: s, end: e }
    }

    /// Glyph bounding box in font units from the `glyf` header.
    /// `(x_min, y_min, x_max, y_max)`, all zeros for empty glyphs.
    pub fn glyph_bbox(&self, gi: u16) -> (f32, f32, f32, f32) {
        let r = self.glyph_data(gi);
        if r.len() < 10 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let d = self.data;
        (
            bei16(d, r.start + 2) as f32,
            bei16(d, r.start + 4) as f32,
            bei16(d, r.start + 6) as f32,
            bei16(d, r.start + 8) as f32,
        )
    }

    pub(crate) fn data(&self) -> &'a [u8] {
        self.data
    }
}
