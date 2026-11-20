//! Kernel early console on the bootloader-provided framebuffer.
//!
//! After `ExitBootServices` the UEFI GOP is dead; the only graphics output
//! left is the linear framebuffer recorded in `BootInfo::fb` by the
//! bootloader. This module renders kernel log output there with the
//! system's built-in **Sarasa Gothic (Fixed SC)** terminal font (ASCII
//! subset, 20 px em) through the `fontlib` rasterizer — TrueType outline
//! parsing, quadratic Bézier flattening and scanline rasterization with
//! 8-bit anti-aliasing — until the userland `video` driver (virtio-gpu)
//! takes over.
//!
//! The kernel runs on the UEFI identity map (`arch::phys_to_virt(p) == p`),
//! so the framebuffer physical address recorded by the GOP can be written
//! directly, before and after `arch::init()`.
//!
//! Pixel format: the shared `FramebufferInfo` has no format field; we assume
//! the QEMU/OVMF default 32bpp BGRX layout (memory byte order B, G, R, X,
//! i.e. little-endian u32 = 0x00RRGGBB).
//!
//! Zero heap allocation: the `fontlib::Renderer` workspace is owned by the
//! `Console` inside the static `Mutex` (never on the stack), and the font
//! borrows its bytes from the kernel image.

#![allow(dead_code)]

use crate::boot::BootInfo;
use spin::Mutex;

use fontlib::draw::{self, blit_coverage, Cell};
use fontlib::raster::Renderer;
use fontlib::text::Utf8Decoder;
use fontlib::{builtin, Font};

/// Em size (pixels) of the early console font.
const FONT_SIZE: f32 = 28.0;

// Colors as 32bpp BGRX values (0x00RRGGBB).
const COLOR_BG: u32 = 0x00000000; // black
const COLOR_FG: u32 = 0x00C8C8C8; // light grey
const COLOR_HL: u32 = 0x004A9EFF; // blue accent (unused for now)

pub(crate) struct EditHistory {
    cells: [usize; 512],
    next: usize,
    count: usize,
    top_row: usize,
}

impl EditHistory {
    pub(crate) const fn new() -> Self {
        Self { cells: [0; 512], next: 0, count: 0, top_row: 0 }
    }

    pub(crate) fn reset(&mut self) {
        self.count = 0;
        self.top_row = 0;
    }

    pub(crate) fn scrolled(&mut self) {
        self.top_row += 1;
    }

    pub(crate) fn record(&mut self, row: usize, col: usize, cols: usize) {
        self.cells[self.next] = (self.top_row + row) * cols + col;
        self.next = (self.next + 1) % self.cells.len();
        self.count = (self.count + 1).min(self.cells.len());
    }

    pub(crate) fn erase(
        &mut self, row: usize, col: usize, cols: usize,
    ) -> Option<(usize, core::ops::Range<usize>)> {
        if self.count == 0 {
            return col.checked_sub(1).map(|start| (row, start..col));
        }
        self.next = (self.next + self.cells.len() - 1) % self.cells.len();
        self.count -= 1;
        let cell = self.cells[self.next];
        let start_row = (cell / cols).checked_sub(self.top_row)?;
        let start_col = cell % cols;
        let end = if start_row == row { col.min(cols) } else { cols };
        Some((start_row, start_col..end))
    }
}

/// Console state; `None` until `init` with a usable framebuffer.
static CON: Mutex<Option<Console>> = Mutex::new(None);

struct Console {
    /// Parsed built-in font (borrows the embedded subset, `'static`).
    font: Font<'static>,
    /// Fixed-capacity rasterizer workspace (never on the stack).
    ren: Renderer,
    /// Framebuffer base (identity-mapped physical == virtual address).
    base: usize,
    pitch: usize, // bytes per scanline
    fb_w: usize,  // framebuffer width in pixels
    fb_h: usize,  // framebuffer height in pixels
    cell: Cell,   // monospace cell metrics at FONT_SIZE
    cols: usize,  // text columns (fb_w / cell.w)
    rows: usize,  // text rows (fb_h / cell.h)
    col: usize,
    row: usize,
    /// Incremental UTF-8 decoder: the console receives a byte stream and
    /// multi-byte sequences (CJK, symbols) must be joined before lookup.
    dec: Utf8Decoder,
    edit: EditHistory,
}

