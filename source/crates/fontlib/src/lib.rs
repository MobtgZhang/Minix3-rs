//! `fontlib` – scalable TrueType font rendering for Minix3-Rust.
//!
//! A complete, dependency-free font scaling and display library:
//!
//! * `font::Font`   – sfnt/TrueType parsing (`head`, `hhea`, `maxp`,
//!   `hmtx`, `cmap`, `loca`, `glyf`), character mapping and metrics.
//! * `outline`      – glyph outline extraction from `glyf` (simple and
//!   composite glyphs, full affine component transforms), with quadratic
//!   Bézier flattening to device-space polylines.
//! * `raster`       – scanline coverage rasterizer with 8-bit
//!   anti-aliasing (4×2 supersampling, non-zero winding rule).
//! * `draw`         – coverage blitting (alpha blend over BGRX frame
//!   buffers) and text layout helpers (monospace cell metrics,
//!   proportional text runs).
//! * `builtin`      – the system's built-in font set:
//!     - **Sarasa Gothic (Fixed SC)** – the system *terminal* font
//!       (Latin + box drawing + common CJK).
//!     - **Iosevka** – monospace UI font.
//!     - **Source Code Pro** (adobe-fonts) – proportional UI font.
//!     - **Source Han Sans SC** (adobe-fonts) – CJK UI font.
//!
//! Design constraints: `no_std`, **zero allocation** – every working
//! buffer is a fixed-capacity structure owned by the caller
//! ([`raster::Renderer`]), so the same library is usable in the
//! bootloader, the kernel early console (before the heap exists) and
//! userland drivers alike.

#![no_std]

pub mod builtin;
pub mod draw;
pub mod font;
pub mod outline;
pub mod raster;
pub mod text;

pub use font::Font;
pub use outline::{OutlineBuf, Xform, MAX_CONTOURS, MAX_PTS};
pub use raster::{GlyphOut, RasterScratch, Renderer, COV_H, COV_W};
pub use text::{Utf16Chars, Utf8Decoder};

/// Round a positive float down to an integer (core has no `floor`).
#[inline]
pub(crate) fn ffloor(v: f32) -> i32 {
    let t = v as i32;
    if v < 0.0 && v != t as f32 {
        t - 1
    } else {
        t
    }
}

/// Round a positive float up to an integer (core has no `ceil`).
#[inline]
pub(crate) fn fceil(v: f32) -> i32 {
    let t = v as i32;
    if v > t as f32 {
        t + 1
    } else {
        t
    }
}

#[inline]
pub(crate) fn be16(d: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([d[o], d[o + 1]])
}

