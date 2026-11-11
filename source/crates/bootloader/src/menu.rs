//! Boot menu drawn directly on the UEFI GOP framebuffer.
//!
//! All drawing and key reading happen strictly BEFORE `ExitBootServices`;
//! once boot services are exited the GOP is never touched again – the
//! kernel receives the framebuffer description through `BootInfo` and
//! renders through its own early console.
//!
//! Text is rendered with the system's built-in **Source Code Pro**
//! (adobe-fonts) proportional vector font through the `fontlib`
//! rasterizer: TrueType outlines → quadratic Bézier flattening →
//! scanline rasterization with 8-bit anti-aliasing.

#![allow(dead_code)]

use core::cell::UnsafeCell;

use uefi::boot;
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};
use uefi::proto::console::text::{Key, ScanCode};
use uefi::system::with_stdin;

use fontlib::draw;
use fontlib::raster::Renderer;
use fontlib::Font;

/// Embedded Source Code Pro (Adobe) UI subset (proportional).
const FONT_DATA: &[u8] = include_bytes!("../../fontlib/fonts/SourceCodePro-Regular.ui.ttf");

/// Em sizes (pixels) for the different menu text roles.
const SIZE_TITLE: f32 = 36.0;
const SIZE_SUB: f32 = 20.0;
const SIZE_ENTRY: f32 = 26.0;
const SIZE_FOOT: f32 = 19.0;

/// Fixed-capacity rasterizer workspace, too large for the stack; the
/// boot menu is single-threaded and never re-entrant.
struct RenCell(UnsafeCell<Renderer>);
unsafe impl Sync for RenCell {}
static REN: RenCell = RenCell(UnsafeCell::new(Renderer::new()));

fn renderer() -> &'static mut Renderer {
    // SAFETY: single-threaded boot environment, no re-entrancy.
    unsafe { &mut *REN.0.get() }
}

/// One menu entry.
pub struct Entry {
    pub label: &'static str,
    pub subtitle: &'static str,
    /// Kernel command line fragment when this entry is selected.
    pub cmdline: &'static str,
}

/// The boot entries presented to the user.
pub const ENTRIES: [Entry; 4] = [
    Entry {
        label: "Boot Minix3-Rust",
        subtitle: "normal boot (loglevel=4)",
        cmdline: "minix3-rust init=/sbin/init loglevel=4",
    },
    Entry {
        label: "Boot (verbose)",
        subtitle: "verbose kernel logging (loglevel=7)",
        cmdline: "minix3-rust init=/sbin/init loglevel=7",
    },
    Entry {
        label: "Boot (safe mode)",
        subtitle: "no SMP (nosmp)",
        cmdline: "minix3-rust init=/sbin/init loglevel=4 nosmp",
    },
    Entry {
        label: "Boot (SMP + APs)",
        subtitle: "attempt AP bring-up (smp, experimental)",
        cmdline: "minix3-rust init=/sbin/init loglevel=4 smp",
    },
];

const MENU_TIMEOUT_SECS: u64 = 8;
const DEFAULT_ENTRY: usize = 0;

// Colors are 32bpp values for the (default) BGRX GOP layout:
// memory byte order B, G, R, X → little-endian u32 = 0x00RRGGBB.
const COLOR_BG: u32 = 0x20242C; // dark slate
const COLOR_BAR: u32 = 0x10203A; // header bar
const COLOR_TEXT: u32 = 0xE8E8EC; // near-white
const COLOR_ACCENT: u32 = 0x4A9EFF; // selection blue
const COLOR_SUB: u32 = 0x8A93A3; // subtitle grey
const COLOR_TITLE: u32 = 0xFFFFFF;

struct Screen {
    base: *mut u8,
    width: usize,
    height: usize,
    pitch: usize,
    /// True when the pixel layout is RGB(X) rather than BGR(X).
    is_rgb: bool,
}

