#!/usr/bin/env python3
"""Build the monochrome README artwork for Seshat Archive.

Pure standard library. The logo PNGs are embedded so the SVGs render
correctly when GitHub serves them as images.
"""
from __future__ import annotations

import base64
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
OUT = ASSETS / "readme"

BG = "#0b0b0b"
PANEL = "#101010"
PANEL_2 = "#141414"
LINE = "#242424"
INK = "#f2f2f2"
MUTED = "#8a8a8a"
DIM = "#5c5c5c"
UI = "Segoe UI, Inter, -apple-system, Helvetica Neue, Arial, sans-serif"
MONO = "Cascadia Mono, SFMono-Regular, Consolas, monospace"


def b64(path: pathlib.Path) -> str:
    return base64.b64encode(path.read_bytes()).decode("ascii")


LOGO_STAR = b64(ASSETS / "logo_star.png")
LOGO_FULL = b64(ASSETS / "logo_full.png")
LOGO_ASCII = b64(ASSETS / "seshat_ascii_symbol.png")


def esc(value: object) -> str:
    return str(value).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def txt(x, y, value, size=15, fill=INK, weight=400, anchor="start", mono=False,
        tracking=None, opacity=None):
    attrs = [
        f'x="{x}"', f'y="{y}"', f'fill="{fill}"',
        f'font-family="{MONO if mono else UI}"', f'font-size="{size}"',
    ]
    if weight != 400:
        attrs.append(f'font-weight="{weight}"')
    if anchor != "start":
        attrs.append(f'text-anchor="{anchor}"')
    if tracking is not None:
        attrs.append(f'letter-spacing="{tracking}"')
    if opacity is not None:
        attrs.append(f'opacity="{opacity}"')
    return f'<text {" ".join(attrs)}>{esc(value)}</text>'


def panel(x, y, w, h, r=10, fill=PANEL, stroke=LINE):
    return (f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" '
            f'fill="{fill}" stroke="{stroke}"/>')


def pixel_star(cx, cy, unit=7, fill="#ededed", opacity=1.0):
    """Small blocky star built from squares, matching the pixel mark."""
    cells = [
        (0, -2), (0, -1), (-1, -1), (1, -1), (-2, -1), (2, -1),
        (-2, 0), (-1, 0), (0, 0), (1, 0), (2, 0),
        (-2, 1), (-1, 1), (0, 1), (1, 1), (2, 1),
        (-1, 2), (0, 2), (1, 2), (0, 3),
    ]
    rects = "".join(
        f'<rect x="{cx + (gx - 0.5) * unit:.1f}" y="{cy + (gy - 0.5) * unit:.1f}" '
        f'width="{unit}" height="{unit}" fill="{fill}"/>'
        for gx, gy in cells
    )
    return f'<g opacity="{opacity}">{rects}</g>'


def hero() -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="480" viewBox="0 0 1600 480" role="img" aria-labelledby="title desc">
  <title id="title">Seshat Archive</title>
  <desc id="desc">Monochrome hero banner with the pixel star mark, name, and native archive tagline.</desc>
  <defs>
    <radialGradient id="glow" cx="50%" cy="50%" r="50%">
      <stop offset="0" stop-color="#ffffff" stop-opacity="0.10"/>
      <stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="edge" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#ffffff" stop-opacity="0.5"/>
      <stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
    </linearGradient>
    <pattern id="grid" width="40" height="40" patternUnits="userSpaceOnUse">
      <path d="M40 0H0V40" fill="none" stroke="#191919"/>
    </pattern>
  </defs>

  <rect width="1600" height="480" fill="{BG}"/>
  <rect width="1600" height="480" fill="url(#grid)"/>
  <ellipse cx="1280" cy="230" rx="380" ry="270" fill="url(#glow)"/>

  <g fill="none" stroke="#242424">
    <circle cx="1290" cy="235" r="80"/>
    <circle cx="1290" cy="235" r="136"/>
    <circle cx="1290" cy="235" r="192"/>
    <circle cx="1290" cy="235" r="248"/>
  </g>
  {pixel_star(1290, 235, 16, "#ffffff", 0.10)}

  <image href="data:image/png;base64,{LOGO_STAR}" x="64" y="116" width="250" height="250" preserveAspectRatio="xMidYMid meet"/>

  {txt(372, 208, "SESHAT", 100, INK, 600, tracking=14)}
  {txt(378, 256, "ARCHIVE", 26, "#bdbdbd", 500, tracking=15)}
  {txt(380, 315, "Your Patreon library — downloaded, archived,", 18, "#c9c9c9")}
  {txt(380, 341, "and played natively.", 18, "#c9c9c9")}

  {txt(378, 424, "RUST / EGUI / LIBMPV", 11, "#6f6f6f", mono=True, tracking=2)}
  {txt(1520, 52, "IDEVSLOP / OS", 12, "#6f6f6f", anchor="end", mono=True, tracking=2)}
  {txt(1520, 74, "NATIVE / WINDOWS", 11, "#454545", anchor="end", mono=True, tracking=2)}
  {txt(1520, 438, "V0.1.0", 11, "#3f3f3f", anchor="end", mono=True, tracking=2)}

  <path d="M0 479H1600" stroke="#232323"/>
  <path d="M0 0H360" stroke="url(#edge)" stroke-width="2"/>
