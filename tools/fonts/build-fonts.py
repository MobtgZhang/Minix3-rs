#!/usr/bin/env python3
"""Build the system's built-in font assets for Minix3-Rust.

Downloads the upstream releases of the system fonts, subsets them to the
glyph ranges the system actually renders, converts CFF outlines to
TrueType glyf where necessary, and places compact .ttf files into
source/crates/fontlib/fonts/ for embedding via include_bytes!.

Fonts (upstream -> embedded):
  * be5invis/Sarasa-Gothic  -> SarasaFixedSC-Regular  (TERMINAL font;
        ASCII subset for the kernel console, Latin+box+CJK for the
        userspace terminal)
  * be5invis/Iosevka        -> Iosevka-Regular         (monospace UI)
  * adobe-fonts/source-code-pro -> SourceCodePro-Regular (boot menu UI)
  * adobe-fonts/source-han-sans -> SourceHanSansSC-Regular (CJK UI)

Usage: python3 tools/fonts/build-fonts.py [--download] [--workdir DIR]
"""

import argparse
import os
import subprocess
import sys
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
SOURCE = os.path.join(ROOT, "source")
OUT_DIR = os.path.join(SOURCE, "crates", "fontlib", "fonts")

WORK = os.environ.get("FONTS_WORKDIR", "/tmp/opencode/fonts-src")

# ─── glyph coverage ──────────────────────────────────────────────────────

ASCII_RANGE = "U+0020-007E"

# Wider Unicode coverage: Latin-1 supplement, Latin Extended-A, Greek,
# Cyrillic, dashes/quotes, currency symbols.
EXTRA_UNI = (
    "U+00A0-00FF,"
    "U+0100-017F,"
    "U+0370-03FF,"
    "U+0400-04FF,"
    "U+2010-2027,"
    "U+20A0-20BF,"
)

# Terminal/UI symbols: box drawing, block elements, arrows, misc.
SYMBOLS = (
    "U+00A0,U+00B7,U+2022,U+2026,U+2190-2199,U+219D,U+21A9,U+21AA,"
    "U+23CE,U+2500-257F,U+2580-259F,U+25A0-25FF,U+2713,U+2717,U+3010,U+3011"
)

# CJK: full GB2312 hanzi set (levels 1+2, 6765 chars) plus CJK punctuation.
def cjk_unicodes() -> str:
    codes = set()
    # GB2312 area 1-2: punctuation; areas 16-87: level-1 and level-2 hanzi.
    for row in list(range(0xA1, 0xAA)) + list(range(0xB0, 0xF8)):
        for col in range(0xA1, 0xFF):
            try:
                ch = bytes([row, col]).decode("gb2312")
            except UnicodeDecodeError:
                continue
            cp = ord(ch)
            if 0x3000 <= cp <= 0x9FFF:
                codes.add(cp)
    codes |= set(range(0x3000, 0x3040))  # CJK punctuation
    codes |= set(range(0xFF00, 0xFFEF))  # fullwidth forms
    codes = sorted(codes)
    # Compress into ranges for pyftsubset --unicodes.
    out, start, prev = [], None, None
    for c in codes:
        if start is None:
            start = prev = c
        elif c == prev + 1:
            prev = c
        else:
            out.append(f"U+{start:04X}-{prev:04X}" if prev > start else f"U+{start:04X}")
            start = prev = c
    if start is not None:
        out.append(f"U+{start:04X}-{prev:04X}" if prev > start else f"U+{start:04X}")
    return ",".join(out)


SARASA_URL = ("https://github.com/be5invis/Sarasa-Gothic/releases/"
              "download/v1.0.43/SarasaFixed-TTF-Unhinted-1.0.43.7z")
IOSEVKA_URL = ("https://github.com/be5invis/Iosevka/releases/"
               "download/v34.9.1/PkgTTF-Unhinted-Iosevka-34.9.1.zip")
SCP_URL = ("https://github.com/adobe-fonts/source-code-pro/releases/"
           "download/2.042R-u%2F1.062R-i%2F1.026R-vf/"
           "TTF-source-code-pro-2.042R-u_1.062R-i.zip")
SHAN_URL = ("https://github.com/adobe-fonts/source-han-sans/releases/"
            "download/2.005R/09_SourceHanSansSC.zip")


def sh(cmd: list, **kw) -> str:
    print("    $", " ".join(cmd))
    r = subprocess.run(cmd, capture_output=True, text=True, **kw)
    if r.returncode != 0:
        sys.stderr.write(r.stdout[-3000:] + r.stderr[-3000:])
        raise SystemExit(f"command failed: {cmd[0]}")
    return r.stdout


