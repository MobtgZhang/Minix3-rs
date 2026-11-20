//! Shared text console renderer for kernel GPU drivers.
//!
//! Renders the exact same console as the x86_64 early framebuffer
//! (`fbcon`): the system's built-in **Sarasa Gothic (Fixed SC)** terminal
//! font at 28 px through the `fontlib` rasterizer — TrueType outline
//! parsing and scanline rasterization with 8-bit anti-aliasing — so the
//! virtio-gpu console on non-x86 architectures is pixel-compatible with
//! the x86_64 console (same font, size and colors).
//!
//! The target framebuffer is abstracted behind [`FbSink`] because GPU
//! shadow framebuffers are often *scattered* page allocations (each 4 KiB
//! page mapped separately), so a contiguous byte slice does not exist.
//! [`fbcon`](crate::fbcon) keeps its own direct-slice implementation; this
//! module is the page-aware equivalent.
//!
//! Zero heap allocation on the render path: the rasterizer workspace is
//! owned by the console (never on the stack) and the font borrows its
//! bytes from the kernel image.

use fontlib::draw::{blend_solid, cell_metrics, Cell};
use fontlib::raster::Renderer;
use fontlib::text::Utf8Decoder;
use fontlib::{builtin, Font};
use crate::fbcon::EditHistory;

/// Em size (pixels) of the console font — matches `fbcon::FONT_SIZE`.
const FONT_SIZE: f32 = 28.0;

// Colors as 32bpp BGRX values (0x00RRGGBB) — matches `fbcon`.
const COLOR_BG: u32 = 0x00000000; // black
const COLOR_FG: u32 = 0x00C8C8C8; // light grey

/// A 32bpp BGRX pixel framebuffer the console renders into.
///
/// Implementations may be scattered-page framebuffers (the whole point of
/// the abstraction): every access resolves through the sink.
pub trait FbSink {
    /// Framebuffer size in pixels (width, height).
    fn dims(&self) -> (usize, usize);

    /// Write one pixel (clipping is the caller's duty, but sinks must
    /// bounds-check anyway — glyph blits clip themselves).
    fn write_pixel(&mut self, x: usize, y: usize, px: u32);

    /// Read one pixel (used by the scroll blit).
    fn read_pixel(&mut self, x: usize, y: usize) -> u32;
}

/// Text console state machine + font renderer over an [`FbSink`].
pub struct TextConsole<S: FbSink> {
    /// Parsed built-in font (borrows the embedded subset, `'static`).
    font: Font<'static>,
    /// Fixed-capacity rasterizer workspace (never on the stack).
    ren: Renderer,
    /// The framebuffer sink (scattered-page GPU shadow buffer).
    sink: S,
    /// Monospace cell metrics at `FONT_SIZE`.
    cell: Cell,
    cols: usize, // text columns (fb_w / cell.w)
    rows: usize, // text rows (fb_h / cell.h)
    col: usize,
    row: usize,
    /// Incremental UTF-8 decoder: the console receives a byte stream and
    /// multi-byte sequences (CJK, symbols) must be joined before lookup.
    dec: Utf8Decoder,
    edit: EditHistory,
    /// Dirty rectangle (pixels) accumulated since the last flush request.
    dirty: Option<(u32, u32, u32, u32)>,
}

impl<S: FbSink> TextConsole<S> {
    /// Create a console over `sink`. Returns `None` when the built-in
    /// font cannot be parsed or the sink is too small for one cell.
    pub fn new(sink: S) -> Option<Self> {
        let font = Font::from_bytes(builtin::SARASA_MONO)?;
        let cell = cell_metrics(&font, FONT_SIZE);
        let (fb_w, fb_h) = sink.dims();
        if cell.w == 0 || cell.h == 0 {
            return None;
        }
        let cols = fb_w / cell.w as usize;
        let rows = fb_h / cell.h as usize;
        if cols == 0 || rows == 0 {
            return None;
        }
        let mut con = TextConsole {
            font,
            ren: Renderer::new(),
            sink,
            cell,
            cols,
            rows,
            col: 0,
            row: 0,
            dec: Utf8Decoder::new(),
            edit: EditHistory::new(),
            dirty: None,
        };
        con.clear_screen();
        Some(con)
    }

    /// Column of the cursor — `0` means the current line is untouched.
    pub fn at_line_start(&self) -> bool {
        self.col == 0
    }

    pub fn columns(&self) -> usize {
        self.cols
    }

    /// Mark a pixel rectangle dirty (for the driver's flush step).
    fn mark_dirty(&mut self, x: usize, y: usize, w: usize, h: usize) {
        let d = (x as u32, y as u32, w as u32, h as u32);
        self.dirty = Some(match self.dirty {
            None => d,
            Some((dx, dy, dw, dh)) => {
                let x0 = dx.min(d.0);
                let y0 = dy.min(d.1);
                let x1 = (dx + dw).max(d.0 + d.2);
                let y1 = (dy + dh).max(d.1 + d.3);
                (x0, y0, x1 - x0, y1 - y0)
            }
        });
    }

    /// Take the accumulated dirty rectangle (pixels), if any.
    pub fn take_dirty(&mut self) -> Option<(u32, u32, u32, u32)> {
        self.dirty.take()
    }