impl Screen {
    /// # Safety
    /// `base` must be the GOP linear framebuffer base of the current mode,
    /// valid while boot services are active.
    unsafe fn new(gop: &mut GraphicsOutput, base: *mut u8) -> Self {
        let mode = gop.current_mode_info();
        let (w, h) = mode.resolution();
        let is_rgb = matches!(mode.pixel_format(), PixelFormat::Rgb);
        Self {
            base,
            width: w,
            height: h,
            pitch: mode.stride() * 4,
            is_rgb,
        }
    }

    #[inline]
    fn put_pixel(&mut self, x: usize, y: usize, c: u32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let px = if self.is_rgb {
            // Swap R and B for RGB(X) layouts.
            (c & 0xFF) << 16 | (c & 0xFF_0000) >> 16 | (c & 0x00FF_00)
        } else {
            c
        };
        let off = y * self.pitch + x * 4;
        unsafe {
            core::ptr::write_volatile(self.base.add(off) as *mut u32, px);
        }
    }

    fn fill_rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: u32) {
        for y in y0..(y0 + h).min(self.height) {
            for x in x0..(x0 + w).min(self.width) {
                self.put_pixel(x, y, c);
            }
        }
    }

    /// Fill the whole screen, honoring the actual pitch (no assumption of
    /// pitch == width*4).
    fn clear(&mut self, c: u32) {
        self.fill_rect(0, 0, self.width, self.height, c);
    }

    /// Swap R and B for RGB(X) pixel layouts.
    fn swap(&self, c: u32) -> u32 {
        if self.is_rgb {
            (c & 0xFF) << 16 | (c & 0xFF_0000) >> 16 | (c & 0x00FF_00)
        } else {
            c
        }
    }

    /// The whole framebuffer as a byte slice (BGRX, honoring the pitch).
    ///
    /// # Safety
    /// `base` must be valid for `pitch * height` bytes.
    unsafe fn fb_slice(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.base, self.pitch * self.height) }
    }

    /// Center a text run horizontally at the given baseline-top `y`.
    fn draw_text_center(
        &mut self,
        font: &Font,
        y: u32,
        s: &str,
        size: f32,
        fg: u32,
    ) {
        let wpx = draw::measure_text(font, size, s);
        let x = ((self.width as f32 - wpx) / 2.0).max(0.0);
        self.draw_text_at(font, x as u32, y, s, size, fg);
    }

    /// Draw a text run with its top edge at pixel `y`, blending over the
    /// current contents.
    fn draw_text_at(&mut self, font: &Font, x: u32, y: u32, s: &str, size: f32, fg: u32) {
        let cell = draw::cell_metrics(font, size);
        let baseline = y + cell.baseline;
        // SAFETY: `base` is the GOP linear framebuffer, valid while boot
        // services are active.
        let (w, h, pitch, fg) = (self.width, self.height, self.pitch, self.swap(fg));
        let fb = unsafe { self.fb_slice() };
        draw::draw_text_over(fb, pitch, w, h, font, size, x as f32, baseline as f32, s, fg, renderer());
    }
}