impl Console {
    /// Framebuffer as a byte slice (BGRX, honoring the pitch).
    ///
    /// # Safety
    /// `base` must be valid for `pitch * fb_h` bytes.
    unsafe fn fb_slice(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.base as *mut u8, self.pitch * self.fb_h) }
    }

    /// Fill a pixel rectangle with `c` (clipped to the framebuffer).
    fn fill_rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: u32) {
        let xmax = (x0 + w).min(self.fb_w);
        let ymax = (y0 + h).min(self.fb_h);
        for y in y0..ymax {
            let off = y * self.pitch + x0 * 4;
            let n = (xmax - x0) * 4;
            // SAFETY: within the framebuffer; identity mapped.
            unsafe {
                let line = core::slice::from_raw_parts_mut((self.base + off) as *mut u8, n);
                for px in line.chunks_exact_mut(4) {
                    px.copy_from_slice(&c.to_le_bytes());
                }
            }
        }
    }

    /// Clear one text cell (fill with the background color).
    fn clear_cell(&mut self, col: usize, row: usize) {
        let x = col * self.cell.w as usize;
        let y = row * self.cell.h as usize;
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
        // Hoist the framebuffer description: `render` holds a mutable
        // borrow of `self.ren` (the coverage bitmap) until drawn.
        let (base, pitch, fb_w, fb_h) = (self.base, self.pitch, self.fb_w, self.fb_h);
        let cell_w = self.cell.w as usize;
        if let Some(g) = self.ren.render(&self.font, gi, FONT_SIZE, x as f32, y as f32) {
            // SAFETY: `base` is the BootInfo framebuffer, identity mapped.
            let fb = unsafe { core::slice::from_raw_parts_mut(base as *mut u8, pitch * fb_h) };
            blit_coverage(
                fb,
                pitch,
                fb_w,
                fb_h,
                g.x0,
                g.y0,
                g.cov,
                g.w,
                g.h,
                COLOR_FG,
                COLOR_BG,
            );
            // Round the pixel advance to whole cells.
            return ((g.advance as usize + cell_w / 2) / cell_w).max(1);
        }
        1
    }

    fn clear_screen(&mut self) {
        self.fill_rect(0, 0, self.fb_w, self.fb_h, COLOR_BG);
        self.col = 0;
        self.row = 0;
        self.dec.reset();
        self.edit.reset();
    }

    fn scroll(&mut self) {
        let line_bytes = self.cell.h as usize * self.pitch;
        let remaining_bytes = self.fb_h * self.pitch - line_bytes;
        unsafe {
            core::ptr::copy(
                (self.base + line_bytes) as *const u8,
                self.base as *mut u8,
                remaining_bytes,
            );
        }
        self.fill_rect(
            0,
            self.fb_h - self.cell.h as usize,
            self.fb_w,
            self.cell.h as usize,
            COLOR_BG,
        );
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

    fn putc(&mut self, b: u8) {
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
                let target = next_tab(self.col, self.cols);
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

pub(crate) fn next_tab(col: usize, cols: usize) -> usize {
    ((col + 8) & !7).min(cols)
}

/// Initialize the early console from the BootInfo framebuffer.
/// No-op (console stays unavailable) when the bootloader captured nothing.
pub fn init(boot_info: &BootInfo) {
    let fb = &boot_info.fb;
    if fb.addr == 0 || fb.width == 0 || fb.height == 0 || fb.pitch == 0 {
        common::info!("fbcon: no framebuffer from bootloader; screen output disabled");
        return;
    }
    // Sarasa Gothic (term subset): full GB2312 hanzi + Latin/Greek/
    // Cyrillic — the kernel console renders UTF-8/CJK directly.
    let Some(font) = Font::from_bytes(builtin::SARASA_MONO) else {
        common::info!("fbcon: builtin font parse failed; screen output disabled");
        return;
    };

    let base = fb.addr as usize;
    let cell = draw::cell_metrics(&font, FONT_SIZE);
    if cell.w == 0 || cell.h == 0 {
        return;
    }
    let cols = (fb.width as usize) / cell.w as usize;
    let rows = (fb.height as usize) / cell.h as usize;
    if cols == 0 || rows == 0 {
        return;
    }

    let mut con = Console {
        font,
        ren: Renderer::new(),
        base,
        pitch: fb.pitch as usize,
        fb_w: fb.width as usize,
        fb_h: fb.height as usize,
        cell,
        cols,
        rows,
        col: 0,
        row: 0,
        dec: Utf8Decoder::new(),
        edit: EditHistory::new(),
    };
    con.clear_screen();
    *CON.lock() = Some(con);
    common::info!(
        "fbcon: Sarasa Fixed SC {}px UTF-8 console, {}x{} cells on {}x{} fb",
        FONT_SIZE as u32,
        cols,
        rows,
        fb.width,
        fb.height
    );
}

/// True when the framebuffer console is usable.
pub fn available() -> bool {
    CON.lock().is_some()
}

pub fn columns() -> Option<usize> {
    CON.lock().as_ref().map(|console| console.cols)
}

/// True when the console cursor sits at column 0 (nothing echoed on the
/// current line yet). Used by the log sink to keep kernel messages on
/// their own line.
pub fn at_line_start() -> bool {
    match CON.lock().as_ref() {
        Some(con) => con.col == 0,
        None => true,
    }
}

/// Write bytes to the framebuffer console (batched, single lock acquisition).
/// No-op when the framebuffer console is unavailable.
pub fn write_bytes(buf: &[u8]) {
    if buf.is_empty() { return; }
    if let Some(con) = CON.lock().as_mut() {
        for &b in buf {
            con.putc(b);
        }
    }
}

/// Write one byte to the framebuffer console (no-op when unavailable).
pub fn putc(b: u8) {
    write_bytes(&[b]);
}

/// Write a string to the framebuffer console.
pub fn write_str(s: &str) {
    write_bytes(s.as_bytes());
}

/// Clear the screen and reset the cursor (kernel console `clear`).
pub fn clear() {
    if let Some(con) = CON.lock().as_mut() {
        con.clear_screen();
        con.col = 0;
        con.row = 0;
    }
}