    /// Fill a pixel rectangle with `c` (clipped to the framebuffer).
    fn fill_rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: u32) {
        let (fb_w, fb_h) = self.sink.dims();
        let xmax = (x0 + w).min(fb_w);
        let ymax = (y0 + h).min(fb_h);
        for y in y0..ymax {
            for x in x0..xmax {
                self.sink.write_pixel(x, y, c);
            }
        }
    }

    /// Clear one text cell (fill with the background color).
    fn clear_cell(&mut self, col: usize, row: usize) {
        let x = col * self.cell.w as usize;
        let y = row * self.cell.h as usize;
        self.mark_dirty(x, y, self.cell.w as usize, self.cell.h as usize);
        self.fill_rect(x, y, self.cell.w as usize, self.cell.h as usize, COLOR_BG);
    }

    /// Draw one character at cell `(col, row)`. Returns the advance in
    /// cells (CJK glyphs are double-width).
    fn draw_glyph(&mut self, col: usize, row: usize, ch: char) -> usize {
        let Some(gi) = self.font.glyph_index(ch) else {
            return 1;
        };
        let x = (col * self.cell.w as usize) as i32;
        let y = (row * self.cell.h as usize) as i32 + self.cell.baseline as i32;
        let (fb_w, fb_h) = self.sink.dims();
        let cell_w = self.cell.w as usize;
        // Hoist the sink description: `render` holds a mutable borrow of
        // `self.ren` (the coverage bitmap) until drawn.
        if let Some(g) = self.ren.render(&self.font, gi, FONT_SIZE, x as f32, y as f32) {
            let (left, top) = (g.x0, g.y0);
            let right = left + g.w as i32;
            let bottom = top + g.h as i32;
            for r in 0..g.h {
                let dy = top + r as i32;
                if dy < 0 || dy >= fb_h as i32 {
                    continue;
                }
                for c in 0..g.w {
                    let dx = left + c as i32;
                    if dx < 0 || dx >= fb_w as i32 {
                        continue;
                    }
                    let a = g.cov[r * g.w + c] as u32;
                    let px = if a == 0 {
                        COLOR_BG
                    } else if a >= 255 {
                        COLOR_FG
                    } else {
                        blend_solid(COLOR_BG, COLOR_FG, a)
                    };
                    self.sink.write_pixel(dx as usize, dy as usize, px);
                }
            }
            // Round the pixel advance to whole cells; compute before the
            // dirty mark (the coverage borrow of `self.ren` ends here).
            let advance = ((g.advance as usize + cell_w / 2) / cell_w).max(1);
            let left = left.max(0);
            let top = top.max(0);
            let right = right.min(fb_w as i32);
            let bottom = bottom.min(fb_h as i32);
            if right > left && bottom > top {
                self.mark_dirty(left as usize, top as usize, (right - left) as usize, (bottom - top) as usize);
            }
            return advance;
        }
        1
    }

    /// Scroll the whole console up one text line through the sink.
    fn scroll(&mut self) {
        let (fb_w, fb_h) = self.sink.dims();
        let line_h = self.cell.h as usize;
        for dst_y in 0..fb_h - line_h {
            for x in 0..fb_w {
                let px = self.sink.read_pixel(x, dst_y + line_h);
                self.sink.write_pixel(x, dst_y, px);
            }
        }
        self.fill_rect(0, fb_h - line_h, fb_w, line_h, COLOR_BG);
        self.mark_dirty(0, 0, fb_w, fb_h);
    }

    /// Clear the screen to the background color and home the cursor.
    pub fn clear_screen(&mut self) {
        let (fb_w, fb_h) = self.sink.dims();
        self.fill_rect(0, 0, fb_w, fb_h, COLOR_BG);
        self.mark_dirty(0, 0, fb_w, fb_h);
        self.col = 0;
        self.row = 0;
        self.dec.reset();
        self.edit.reset();
    }

    fn newline(&mut self) {
        self.col = 0;
        self.row += 1;
        if self.row >= self.rows {
            self.row = self.rows - 1;
            self.scroll();
            self.edit.scrolled();
        }
    }

    /// Feed one byte (UTF-8 stream) into the console.
    pub fn putc(&mut self, b: u8) {
        match b {
            b'\n' => {
                self.dec.reset();
                self.edit.reset();
                self.newline();
            }
            b'\r' => {
                self.dec.reset();
                self.edit.reset();
                self.col = 0;
            }
            0x0c => {
                // Form feed: clear the screen and home the cursor
                // (this is what the shell's `clear` sends).
                self.clear_screen();
            }
            0x08 => {
                self.dec.reset();
                if let Some((row, cells)) = self.edit.erase(self.row, self.col, self.cols) {
                    self.row = row;
                    self.col = cells.start;
                    for col in cells {
                        self.clear_cell(col, row);
                    }
                }
            }
            b'\t' => {
                self.dec.reset();
                let target = crate::fbcon::next_tab(self.col, self.cols);
                while self.col < target {
                    self.edit.record(self.row, self.col, self.cols);
                    self.clear_cell(self.col, self.row);
                    self.col += 1;
                }
            }
            _ => {
                // Decode the UTF-8 stream incrementally: multi-byte
                // sequences (CJK, symbols, Greek, ...) complete here.
                let Some(ch) = self.dec.feed(b) else {
                    return;
                };
                if self.col >= self.cols {
                    self.newline();
                }
                self.edit.record(self.row, self.col, self.cols);
                self.col += self.draw_glyph(self.col, self.row, ch);
            }
        }
    }
}
