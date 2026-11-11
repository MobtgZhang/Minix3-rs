//! Text decoding and multi-script drawing on top of the rasterizer.
//!
//! The system receives text in several encodings:
//!
//! * **UTF-8** — the native encoding of the tty protocol and the kernel
//!   console. [`Utf8Decoder`] is an incremental, zero-allocation decoder
//!   for streaming byte-at-a-time input.
//! * **UTF-16** — the encoding of the UEFI world and of various firmware
//!   structures. [`Utf16Chars`] decodes LE or BE byte sequences,
//!   combining surrogate pairs (unpaired surrogates become `U+FFFD`).
//! * **UTF-32 / Unicode scalar values** — the internal currency of the
//!   library: every glyph lookup takes a `char` (a Unicode scalar).
//!
//! The CJK coverage of the built-in fonts is the full GB2312 hanzi set
//! (levels 1+2) plus CJK punctuation, so all of GB2312 can be rendered
//! after either encoding step.

use crate::raster::{GlyphOut, Renderer};
use crate::font::Font;

/// Replacement character for invalid input.
const REPLACEMENT: char = '\u{FFFD}';

/// Incremental UTF-8 decoder (state machine, no allocation).
///
/// Feed bytes as they arrive from a serial/console stream; `feed`
/// returns a `char` whenever a sequence completes. Invalid or truncated
/// sequences yield `U+FFFD` and resynchronize immediately.
#[derive(Default)]
pub struct Utf8Decoder {
    /// Bytes still expected to complete the current sequence.
    remain: u8,
    /// Accumulated code point so far.
    cp: u32,
    /// Minimum value of the code point (overlong protection).
    min: u32,
}

impl Utf8Decoder {
    pub const fn new() -> Self {
        Self {
            remain: 0,
            cp: 0,
            min: 0,
        }
    }

    /// Reset to the initial state.
    pub fn reset(&mut self) {
        self.remain = 0;
        self.cp = 0;
        self.min = 0;
    }

    /// True while a multi-byte sequence is in progress.
    pub fn in_progress(&self) -> bool {
        self.remain != 0
    }

    /// Feed one byte. Returns the decoded character when a sequence
    /// completes (or an ASCII byte arrives); `None` while the sequence
    /// is still open.
    pub fn feed(&mut self, b: u8) -> Option<char> {
        // Continuation position: fast path for ASCII.
        if self.remain == 0 {
            if b < 0x80 {
                return Some(b as char);
            }
            let (len, cp, min) = if b & 0xE0 == 0xC0 {
                (1u8, (b & 0x1F) as u32, 0x80)
            } else if b & 0xF0 == 0xE0 {
                (2, (b & 0x0F) as u32, 0x800)
            } else if b & 0xF8 == 0xF0 {
                (3, (b & 0x07) as u32, 0x1_0000)
            } else {
                // Invalid leading byte (incl. overlong 0x80-0xBF patterns).
                return Some(REPLACEMENT);
            };
            self.remain = len;
            self.cp = cp;
            self.min = min;
            return None;
        }
        if b & 0xC0 != 0x80 {
            // Broken sequence: resynchronize and re-interpret this byte.
            self.reset();
            return self.feed(b);
        }
        self.cp = (self.cp << 6) | (b & 0x3F) as u32;
        self.remain -= 1;
        if self.remain == 0 {
            // Capture before reset: reset clears the validation bounds.
            let (cp, min) = (self.cp, self.min);
            self.reset();
            // Reject overlong encodings, surrogates and out-of-range values.
            if cp < min || (0xD800..0xE000).contains(&cp) || cp > 0x10_FFFF {
                return Some(REPLACEMENT);
            }
            return Some(char::from_u32(cp).unwrap_or(REPLACEMENT));
        }
        None
    }
}

/// Iterator over the `char`s of a UTF-16 byte sequence (with surrogates
/// combined; unpaired surrogates map to `U+FFFD`).
pub struct Utf16Chars<'a> {
    data: &'a [u8],
    be: bool,
    pos: usize,
}