def sh_quiet(cmd: list):
    r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if r.returncode != 0:
        raise SystemExit(f"command failed: {' '.join(cmd)}")


def download(url: str, path: str):
    if os.path.exists(path) and os.path.getsize(path) > 0:
        print(f"    cached: {path}")
        return
    print(f"    downloading {url}")
    urllib.request.urlretrieve(url, path + ".part")
    os.replace(path + ".part", path)


def subset(src: str, dst: str, unicodes: str) -> int:
    """Subset a TTF/OTF, then ensure glyf outlines; returns file size."""
    tmp = dst + ".tmp.ttf"
    sh(["pyftsubset", src,
        f"--unicodes={unicodes}",
        f"--output-file={tmp}",
        "--no-hinting",
        "--desubroutinize",           # harmless for TTF; needed for CFF
        "--name-IDs=1,2",
        "--layout-features=",
        "--glyph-names",
        "--notdef-outline"])
    # Normalize to TrueType glyf outlines (convert CFF if present).
    if not is_truetype(tmp):
        convert_to_ttf(tmp, dst)
    else:
        os.replace(tmp, dst)
    if os.path.exists(tmp):
        os.remove(tmp)
    return os.path.getsize(dst)


def is_truetype(path: str) -> bool:
    with open(path, "rb") as f:
        tag = f.read(4)
    return tag in (b"\x00\x01\x00\x00", b"true")