/// Draw the whole menu. `selected` is the highlighted entry,
/// `secs_left` the autoboot countdown shown in the header (0 = paused).
fn draw(scr: &mut Screen, font: &Font, selected: usize, secs_left: u64) {
    scr.clear(COLOR_BG);

    // Header bar.
    let header_h = (scr.height as f32 * 0.14) as usize;
    scr.fill_rect(0, 0, scr.width, header_h, COLOR_BAR);

    let title = "Minix3-Rust Boot Manager";
    scr.draw_text_center(font, 18, title, SIZE_TITLE, COLOR_TITLE);
    let sub = "UEFI GOP console · fontlib vector rendering";
    scr.draw_text_center(font, 18 + SIZE_TITLE as u32 + 6, sub, SIZE_SUB, COLOR_SUB);

    // Countdown line: "Autoboot in Ns – press any key" with the digit patched in.
    let mut cd_buf = [0u8; 32];
    let cd: &str = if secs_left > 0 {
        let template = b"Autoboot in 0s - press any key";
        cd_buf[..template.len()].copy_from_slice(template);
        let n = secs_left.min(9);
        cd_buf[12] = b'0' + n as u8; // patch the digit
        core::str::from_utf8(&cd_buf[..template.len()]).unwrap_or("Autoboot")
    } else {
        "Autoboot paused - Enter boots, arrows select"
    };
    let cd_y = 18 + SIZE_TITLE as u32 + 6 + SIZE_SUB as u32 + 8;
    scr.draw_text_center(font, cd_y, cd, SIZE_SUB, COLOR_SUB);

    // Entries, centered vertically.
    let entry_spacing = SIZE_ENTRY as u32 * 2 + 24;
    let list_h = ENTRIES.len() as u32 * entry_spacing;
    let box_y = (scr.height / 2).saturating_sub((list_h / 2) as usize) as u32;
    let box_x = 56u32;
    for (i, e) in ENTRIES.iter().enumerate() {
        let y = box_y + i as u32 * entry_spacing;
        let sel = i == selected;
        let color = if sel { COLOR_ACCENT } else { COLOR_TEXT };

        // Selection highlight bar behind the label.
        if sel {
            let marker = "> ";
            let wpx = draw::measure_text(font, SIZE_ENTRY, marker)
                + draw::measure_text(font, SIZE_ENTRY, e.label);
            scr.fill_rect(
                (box_x - 16) as usize,
                (y - 8) as usize,
                (wpx + 32.0) as usize,
                (SIZE_ENTRY * 1.5) as usize,
                COLOR_BAR,
            );
        }

        let marker = if sel { "> " } else { "   " };
        let marker_w = draw::measure_text(font, SIZE_ENTRY, "> ");
        scr.draw_text_at(font, box_x, y, marker, SIZE_ENTRY, color);
        scr.draw_text_at(
            font,
            box_x + marker_w as u32,
            y,
            e.label,
            SIZE_ENTRY,
            color,
        );
        scr.draw_text_at(
            font,
            box_x + marker_w as u32,
            y + SIZE_ENTRY as u32 + 4,
            e.subtitle,
            SIZE_SUB,
            if sel { COLOR_TEXT } else { COLOR_SUB },
        );
    }

    // Footer hints.
    let foot_y = scr.height as u32 - SIZE_FOOT as u32 * 3;
    scr.draw_text_at(
        font,
        24,
        foot_y,
        "Up/Down: select   Enter: boot   1-4: quick pick   Esc: boot default",
        SIZE_FOOT,
        COLOR_SUB,
    );
    let credit = "minix3-rust 0.1.0";
    let credit_w = draw::measure_text(font, SIZE_FOOT, credit);
    let credit_x = (scr.width as f32 - credit_w).max(24.0);
    scr.draw_text_at(font, credit_x as u32, foot_y, credit, SIZE_FOOT, COLOR_SUB);
}

/// Poll the Simple Text Input protocol once for a keystroke.
/// Returns Some(action) when a relevant key is pending.
enum Action {
    Up,
    Down,
    Select(usize),
    Boot,
    Ignore,
}

fn poll_key() -> Option<Action> {
    with_stdin(|stdin| match stdin.read_key() {
        Ok(Some(Key::Special(ScanCode::UP))) => Some(Action::Up),
        Ok(Some(Key::Special(ScanCode::DOWN))) => Some(Action::Down),
        // Boot immediately with the default entry.
        Ok(Some(Key::Special(ScanCode::ESCAPE))) => Some(Action::Boot),
        Ok(Some(Key::Printable(c))) => {
            let ch = char::from(c);
            match ch {
                '\r' | '\n' => Some(Action::Boot),
                '1' | '2' | '3' | '4' => {
                    let n = (ch as u8 - b'1') as usize;
                    Some(Action::Select(n.min(ENTRIES.len() - 1)))
                }
                _ => Some(Action::Ignore),
            }
        }
        _ => None,
    })
}