</svg>
'''


def section(number: str, label: str, note: str) -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="108" viewBox="0 0 1200 108" role="img" aria-label="{esc(label)}">
  <rect width="1200" height="108" fill="{BG}"/>
  <rect x="48" y="30" width="48" height="48" rx="4" fill="none" stroke="#3a3a3a"/>
  {txt(72, 62, number, 15, "#bdbdbd", anchor="middle", mono=True, tracking=1)}
  {txt(120, 64, label, 26, INK, 600, tracking=7)}
  {txt(1152, 60, note, 10, "#5a5a5a", anchor="end", mono=True, tracking=1.5)}
  <path d="M48 94H1152" stroke="{LINE}"/>
</svg>
'''


def features() -> str:
    cards = [
        ("01", "NATIVE GALLERY", "Channels, banners, cards, search, filters and sorting — drawn natively."),
        ("02", "PATREON INGEST", "Paste a creator or post URL. Seshat pulls metadata and media into the archive."),
        ("03", "HLS → MP4", "Temporary streams become permanent MP4s, with subtitles when FFmpeg is available."),
        ("04", "IN-APP PLAYER", "libmpv playback with hover controls, seek preview, volume, captions and fullscreen."),
        ("05", "AUTO CATEGORIES", "Recurring title tags become filters, discovered from the archive itself."),
        ("06", "GUIDED TOUR", "Seven steps through channels, downloads, settings and playback — replay anytime."),
        ("07", "THEMES + ACCENTS", "Dark or light, with ten accent colors. Every choice is saved automatically."),
        ("08", "LOCAL-FIRST", "Cookies, tools, cache and settings stay under %APPDATA%. Nothing is uploaded."),
    ]
    parts = [f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="760" viewBox="0 0 1200 760" role="img" aria-labelledby="title desc">
  <title id="title">Features</title>
  <desc id="desc">Eight feature cards for Seshat Archive.</desc>
  <rect width="1200" height="760" rx="16" fill="{BG}" stroke="{LINE}"/>
  {txt(48, 60, "EVERYTHING IN THE WINDOW", 22, INK, 600, tracking=6)}
  {txt(48, 86, "One local app for the whole archive — ingest, browse, play, and maintain.", 13, MUTED)}
  {txt(1152, 60, "08 / MODULES", 10, DIM, anchor="end", mono=True, tracking=2)}
  <path d="M48 106H1152" stroke="{LINE}"/>''']
    for index, (num, title, body) in enumerate(cards):
        col = index % 4
        row = index // 4
        x = 48 + col * 282
        y = 128 + row * 300
        parts.append(panel(x, y, 262, 272, 10))
        parts.append(txt(x + 20, y + 34, num, 10, "#5f5f5f", mono=True, tracking=2))
        parts.append(f'<path d="M{x + 20} {y + 46}H{x + 52}" stroke="#4a4a4a" stroke-width="2"/>')
        parts.append(txt(x + 20, y + 84, title, 14, INK, 600, tracking=1.5))
        words = body.split()
        line = ""
        lines = []
        for word in words:
            candidate = f"{line} {word}".strip()
            if len(candidate) > 30:
                lines.append(line)
                line = word
            else:
                line = candidate
        if line:
            lines.append(line)
        for li, content in enumerate(lines[:4]):
            parts.append(txt(x + 20, y + 114 + li * 20, content, 11, "#a8a8a8"))
        parts.append(pixel_star(x + 228, y + 40, 4, "#4a4a4a", 0.9))
    parts.append("</svg>\n")
    return "".join(parts)


def pipeline() -> str:
    boxes = [
        (48, 132, "PATREON URL", "creator or post"),
        (320, 132, "HEADLESS SIGN-IN", "saved Chrome profile"),
        (592, 132, "PATREON DOWNLOADER", "metadata + media"),
        (864, 132, "HLS STREAMS", "temporary segments"),
        (864, 326, "FFMPEG", "HLS → MP4 + subs"),
        (592, 326, "ARCHIVE FOLDER", "page_*.json + media"),
        (320, 326, "CATALOG", "channels + posts"),
        (48, 326, "EGUI + LIBMPV", "browse and play"),
    ]
    parts = [f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="520" viewBox="0 0 1200 520" role="img" aria-labelledby="title desc">
  <title id="title">From URL to frame</title>
  <desc id="desc">Pipeline from a Patreon URL through the downloader and FFmpeg into the archive and player.</desc>
  <rect width="1200" height="520" rx="16" fill="{BG}" stroke="{LINE}"/>
  {txt(48, 60, "FROM URL TO FRAME", 22, INK, 600, tracking=6)}
  {txt(48, 86, "Ingest once, then browse and play entirely from disk.", 13, MUTED)}
  {txt(1152, 60, "PIPELINE / LOCAL", 10, DIM, anchor="end", mono=True, tracking=2)}
  <path d="M48 106H1152" stroke="{LINE}"/>''']
    for x, y, title, sub in boxes:
        parts.append(panel(x, y, 220, 96, 8))
        parts.append(txt(x + 18, y + 40, title, 11, INK, 600, tracking=1.5))
        parts.append(txt(x + 18, y + 63, sub, 10, "#7a7a7a"))
    # Row 1 arrows run left-to-right.
    for x in (48, 320, 592):
        parts.append(f'<path d="M{x + 220} 180H{x + 272}" fill="none" stroke="#4a4a4a" stroke-width="2"/>')
        parts.append(f'<path d="M{x + 272} 180l-7 -4v8z" fill="#4a4a4a"/>')
    # Connector from HLS down to FFmpeg.
    parts.append('<path d="M974 228V318" fill="none" stroke="#4a4a4a" stroke-width="2"/>')
    parts.append('<path d="M974 318l-4 -7h8z" fill="#4a4a4a"/>')
    # Row 2 arrows run right-to-left.
    for x in (592, 320, 48):
        parts.append(f'<path d="M{x + 272} 374H{x + 220}" fill="none" stroke="#4a4a4a" stroke-width="2"/>')
        parts.append(f'<path d="M{x + 220} 374l7 -4v8z" fill="#4a4a4a"/>')
    parts.append(txt(48, 474, "OPTIONAL", 9, "#5a5a5a", mono=True, tracking=2))
    parts.append(txt(108, 474, "sign-in, FFmpeg conversion, and libmpv are optional; the catalog still reads without them.", 11, "#6f6f6f"))
    parts.append("</svg>\n")
    return "".join(parts)