def convert_to_ttf(src: str, dst: str):
    """Convert a (subsetted) CFF font to TrueType glyf outlines via cu2qu."""
    from fontTools.ttLib import TTFont, newTable
    from fontTools.pens.ttGlyphPen import TTGlyphPen
    from fontTools.pens.cu2quPen import Cu2QuPen

    font = TTFont(src)
    glyph_set = font.getGlyphSet()
    glyph_order = font.getGlyphOrder()
    glyf = newTable("glyf")
    glyf.glyphOrder = glyph_order
    glyf.glyphs = {}
    max_err = 1.0
    for name in glyph_order:
        pen = TTGlyphPen(glyph_set)
        cu2qu = Cu2QuPen(pen, max_err, reverse_direction=True)
        glyph_set[name].draw(cu2qu)
        glyf.glyphs[name] = pen.glyph()
    for g in glyf.glyphs.values():
        g.compile(glyf)

    font["glyf"] = glyf
    loca = newTable("loca")
    font["loca"] = loca
    maxp = font["maxp"]
    maxp.tableVersion = 0x00010000
    maxp.maxZones = 1
    maxp.maxTwilightPoints = 0
    maxp.maxStorage = 0
    maxp.maxFunctionDefs = 0
    maxp.maxStackSize = 0
    maxp.maxSizeOfInstructions = 0
    maxp.maxComponentElements = max(
        (len(getattr(g, "components", ())) for g in glyf.glyphs.values()),
        default=0,
    )
    maxp.maxComponentDepth = 1 if maxp.maxComponentElements else 0
    # Fill every remaining version-1.0 field the packer expects.
    from fontTools.ttLib.tables._m_a_x_p import maxpFormat_1_0_add
    import fontTools.misc.sstruct as _sstruct
    for _f in _sstruct.getformat(maxpFormat_1_0_add)[1]:
        if not hasattr(maxp, _f):
            setattr(maxp, _f, 0)
    head = font["head"]
    head.glyphDataFormat = 0
    head.indexToLocFormat = 1  # recomputed on compile anyway
    if "CFF " in font:
        del font["CFF "]
    if "VORG" in font:
        del font["VORG"]
    font.sfntVersion = "\x00\x01\x00\x00"
    font.save(dst)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--download", action="store_true",
                    help="download sources if missing")
    ap.add_argument("--workdir", default=WORK)
    args = ap.parse_args()
    work = args.workdir
    os.makedirs(work, exist_ok=True)
    os.makedirs(OUT_DIR, exist_ok=True)

    jobs = []

    # ── Sarasa Fixed SC (terminal font) ─────────────────────────────
    sarasa_ttf = os.path.join(work, "sarasa", "SarasaFixedSC-Regular.ttf")
    def get_sarasa():
        if os.path.exists(sarasa_ttf):
            return
        arc = os.path.join(work, "sarasa.7z")
        if args.download or not os.path.exists(arc):
            download(SARASA_URL, arc)
        print("    extracting SarasaFixedSC-Regular.ttf ...")
        sh_quiet(["7z", "e", "-y", f"-o{os.path.join(work, 'sarasa')}",
                  arc, "SarasaFixedSC-Regular.ttf"])
    jobs.append(("SarasaFixedSC (terminal)", get_sarasa, sarasa_ttf, [
        ("SarasaFixedSC-Regular.ascii.ttf", f"{ASCII_RANGE}"),
        ("SarasaFixedSC-Regular.term.ttf",
         f"{ASCII_RANGE},{EXTRA_UNI}{SYMBOLS},{cjk_unicodes()}"),
    ]))

    # ── Iosevka (monospace UI) ──────────────────────────────────────
    iosevka_ttf = os.path.join(work, "iosevka", "Iosevka-Regular.ttf")
    def get_iosevka():
        if os.path.exists(iosevka_ttf):
            return
        arc = os.path.join(work, "iosevka.zip")
        if args.download or not os.path.exists(arc):
            download(IOSEVKA_URL, arc)
        print("    extracting Iosevka-Regular.ttf ...")
        sh_quiet(["unzip", "-o", "-q", arc, "Iosevka-Regular.ttf",
                  "-d", os.path.join(work, "iosevka")])
    jobs.append(("Iosevka", get_iosevka, iosevka_ttf, [
        ("Iosevka-Regular.mono.ttf", f"{ASCII_RANGE},{EXTRA_UNI}{SYMBOLS}"),
    ]))

    # ── Source Code Pro (Adobe, boot menu UI) ───────────────────────
    scp_ttf = os.path.join(work, "scp", "TTF", "SourceCodePro-Regular.ttf")
    def get_scp():
        if os.path.exists(scp_ttf):
            return
        arc = os.path.join(work, "scp.zip")
        if args.download or not os.path.exists(arc):
            download(SCP_URL, arc)
        print("    extracting SourceCodePro-Regular.ttf ...")
        sh_quiet(["unzip", "-o", "-q", arc, "-d", os.path.join(work, "scp")])
    jobs.append(("SourceCodePro (Adobe UI)", get_scp, scp_ttf, [
        ("SourceCodePro-Regular.ui.ttf", f"{ASCII_RANGE},{EXTRA_UNI}{SYMBOLS}"),
    ]))

    # ── Source Han Sans SC (Adobe, CJK UI) ──────────────────────────
    shan_otf = os.path.join(work, "shan", "OTF", "SimplifiedChinese",
                            "SourceHanSansSC-Regular.otf")
    def get_shan():
        if os.path.exists(shan_otf):
            return
        arc = os.path.join(work, "shan.zip")
        if args.download or not os.path.exists(arc):
            download(SHAN_URL, arc)
        print("    extracting SourceHanSansSC-Regular.otf ...")
        sh_quiet(["unzip", "-o", "-q", arc,
                  "OTF/SimplifiedChinese/SourceHanSansSC-Regular.otf",
                  "-d", os.path.join(work, "shan")])
    jobs.append(("SourceHanSansSC (Adobe CJK UI)", get_shan, shan_otf, [
        ("SourceHanSansSC-Regular.ui.ttf",
         f"{ASCII_RANGE},{EXTRA_UNI}{SYMBOLS},{cjk_unicodes()}"),
    ]))

    results = []
    for title, getter, src, outs in jobs:
        print(f"== {title}")
        try:
            getter()
        except SystemExit as e:
            print(f"    !! source unavailable: {e}; skipping {title}")
            continue
        for out_name, unicodes in outs:
            dst = os.path.join(OUT_DIR, out_name)
            size = subset(src, dst, unicodes)
            print(f"    {out_name}: {size/1024:.1f} KiB")
            results.append((dst, size))

    # Verify every produced file parses with the same table set the
    # Rust parser expects.
    verify()
    print(f"\nOK: {len(results)} font assets in {OUT_DIR}")
    return 0


def verify():
    from fontTools.ttLib import TTFont
    for f in sorted(os.listdir(OUT_DIR)):
        p = os.path.join(OUT_DIR, f)
        font = TTFont(p)
        need = ["head", "hhea", "maxp", "hmtx", "cmap", "loca", "glyf"]
        missing = [t for t in need if t not in font]
        if missing:
            raise SystemExit(f"{f}: missing tables {missing}")
        n_glyphs = font["maxp"].numGlyphs
        print(f"    verify {f}: glyf OK, {n_glyphs} glyphs, "
              f"{os.path.getsize(p)/1024:.1f} KiB")


if __name__ == "__main__":
    sys.exit(main())
