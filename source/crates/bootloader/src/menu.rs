//! Boot menu drawn through UEFI GOP, including Blt-only displays.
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

use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::fmt::Write;

use uefi::boot;
use uefi::proto::console::gop::{BltOp, BltPixel, BltRegion, GraphicsOutput};
use uefi::proto::console::text::{Key, ScanCode};
use uefi::runtime::{self, ResetType, VariableAttributes, VariableVendor};
use uefi::system::{with_stdin, with_stdout};
use uefi::{cstr16, Status};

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
const FIRMWARE_ENTRY: usize = ENTRIES.len();

// Colors are 32bpp values for the (default) BGRX GOP layout:
// memory byte order B, G, R, X → little-endian u32 = 0x00RRGGBB.
const COLOR_BG: u32 = 0x20242C; // dark slate
const COLOR_BAR: u32 = 0x10203A; // header bar
const COLOR_TEXT: u32 = 0xE8E8EC; // near-white
const COLOR_ACCENT: u32 = 0x4A9EFF; // selection blue
const COLOR_SUB: u32 = 0x8A93A3; // subtitle grey
const COLOR_TITLE: u32 = 0xFFFFFF;

struct Screen {
    width: usize,
    height: usize,
    pixels: Vec<BltPixel>,
}

impl Screen {
    fn new(width: usize, height: usize) -> Option<Self> {
        if width < 640 || height < 480 || width > 4096 || height > 2160 {
            return None;
        }
        let len = width * height;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).ok()?;
        pixels.resize(len, COLOR_BG.into());
        Some(Self { width, height, pixels })
    }

    fn fill_rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: u32) {
        let left = x0.min(self.width);
        let right = x0.saturating_add(w).min(self.width);
        for y in y0..(y0 + h).min(self.height) {
            let offset = y * self.width;
            self.pixels[offset + left..offset + right].fill(c.into());
        }
    }

    fn clear(&mut self, c: u32) {
        self.pixels.fill(c.into());
    }

    fn present(&self, gop: &mut GraphicsOutput) -> uefi::Result {
        gop.blt(BltOp::BufferToVideo {
            buffer: &self.pixels,
            src: BltRegion::Full,
            dest: (0, 0),
            dims: (self.width, self.height),
        })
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
        let (w, h, pitch) = (self.width, self.height, self.width * size_of::<BltPixel>());
        // SAFETY: BltPixel is repr(C) BGRX (four u8 fields). Any byte value
        // is valid and the slice is exclusively borrowed for rasterization.
        let fb = unsafe {
            core::slice::from_raw_parts_mut(self.pixels.as_mut_ptr().cast(), pitch * h)
        };
        draw::draw_text_over(fb, pitch, w, h, font, size, x as f32, baseline as f32, s, fg, renderer());
    }
}

/// Draw the whole menu. `selected` is the highlighted entry,
/// `secs_left` the autoboot countdown shown in the header (0 = paused).
fn draw(scr: &mut Screen, font: &Font, selected: usize, secs_left: u64, firmware_setup: bool) {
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
        "Autoboot paused - Enter confirms, arrows select"
    };
    let cd_y = 18 + SIZE_TITLE as u32 + 6 + SIZE_SUB as u32 + 8;
    scr.draw_text_center(font, cd_y, cd, SIZE_SUB, COLOR_SUB);

    // Entries, centered vertically.
    let entry_spacing = SIZE_ENTRY as u32 * 2 + 24;
    let list_h = ENTRIES.len() as u32 * entry_spacing;
    let box_y = (scr.height / 2).saturating_sub((list_h / 2) as usize).max(112) as u32;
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
    scr.draw_text_center(
        font,
        foot_y,
        "Up/Down: select   Enter: confirm   1-4: boot options",
        SIZE_FOOT,
        COLOR_SUB,
    );
    let (actions, color) = if selected == FIRMWARE_ENTRY {
        ("> 5. UEFI Firmware Setup (F2)   Esc: boot default", COLOR_ACCENT)
    } else if firmware_setup {
        ("5. UEFI Firmware Setup (F2)   Esc: boot default", COLOR_SUB)
    } else {
        ("Esc: boot default", COLOR_SUB)
    };
    scr.draw_text_center(font, foot_y + SIZE_FOOT as u32 + 4, actions, SIZE_FOOT, color);
}

/// Poll the Simple Text Input protocol once for a keystroke.
/// Returns Some(action) when a relevant key is pending.
enum Action {
    Up,
    Down,
    Select(usize),
    Boot,
    Default,
    FirmwareSetup,
    Ignore,
}