/// Run the menu loop until boot is requested or the timeout elapses.
/// Returns the selected entry index.
///
/// Must be called while boot services are active. After this returns, the
/// caller proceeds to ExitBootServices; the GOP is never touched again.
pub fn run() -> usize {
    // Find the GOP handle (any previous exclusive open, e.g. from
    // capture_framebuffer, has been dropped by then).
    let handle = match boot::find_handles::<GraphicsOutput>()
        .ok()
        .and_then(|hs| hs.first().copied())
    {
        Some(h) => h,
        None => return DEFAULT_ENTRY,
    };
    let mut gop = match boot::open_protocol_exclusive::<GraphicsOutput>(handle) {
        Ok(g) => g,
        Err(_) => return DEFAULT_ENTRY,
    };

    if gop.current_mode_info().pixel_format() == PixelFormat::BltOnly {
        uefi::println!("bootloader: GOP is Blt-only; skipping graphical menu");
        return DEFAULT_ENTRY;
    }
    let base = {
        let mut fb = gop.frame_buffer();
        fb.as_mut_ptr()
    };
    let mut scr = unsafe { Screen::new(&mut gop, base) };

    // Parse the built-in Source Code Pro UI font.
    let font = match Font::from_bytes(FONT_DATA) {
        Some(f) => f,
        None => return DEFAULT_ENTRY,
    };

    // Reset stdin so pending keys from firmware (e.g. the key that entered
    // the boot menu) don't immediately select an entry.
    let _ = with_stdin(|stdin| stdin.reset(false));

    let mut selected = DEFAULT_ENTRY;
    let mut paused = false; // user interacted → stop the autoboot countdown
    let mut elapsed = 0u64; // whole seconds consumed
    let mut tick = 0u64; // 100 ms ticks
    let mut redraw = true;

    loop {
        let secs_left = if paused {
            0
        } else {
            MENU_TIMEOUT_SECS.saturating_sub(elapsed)
        };
        if redraw {
            draw(&mut scr, &font, selected, secs_left);
            redraw = false;
        }

        match poll_key() {
            Some(Action::Up) => {
                selected = (selected + ENTRIES.len() - 1) % ENTRIES.len();
                paused = true;
                redraw = true;
            }
            Some(Action::Down) => {
                selected = (selected + 1) % ENTRIES.len();
                paused = true;
                redraw = true;
            }
            Some(Action::Select(n)) => {
                selected = n;
                paused = true;
                redraw = true;
            }
            Some(Action::Boot) => break,
            Some(Action::Ignore) => {
                paused = true;
                redraw = true;
            }
            None => {
                // 100 ms tick; advance the countdown once per 10 ticks.
                boot::stall(core::time::Duration::from_millis(100));
                tick += 1;
                if tick % 10 == 0 && !paused {
                    elapsed += 1;
                    redraw = true;
                }
                if elapsed >= MENU_TIMEOUT_SECS && !paused {
                    break;
                }
            }
        }
    }

    // Final frame: selected entry, no countdown.
    draw(&mut scr, &font, selected, 0);

    // Small pause so the user sees the confirmed selection.
    boot::stall(core::time::Duration::from_millis(500));

    // NOTE: we deliberately do NOT touch the GOP after this point. The
    // framebuffer capture (`capture_framebuffer`) already recorded the
    // linear framebuffer for the kernel; after ExitBootServices the UEFI
    // protocols are dead and must not be used.

    selected
}

/// Write the selected entry's kernel command line into the loader pool and
/// return its physical address (stored into `BootInfo::cmdline_addr`).
pub fn selected_cmdline(entry: usize, pool_alloc: unsafe fn(usize, usize) -> *mut u8) -> u64 {
    let cmdline = ENTRIES
        .get(entry)
        .map(|e| e.cmdline)
        .unwrap_or(ENTRIES[DEFAULT_ENTRY].cmdline);
    let bytes = cmdline.as_bytes();
    let dst = unsafe { pool_alloc(bytes.len() + 1, 8) };
    if dst.is_null() {
        return 0;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        *dst.add(bytes.len()) = 0; // NUL terminate
    }
    dst as u64
}