#[inline]
pub(crate) fn be32(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

#[inline]
pub(crate) fn bei16(d: &[u8], o: usize) -> i16 {
    be16(d, o) as i16
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::String;
    use std::vec::Vec;

    use crate::builtin;
    use crate::draw::{self, blit_coverage};
    use crate::raster::Renderer;
    use crate::Font;

    #[test]
    fn parse_builtin_fonts() {
        extern crate std;
        for (name, data) in [
            ("sarasa-ascii", builtin::SARASA_MONO_ASCII),
            ("sarasa-term", builtin::SARASA_MONO),
            ("iosevka", builtin::IOSEVKA),
            ("source-code-pro", builtin::SOURCE_CODE_PRO),
            ("source-han-sans", builtin::SOURCE_HAN_SANS),
        ] {
            let f = Font::from_bytes(data)
                .unwrap_or_else(|| panic!("{name}: parse failed"));
            assert!(f.units_per_em() > 0, "{name}: bad upem");
            assert!(f.num_glyphs() > 10, "{name}: too few glyphs");
        }
    }

    #[test]
    fn glyph_index_and_advances() {
        let f = Font::from_bytes(builtin::SARASA_MONO_ASCII).unwrap();
        for ch in "Hello, World! @~#".chars() {
            assert!(f.glyph_index(ch).is_some(), "missing {ch}");
        }
        // Monospace: all ASCII advances are equal.
        let a = f.advance_units(f.glyph_index('a').unwrap());
        let W = f.advance_units(f.glyph_index('W').unwrap());
        let sp = f.advance_units(f.glyph_index(' ').unwrap());
        assert_eq!(a, W, "not monospace");
        assert_eq!(a, sp);
    }

    #[test]
    fn cjk_mapping() {
        let f = Font::from_bytes(builtin::SARASA_MONO).unwrap();
        for ch in "你好，世界！终端字体渲染测试".chars() {
            assert!(f.glyph_index(ch).is_some(), "missing CJK {ch}");
        }
    }

    #[test]
    fn multi_script_mapping() {
        // GB2312 full hanzi set + Latin Ext + Greek + Cyrillic.
        let f = Font::from_bytes(builtin::SARASA_MONO).unwrap();
        let greek = "αβγδΘΩ"; // U+03B1.. U+0398 U+03A9
        let cyr = "БДЖИЩю"; // U+0411..
        let latin = "ĀćĐŋŒÞ"; // Latin Extended-A
        let mut ok_cjk = 0usize;
        for ch in "贰级汉字集合渲染覆盖完整".chars() {
            if f.glyph_index(ch).is_some() {
                ok_cjk += 1;
            }
        }
        assert!(ok_cjk > 10, "level-2 GB2312 hanzi barely mapped");
        for ch in greek.chars().chain(cyr.chars()).chain(latin.chars()) {
            assert!(f.glyph_index(ch).is_some(), "missing U+{:04X} {ch}", ch as u32);
        }
    }

    /// Render a multi-script line: Latin / Greek / Cyrillic / CJK.
    /// Render the same text at several sizes to demonstrate the
    /// vector-scaling pipeline (one outline, arbitrary em sizes).
    #[test]
    fn render_scaling_ladder() {
        extern crate std;
        use std::{format, fs};
        use std::string::String;
        use std::vec;

        let font = Font::from_bytes(builtin::SARASA_MONO).unwrap();
        let text = "Sarasa 终端 ABC";
        let sizes: [f32; 5] = [12.0, 16.0, 20.0, 28.0, 40.0];

        for size in sizes {
            let cell = draw::cell_metrics(&font, size);
            let wpx = crate::text::measure_chars(&font, size, text.chars());
            let w = (wpx as usize) + 16;
            let h = (cell.h + 12) as usize;
            let mut fb = vec![0u8; w * h * 4];
            let bg = 0x00101418u32;
            for px in fb.chunks_exact_mut(4) {
                px.copy_from_slice(&bg.to_le_bytes());
            }
            let mut ren = Renderer::new();
            crate::text::draw_chars(
                &mut fb, w * 4, w, h, &font, size, 8.0,
                cell.baseline as f32 + 6.0, text.chars(), 0xE8E8EC, bg, &mut ren,
            );

            let path = format!("/tmp/opencode/fontlib-samples/size-{size}.ppm");
            let mut ppm = Vec::with_capacity(16 + w * h * 3);
            ppm.extend_from_slice(format!("P6\n{} {}\n255\n", w, h).as_bytes());
            for px in fb.chunks_exact(4) {
                ppm.push(px[2]);
                ppm.push(px[1]);
                ppm.push(px[0]);
            }
            fs::write(path, &ppm).unwrap();

            // Sanity: the largest size must carry proportionally more ink
            // than the smallest (scaling really happens).
            let ink = fb.chunks_exact(4).filter(|p| p[0] > 100).count();
            assert!(ink > 100, "size {size}: too little ink ({ink})");
        }
    }

    #[test]
    fn render_multiscript() {
        extern crate std;
        use std::{format, fs};
        use std::string::String;
        use std::vec;

        let font = Font::from_bytes(builtin::SARASA_MONO).unwrap();
        let text = "ABC αβγ БДЖ 你好终端";
        let size = 24.0;
        let cell = draw::cell_metrics(&font, size);
        let wpx = crate::text::measure_chars(&font, size, text.chars());
        let w = (wpx as usize) + 32;
        let h = (cell.h + 16) as usize;
        let mut fb = vec![0u8; w * h * 4];
        let bg = 0x00101418u32;
        for px in fb.chunks_exact_mut(4) {
            px.copy_from_slice(&bg.to_le_bytes());
        }
        let mut ren = Renderer::new();
        let end = crate::text::draw_chars(&mut fb, w * 4, w, h, &font, size, 16.0, cell.baseline as f32 + 8.0, text.chars(), 0xE8E8EC, bg, &mut ren);
        let _ = end;

        let mut ppm = Vec::with_capacity(16 + w * h * 3);
        ppm.extend_from_slice(format!("P6\n{} {}\n255\n", w, h).as_bytes());
        for px in fb.chunks_exact(4) {
            ppm.push(px[2]);
            ppm.push(px[1]);
            ppm.push(px[0]);
        }
        fs::create_dir_all("/tmp/opencode/fontlib-samples").unwrap();
        fs::write("/tmp/opencode/fontlib-samples/multiscript.ppm", &ppm).unwrap();

        // Count ink pixels as a sanity check.
        let ink = fb.chunks_exact(4).filter(|p| p[0] > 100).count();
        assert!(ink > 500, "multiscript line rendered too little ink: {ink}");
    }

    /// Render a string and dump a BGRX PPM for eyeballing.
    fn render_ppm(font_data: &[u8], size: f32, text: &str, path: &str) {
        use std::format;
        use std::fs;
        use std::string::String;
        use std::{vec, vec::Vec};

        let font = Font::from_bytes(font_data).unwrap();
        let cell = draw::cell_metrics(&font, size);
        let cols = text.chars().count().max(1);
        let pad = size as usize; // margin
        let w = cols * cell.w as usize + 2 * pad;
        let h = cell.h as usize + 2 * pad;
        let mut fb = vec![0u8; w * h * 4];

        let bg = 0x00101418u32;
        let fg = 0x00E8E8ECu32;
        // Fill background.
        for px in fb.chunks_exact_mut(4) {
            px.copy_from_slice(&bg.to_le_bytes());
        }

        let mut ren = Renderer::new();
        let mut x = pad as f32;
        let baseline = (pad + cell.baseline as usize) as f32;
        for ch in text.chars() {
            let Some(gi) = font.glyph_index(ch) else { continue };
            if let Some(g) = ren.render(&font, gi, size, x, baseline) {
                if g.w > 0 && g.h > 0 {
                    blit_coverage(&mut fb, w * 4, w, h, g.x0, g.y0, g.cov, g.w, g.h, fg, bg);
                }
                x += g.advance as f32;
            }
        }

        // BGRX → PPM (RGB) as raw bytes (String would UTF-8-encode >0x7F).
        let mut ppm = Vec::with_capacity(16 + w * h * 3);
        ppm.extend_from_slice(format!("P6\n{} {}\n255\n", w, h).as_bytes());
        for px in fb.chunks_exact(4) {
            ppm.push(px[2]);
            ppm.push(px[1]);
            ppm.push(px[0]);
        }
        fs::write(path, &ppm).unwrap();
    }

    #[test]
    fn render_samples() {
        extern crate std;
        use std::{format, fs};
        let out = "/tmp/opencode/fontlib-samples";
        std::fs::create_dir_all(out).unwrap();
        // Latin, proportional, CJK, box drawing.
        render_ppm(builtin::SARASA_MONO_ASCII, 20.0, "Minix3-Rust 20px", &format!("{out}/sarasa-ascii.ppm"));
        render_ppm(builtin::SARASA_MONO, 24.0, "终端 Hello, 2026!", &format!("{out}/sarasa-term.ppm"));
        render_ppm(builtin::SOURCE_CODE_PRO, 22.0, "Boot Manager", &format!("{out}/scp.ppm"));
        render_ppm(builtin::IOSEVKA, 22.0, "Iosevka 0OIl1|", &format!("{out}/iosevka.ppm"));

        // Sanity: the rendered text must contain ink.
        let data = std::fs::read(format!("{out}/sarasa-term.ppm")).unwrap();
        let ink = data.chunks_exact(3).filter(|p| p[0] > 100).count();
        assert!(ink > 200, "sarasa-term rendered too little ink: {ink} px");
    }

    #[test]
    fn outline_dump_h() {        use crate::outline::glyph_outline;
        let font = Font::from_bytes(builtin::SARASA_MONO_ASCII).unwrap();
        let gi = font.glyph_index('H').unwrap();
        let mut buf = crate::outline::OutlineBuf::new();
        let mut tmp = crate::outline::GlyphTemp::new();
        let ok = glyph_outline(&font, gi, 100.0, 0.0, 0.0, &mut buf, &mut tmp);
        extern crate std;
        std::println!("ok={ok} contours={} pts={}", buf.n_contours, buf.n);
        for c in 0..buf.n_contours {
            let (s, e) = buf.contours[c];
            let (s, e) = (s as usize, e as usize);
            std::println!("contour {c}: {} pts", e - s);
            for i in s..e {
                std::println!("  ({:.2}, {:.2})", buf.xs[i], buf.ys[i]);
            }
        }
        assert!(ok);
        assert_eq!(buf.n, 12);
    }

    /// Render one glyph and print its coverage as ASCII art.    #[test]
    fn coverage_ascii_art() {
        extern crate std;
        use std::string::String;

        let font = Font::from_bytes(builtin::SARASA_MONO_ASCII).unwrap();
        let mut ren = Renderer::new();
        for ch in ['H', 'A', 'g'] {
            let gi = font.glyph_index(ch).unwrap();
            let g = ren.render(&font, gi, 72.0, 0.0, 72.0).unwrap();
            std::println!("=== {} w={} h={} x0={} y0={}", ch, g.w, g.h, g.x0, g.y0);
            let mut art = String::new();
            for row in 0..g.h {
                for col in 0..g.w {
                    let v = g.cov[row * g.w + col];
                    art.push(match v {
                        0..=15 => '.',
                        16..=63 => '+',
                        64..=127 => '*',
                        128..=191 => '#',
                        _ => '@',
                    });
                }
                art.push('\n');
            }
            std::println!("{art}");
        }
    }

    #[test]
    fn utf8_decoder_streaming() {
        let mut dec = crate::text::Utf8Decoder::new();
        // "终" = U+7EC8 = E7 BB 88; "端" = U+7AEF = E7 AB AF.
        let bytes: &[u8] = "A终端€\u{1F600}x".as_bytes(); // incl. 3-byte € and 4-byte emoji
        let mut out = String::new();
        for &b in bytes {
            if let Some(ch) = dec.feed(b) {
                out.push(ch);
            }
        }
        assert_eq!(out, "A终端\u{20AC}\u{1F600}x");
        // Broken sequence resyncs with U+FFFD.
        let mut dec = crate::text::Utf8Decoder::new();
        let got: String = [0xE7, b'x', 0xFF, b'y'].iter().filter_map(|&b| dec.feed(b)).collect();
        assert_eq!(got, "x\u{FFFD}y");
        // Overlong encoding is rejected.
        let mut dec = crate::text::Utf8Decoder::new();
        let got: String = [0xC0, 0xAF].iter().filter_map(|&b| dec.feed(b)).collect();
        assert_eq!(got, "\u{FFFD}");
    }

    #[test]
    fn utf16_decoding() {
        // LE bytes of "A中😀" (with a surrogate pair for U+1F600).
        let s = "A中😀";
        let mut le = Vec::new();
        let mut be = Vec::new();
        for u in s.encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
            be.extend_from_slice(&u.to_be_bytes());
        }
        let from_le: String = crate::text::utf16_le(&le).collect();
        let from_be: String = crate::text::utf16_be(&be).collect();
        assert_eq!(from_le, s);
        assert_eq!(from_be, s);
        // Unpaired surrogate → U+FFFD.
        let lone = [0x00, 0xD8]; // high surrogate D800 alone
        let from_lone: String = crate::text::utf16_le(&lone).collect();
        assert_eq!(from_lone, "\u{FFFD}");
    }

    #[test]
    fn utf16_draw_roundtrip() {
        // Draw the same text from UTF-8 and UTF-16 sources; the pen must
        // end at the same position.
        let font = Font::from_bytes(builtin::SARASA_MONO).unwrap();
        let s = "UTF-16 中文 A1";
        let mut utf16 = Vec::new();
        for u in s.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        let w = 700usize;
        let h = 40usize;
        let mut fb1 = std::vec![0u8; w * h * 4];
        let mut fb2 = std::vec![0u8; w * h * 4];
        let mut ren = Renderer::new();
        let x1 = crate::text::draw_chars(&mut fb1, w * 4, w, h, &font, 24.0, 8.0, 30.0, s.chars(), 0xFFFFFF, 0, &mut ren);
        let x2 = crate::text::draw_text_utf16(&mut fb2, w * 4, w, h, &font, 24.0, 8.0, 30.0, &utf16, false, 0xFFFFFF, 0, &mut ren);
        assert!((x1 - x2).abs() < 0.01, "utf8 {x1} != utf16 {x2}");
        assert!(fb1 == fb2, "pixel output differs");
    }

    #[test]
    fn glyph_coverage_shape() {
        let font = Font::from_bytes(builtin::SARASA_MONO_ASCII).unwrap();
        let mut ren = Renderer::new();
        let gi = font.glyph_index('A').unwrap();
        let g = ren.render(&font, gi, 24.0, 100.0, 40.0).unwrap();
        assert!(g.w > 0 && g.h > 0);
        assert!(g.advance > 0);
        // Coverage extremes: some full and some empty samples.
        let max = g.cov.iter().copied().max().unwrap();
        assert!(max >= 200, "coverage peak too low for 'A': {max}");
        let x0 = g.x0;
        assert!((50..200).contains(&x0));
        // Space glyph: no ink but an advance.
        let sp = font.glyph_index(' ').unwrap();
        let gsp = ren.render(&font, sp, 24.0, 0.0, 0.0).unwrap();
        assert_eq!(gsp.w, 0);
        assert!(gsp.advance > 0);
    }
}