fn poll_key() -> Option<Action> {
    with_stdin(|stdin| match stdin.read_key() {
        Ok(Some(Key::Special(ScanCode::UP))) => Some(Action::Up),
        Ok(Some(Key::Special(ScanCode::DOWN))) => Some(Action::Down),
        Ok(Some(Key::Special(ScanCode::ESCAPE))) => Some(Action::Default),
        Ok(Some(Key::Special(ScanCode::FUNCTION_2))) => Some(Action::FirmwareSetup),
        Ok(Some(Key::Printable(c))) => {
            let ch = char::from(c);
            match ch {
                '\r' | '\n' => Some(Action::Boot),
                '1'..='5' => Some(Action::Select((ch as u8 - b'1') as usize)),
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
fn graphical_menu() -> Option<impl FnMut(usize, u64, bool) -> uefi::Result> {
    let font = Font::from_bytes(FONT_DATA)?;
    let handles = boot::find_handles::<GraphicsOutput>().ok()?;
    let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(*handles.first()?).ok()?;
    let (width, height) = gop.current_mode_info().resolution();
    let mut screen = Screen::new(width, height)?;
    Some(move |selected, secs_left, firmware_setup| {
        draw(&mut screen, &font, selected, secs_left, firmware_setup);
        screen.present(&mut gop)
    })
}

fn text_menu(selected: usize, secs_left: u64, firmware_setup: bool) {
    with_stdout(|out| {
        let _ = out.clear();
        let _ = writeln!(out, "Minix3-Rust Boot Manager\n");
        for (index, entry) in ENTRIES.iter().enumerate() {
            let marker = if selected == index { '>' } else { ' ' };
            let _ = writeln!(out, "{marker} {}. {}", index + 1, entry.label);
        }
        if firmware_setup {
            let marker = if selected == FIRMWARE_ENTRY { '>' } else { ' ' };
            let _ = writeln!(out, "{marker} {}. UEFI Firmware Setup (F2)", FIRMWARE_ENTRY + 1);
        }
        let _ = writeln!(out, "\nUp/Down: select  Enter: confirm  Esc: boot default");
        if secs_left != 0 {
            let _ = writeln!(out, "Autoboot in {secs_left}s - press any key");
        }
    });
}

const BOOT_TO_FW_UI: u64 = 1;

fn read_indications(name: &uefi::CStr16) -> Option<u64> {
    let mut bytes = [0; size_of::<u64>()];
    let (data, _) = runtime::get_variable(name, &VariableVendor::GLOBAL_VARIABLE, &mut bytes).ok()?;
    Some(u64::from_le_bytes(data.try_into().ok()?))
}

fn request_firmware_setup() -> uefi::Result {
    let name = cstr16!("OsIndications");
    let indications = read_indications(name).unwrap_or(0) | BOOT_TO_FW_UI;
    runtime::set_variable(
        name,
        &VariableVendor::GLOBAL_VARIABLE,
        VariableAttributes::NON_VOLATILE | VariableAttributes::BOOTSERVICE_ACCESS
            | VariableAttributes::RUNTIME_ACCESS,
        &indications.to_le_bytes(),
    )?;
    runtime::reset(ResetType::COLD, Status::SUCCESS, None)
}

pub fn run() -> usize {
    let mut graphical = graphical_menu();
    let mut firmware_setup = read_indications(cstr16!("OsIndicationsSupported"))
        .is_some_and(|bits| bits & BOOT_TO_FW_UI != 0);
    let mut redraw_menu = |selected, secs_left, firmware_setup| {
        if let Some(present) = graphical.as_mut() {
            if present(selected, secs_left, firmware_setup).is_ok() {
                return;
            }
            graphical = None;
        }
        text_menu(selected, secs_left, firmware_setup);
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
            redraw_menu(selected, secs_left, firmware_setup);
            redraw = false;
        }

        let entry_count = ENTRIES.len() + usize::from(firmware_setup);
        let action = match poll_key() {
            Some(Action::Boot) if selected == FIRMWARE_ENTRY => Some(Action::FirmwareSetup),
            action => action,
        };
        match action {
            Some(Action::Up) => {
                selected = (selected + entry_count - 1) % entry_count;
                paused = true;
                redraw = true;
            }
            Some(Action::Down) => {
                selected = (selected + 1) % entry_count;
                paused = true;
                redraw = true;
            }
            Some(Action::Select(n)) if n < entry_count => {
                selected = n;
                paused = true;
                redraw = true;
            }
            Some(Action::Boot) => break,
            Some(Action::Default) => {
                selected = DEFAULT_ENTRY;
                break;
            }
            Some(Action::FirmwareSetup) if firmware_setup => {
                if let Err(error) = request_firmware_setup() {
                    uefi::println!("bootloader: cannot open UEFI firmware setup: {:?}", error);
                    if selected == FIRMWARE_ENTRY {
                        selected = DEFAULT_ENTRY;
                    }
                }
                firmware_setup = false;
                paused = true;
                redraw = true;
            }
            Some(Action::FirmwareSetup) => {}
            Some(Action::Ignore | Action::Select(_)) => {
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
    redraw_menu(selected, 0, firmware_setup);

    // Small pause so the user sees the confirmed selection.
    boot::stall(core::time::Duration::from_millis(500));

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