def source_map() -> str:
    modules = [
        ("main.rs", 6456),
        ("catalog.rs", 943),
        ("downloader.rs", 903),
        ("video.rs", 520),
        ("browser.rs", 432),
        ("player.rs", 181),
        ("model.rs", 133),
    ]
    total = sum(value for _, value in modules)
    peak = max(value for _, value in modules)
    parts = [f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="500" viewBox="0 0 1200 500" role="img" aria-labelledby="title desc">
  <title id="title">Source map</title>
  <desc id="desc">{total:,} lines of Rust across seven modules.</desc>
  <rect width="1200" height="500" rx="16" fill="{BG}" stroke="{LINE}"/>
  {txt(48, 60, "SOURCE MAP", 22, INK, 600, tracking=6)}
  {txt(48, 86, f"{total:,} lines of Rust across seven modules.", 13, MUTED)}
  {txt(1152, 60, "RUST 2024", 10, DIM, anchor="end", mono=True, tracking=2)}
  <path d="M48 106H1152" stroke="{LINE}"/>''']
    shades = ["#ededed", "#cfcfcf", "#b0b0b0", "#8f8f8f", "#707070", "#555555", "#3f3f3f"]
    for index, (name, value) in enumerate(modules):
        y = 132 + index * 44
        width = round(value / peak * 690)
        parts.append(txt(48, y + 18, name, 12, "#c8c8c8", mono=True))
        parts.append(f'<rect x="200" y="{y}" width="{width}" height="26" rx="3" fill="{shades[index]}"/>')
        parts.append(txt(200 + width + 14, y + 18, f"{value:,}", 11, "#8a8a8a", mono=True))
        parts.append(txt(1152, y + 18, f"{value / total * 100:.1f}%", 10, "#4f4f4f", anchor="end", mono=True))
    parts.append("</svg>\n")
    return "".join(parts)


def logo_sheet() -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="520" viewBox="0 0 1200 520" role="img" aria-labelledby="title desc">
  <title id="title">The mark</title>
  <desc id="desc">Three logo variants: full lockup, pixel star, and ASCII symbol.</desc>
  <rect width="1200" height="520" rx="16" fill="{BG}" stroke="{LINE}"/>
  {txt(48, 60, "THE MARK", 22, INK, 600, tracking=6)}
  {txt(48, 86, "The Seal of Seshat — a pixel star in a bracket frame, stamped [R] and [01].", 13, MUTED)}
  {txt(1152, 60, "IDEVSLOP / OS", 10, DIM, anchor="end", mono=True, tracking=2)}
  <path d="M48 106H1152" stroke="{LINE}"/>

  <rect x="48" y="132" width="340" height="300" rx="10" fill="{PANEL}" stroke="{LINE}"/>
  <image href="data:image/png;base64,{LOGO_FULL}" x="108" y="148" width="220" height="220" preserveAspectRatio="xMidYMid meet"/>
  {txt(218, 400, "FULL LOCKUP", 10, "#8a8a8a", anchor="middle", mono=True, tracking=2)}

  <rect x="430" y="132" width="340" height="300" rx="10" fill="{PANEL}" stroke="{LINE}"/>
  <image href="data:image/png;base64,{LOGO_STAR}" x="500" y="156" width="200" height="200" preserveAspectRatio="xMidYMid meet"/>
  {txt(600, 400, "STAR / APP ICON", 10, "#8a8a8a", anchor="middle", mono=True, tracking=2)}

  <rect x="812" y="132" width="340" height="300" rx="10" fill="{PANEL}" stroke="{LINE}"/>
  <image href="data:image/png;base64,{LOGO_ASCII}" x="882" y="156" width="200" height="200" preserveAspectRatio="xMidYMid meet"/>
  {txt(982, 400, "ASCII SYMBOL", 10, "#8a8a8a", anchor="middle", mono=True, tracking=2)}

  {txt(48, 482, "SAME GLYPH AT THREE SCALES · PNG EXPORTS LIVE IN assets/", 9, "#4f4f4f", mono=True, tracking=1.5)}
</svg>
'''


def setup() -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="540" viewBox="0 0 1200 540" role="img" aria-labelledby="title desc">
  <title id="title">Setup</title>
  <desc id="desc">Requirements, installed tools, and optional components.</desc>
  <rect width="1200" height="540" rx="16" fill="{BG}" stroke="{LINE}"/>
  {txt(48, 60, "SETUP", 22, INK, 600, tracking=6)}
  {txt(48, 86, "A small Windows install, then everything else happens inside the app.", 13, MUTED)}
  {txt(1152, 60, "WINDOWS 10 / 11", 10, DIM, anchor="end", mono=True, tracking=2)}
  <path d="M48 106H1152" stroke="{LINE}"/>

  <rect x="48" y="132" width="352" height="300" rx="10" fill="{PANEL}" stroke="{LINE}"/>
  {txt(68, 168, "REQUIREMENTS", 12, INK, 600, tracking=2)}
  {txt(68, 204, "Windows 10 / 11", 12, "#c9c9c9")}
  {txt(68, 230, "Rust 1.95+ (built with 1.99)", 12, "#c9c9c9")}
  {txt(68, 256, "A Patreon account for new downloads", 12, "#c9c9c9")}
  {txt(68, 282, "Internet access on first ingest", 12, "#c9c9c9")}
  {txt(68, 330, "The gallery reads offline.", 11, "#7a7a7a")}
  {txt(68, 350, "Only downloads need the network.", 11, "#7a7a7a")}

  <rect x="424" y="132" width="352" height="300" rx="10" fill="{PANEL}" stroke="{LINE}"/>
  {txt(444, 168, "SESHAT INSTALLS", 12, INK, 600, tracking=2)}
  {txt(444, 204, "PatreonDownloader", 12, "#c9c9c9")}
  {txt(444, 230, "FFmpeg", 12, "#c9c9c9")}
  {txt(444, 256, "A saved Chrome session", 12, "#c9c9c9")}
  {txt(444, 304, "Managed from Download > Setup & tools.", 11, "#7a7a7a")}
  {txt(444, 324, "No global installs are required.", 11, "#7a7a7a")}

  <rect x="800" y="132" width="352" height="300" rx="10" fill="{PANEL}" stroke="{LINE}"/>
  {txt(820, 168, "OPTIONAL", 12, INK, 600, tracking=2)}
  {txt(820, 204, "libmpv-2.dll", 12, "#c9c9c9")}
  {txt(820, 230, "for in-app playback", 11, "#7a7a7a")}
  {txt(820, 262, "mpv / ffplay / VLC", 12, "#c9c9c9")}
  {txt(820, 288, "for external playback", 11, "#7a7a7a")}
  {txt(820, 320, "FFmpeg", 12, "#c9c9c9")}
  {txt(820, 346, "for HLS to MP4 conversion", 11, "#7a7a7a")}

  {txt(48, 494, "SETTINGS, TOOLS AND COOKIES LIVE UNDER %APPDATA%\\\\SESHATARCHIVE", 9, "#4f4f4f", mono=True, tracking=1.5)}
</svg>
'''


def player() -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="360" viewBox="0 0 1200 360" role="img" aria-labelledby="title desc">
  <title id="title">In-app playback</title>
  <desc id="desc">A playback stage with hover controls, seek preview, volume, captions and fullscreen.</desc>
  <rect width="1200" height="360" rx="16" fill="{BG}" stroke="{LINE}"/>
  {txt(48, 60, "IN-APP PLAYBACK", 22, INK, 600, tracking=6)}
  {txt(48, 86, "libmpv renders inside the window; external players remain a fallback.", 13, MUTED)}
  {txt(1152, 60, "LIBMPV / OPTIONAL", 10, DIM, anchor="end", mono=True, tracking=2)}
  <path d="M48 106H1152" stroke="{LINE}"/>

  <rect x="48" y="128" width="1104" height="180" rx="8" fill="#0d0d0d" stroke="#2c2c2c"/>
  {pixel_star(600, 205, 9, "#ffffff", 0.12)}
  <circle cx="600" cy="205" r="34" fill="#f2f2f2"/>
  <path d="M591 190l28 15-28 15z" fill="#0b0b0b"/>

  <rect x="76" y="278" width="1048" height="4" rx="2" fill="#2e2e2e"/>
  <rect x="76" y="278" width="360" height="4" rx="2" fill="#d8d8d8"/>
  <circle cx="436" cy="280" r="7" fill="#f2f2f2"/>
  {txt(76, 296, "00:00", 9, "#6f6f6f", mono=True)}
  {txt(1124, 296, "20:40", 9, "#6f6f6f", anchor="end", mono=True)}
  {txt(560, 296, "SEEK PREVIEW", 9, "#4f4f4f", anchor="middle", mono=True, tracking=1.5)}

  {txt(48, 338, "HOVER CONTROLS · PLAY / PAUSE · VOLUME · CAPTIONS · FULLSCREEN", 9, "#4f4f4f", mono=True, tracking=1.5)}
</svg>
'''


def divider() -> str:
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="48" viewBox="0 0 1200 48" role="img" aria-label="Divider">
  <path d="M0 24H540" stroke="#333333"/>
  <path d="M660 24H1200" stroke="#333333"/>
  <rect x="584" y="8" width="32" height="32" rx="4" fill="none" stroke="#404040"/>
  {pixel_star(600, 24, 3, "#d8d8d8", 0.9)}
</svg>
'''


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    outputs = {
        "hero.svg": hero(),
        "features.svg": features(),
        "pipeline.svg": pipeline(),
        "source-map.svg": source_map(),
        "logo-sheet.svg": logo_sheet(),
        "setup.svg": setup(),
        "player.svg": player(),
        "divider.svg": divider(),
        "sec-01.svg": section("01", "LIBRARY", "READ / FILTER / SORT"),
        "sec-02.svg": section("02", "INGEST", "URL / SIGN-IN / DOWNLOAD"),
        "sec-03.svg": section("03", "PLAYBACK", "EMBEDDED / EXTERNAL"),
        "sec-04.svg": section("04", "IDENTITY", "MARK / ICON / ASCII"),
        "sec-05.svg": section("05", "BUILD", "RUST / WINDOWS"),
    }
    for name, content in outputs.items():
        (OUT / name).write_text(content, encoding="utf-8", newline="\n")
        print(f"wrote assets/readme/{name}")


if __name__ == "__main__":
    main()