/// Decode a UTF-16 little-endian byte sequence.
pub fn utf16_le(data: &[u8]) -> Utf16Chars<'_> {
    Utf16Chars { data, be: false, pos: 0 }
}

/// Decode a UTF-16 big-endian byte sequence.
pub fn utf16_be(data: &[u8]) -> Utf16Chars<'_> {
    Utf16Chars { data, be: true, pos: 0 }
}

impl Utf16Chars<'_> {
    fn unit(&mut self) -> Option<u16> {
        let a = *self.data.get(self.pos)?;
        let b = *self.data.get(self.pos + 1)?;
        self.pos += 2;
        Some(if self.be { (a as u16) << 8 | b as u16 } else { (b as u16) << 8 | a as u16 })
    }
}

impl Iterator for Utf16Chars<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let u = self.unit()?;
        if !(0xD800..0xDC00).contains(&u) {
            if (0xDC00..0xE000).contains(&u) {
                // Unpaired low surrogate.
                return Some(REPLACEMENT);
            }
            return Some(char::from_u32(u as u32).unwrap_or(REPLACEMENT));
        }
        // High surrogate: a low surrogate must follow.
        match self.unit() {
            Some(lo) if (0xDC00..0xE000).contains(&lo) => {
                let cp = 0x1_0000 + (((u as u32) - 0xD800) << 10) + (lo as u32 - 0xDC00);
                Some(char::from_u32(cp).unwrap_or(REPLACEMENT))
            }
            _ => Some(REPLACEMENT),
        }
    }
}

/// Draw `chars` (any Unicode source) with the pen origin at
/// `(x, y_baseline)`. Unmapped characters advance by the space width.
/// Returns the pen x after the last character.
pub fn draw_chars(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: usize,
    dst_h: usize,
    font: &Font,
    size: f32,
    mut x: f32,
    y_baseline: f32,
    chars: impl Iterator<Item = char>,
    fg: u32,
    bg: u32,
    ren: &mut Renderer,
) -> f32 {
    let scale = size / font.units_per_em() as f32;
    let sp = font.glyph_index(' ').unwrap_or(0);
    let space_adv = font.advance_units(sp) as f32 * scale;

    for ch in chars {
        if ch == ' ' {
            x += space_adv;
            continue;
        }
        match font.glyph_index(ch) {
            Some(gi) => {
                if let Some(g) = ren.render(font, gi, size, x, y_baseline) {
                    crate::draw::blit_coverage(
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

/// Draw a UTF-16 byte sequence (see [`draw_chars`]).
pub fn draw_text_utf16(
    dst: &mut [u8],
    dst_stride: usize,
    dst_w: usize,
    dst_h: usize,
    font: &Font,
    size: f32,
    x: f32,
    y_baseline: f32,
    utf16: &[u8],
    big_endian: bool,
    fg: u32,
    bg: u32,
    ren: &mut Renderer,
) -> f32 {
    // Same-module access to the private constructor fields.
    let it = Utf16Chars { data: utf16, be: big_endian, pos: 0 };
    draw_chars(dst, dst_stride, dst_w, dst_h, font, size, x, y_baseline, it, fg, bg, ren)
}

/// Measure the width of an arbitrary char iterator in pixels.
pub fn measure_chars(font: &Font, size: f32, chars: impl Iterator<Item = char>) -> f32 {
    let scale = size / font.units_per_em() as f32;
    let sp = font.glyph_index(' ').unwrap_or(0);
    let space_adv = font.advance_units(sp) as f32 * scale;
    let mut w = 0.0f32;
    for ch in chars {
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

/// Render a single glyph at `(pen_x, pen_y)` — convenience wrapper used
/// by cell-based consoles that do their own layout.
pub fn render_cell<'r>(
    font: &Font,
    ren: &'r mut Renderer,
    ch: char,
    size: f32,
    pen_x: f32,
    pen_y: f32,
) -> Option<GlyphOut<'r>> {
    let gi = font.glyph_index(ch)?;
    ren.render(font, gi, size, pen_x, pen_y)
}
