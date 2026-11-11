//! The system's built-in font set (subsetted at build time by
//! `tools/fonts/build-fonts.py` from upstream releases):
//!
//! * **Sarasa Gothic / Fixed SC** (be5invis/Sarasa-Gothic) — the system
//!   *terminal* font: Iosevka-derived Latin + Source Han CJK.
//!   `SARASA_MONO` covers Latin + box drawing + common CJK;
//!   `SARASA_MONO_ASCII` is the compact Latin-only variant used by the
//!   kernel's early console.
//! * **Iosevka** (be5invis/Iosevka) — monospace UI font.
//! * **Source Code Pro** (adobe-fonts) — proportional UI font (boot menu).
//! * **Source Han Sans SC** (adobe-fonts) — proportional CJK UI font.

/// Sarasa Fixed SC, ASCII subset (compact; kernel early console).
pub const SARASA_MONO_ASCII: &[u8] =
    include_bytes!("../fonts/SarasaFixedSC-Regular.ascii.ttf");

/// Sarasa Fixed SC, terminal subset (Latin + box drawing + common CJK).
pub const SARASA_MONO: &[u8] = include_bytes!("../fonts/SarasaFixedSC-Regular.term.ttf");

/// Iosevka, monospace subset (Latin + box drawing).
pub const IOSEVKA: &[u8] = include_bytes!("../fonts/Iosevka-Regular.mono.ttf");

/// Source Code Pro (Adobe), proportional UI subset (boot menu).
pub const SOURCE_CODE_PRO: &[u8] = include_bytes!("../fonts/SourceCodePro-Regular.ui.ttf");

/// Source Han Sans SC (Adobe), proportional CJK UI subset.
pub const SOURCE_HAN_SANS: &[u8] = include_bytes!("../fonts/SourceHanSansSC-Regular.ui.ttf");
