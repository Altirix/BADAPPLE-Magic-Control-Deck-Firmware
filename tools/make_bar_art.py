#!/usr/bin/env python3
"""Draws the Touch Bar's letters, icons and glass: crates/deck-core/src/bar/art.bin and art.rs.

    pip install pillow cairosvg
    python3 tools/make_bar_art.py path/to/Inter-Medium.otf

Inter is at https://github.com/rsms/inter. To add an icon, add its SVG path to ICONS and run this again.
"""

import io
import math
import subprocess
import sys
from pathlib import Path

import cairosvg
from PIL import Image, ImageDraw, ImageFont

HEIGHT = 60  # The bar's short side.
SIZE = 28  # The letters' size.
BASELINE = 40  # Puts capitals and digits in the middle.
ICON = 32  # The icons' width and height.
PILL = 27  # Radius of a piece of glass.
LENS = 30  # Radius of the lens under a finger.
SHADOW = 14  # How far its shadow reaches.

# Drawn in a square of 24 by 24, with a round pen 2 wide. What comes before a "|" is filled as well.
ICONS = {
    "ScreenDarker": "M12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6M12 5v.01M12 19v.01M5 12h.01M19 12h.01M7 7v.01M17 7v.01"
    "M7 17v.01M17 17v.01",
    "ScreenBrighter": "M12 8a4 4 0 1 0 0 8a4 4 0 0 0 0-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.4 1.4"
    "M17.6 17.6L19 19M5 19l1.4-1.4M17.6 6.4L19 5",
    "Windows": "M3 5h8v14H3zM15 5h6v6h-6zM15 15h6v4h-6z",
    "Search": "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14M16.2 16.2L21 21",
    "KeysDarker": "M4 18h16M12 14v-2M7 15l-1-1M17 15l1-1",
    "KeysBrighter": "M4 18h16M12 13V7M7 14L4 10M17 14l3-4",
    "Previous": "M19 5v14l-8-7zM11 5v14l-8-7z|",
    "PlayPause": "M4 5v14l9-7z|M17 6v12M21 6v12",
    "Next": "M5 5v14l8-7zM13 5v14l8-7z|",
    "Mute": "M4 9v6h4l5 4V5L8 9z|M17 9l5 6M22 9l-5 6",
    "Quieter": "M4 9v6h4l5 4V5L8 9z|M17 9.5a4 4 0 0 1 0 5",
    "Louder": "M3 9v6h4l5 4V5L7 9z|M16 9.5a4 4 0 0 1 0 5M18.5 6.5a8 8 0 0 1 0 11",
    "Menu": "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
    "Snip": "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M9 12h6M12 9v6",
    "Clipboard": "M8 5H5v16h14V5h-3M8 3h8v4H8z",
    "Emoji": "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18M8 14a4.5 4.5 0 0 0 8 0M9 9v.5M15 9v.5",
    "Desktop": "M3 4h18v12H3zM8 20h8M12 16v4",
    "Microphone": "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3M5 11a7 7 0 0 0 14 0M12 18v3M3 3l18 18",
    "Lock": "M6 11h12v10H6zM8 11V7a4 4 0 0 1 8 0v4",
    "Tasks": "M2 12h5l3-8l4 16l3-8h5",
    "Clock": "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18M12 7v5l3 2",
    "Deck": "M3 6h18v12H3zM7 14h10M7 10h.01M11 10h.01M15 10h.01",
    "Note": "M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0a3 3 0 0 1 6 0M20 16a3 3 0 1 1-6 0a3 3 0 0 1 6 0",
    "Cable": "M12 21V4M9 7l3-4l3 4M12 17l-5-3v-3M12 14l5-3V8",
    "Radio": "M12 12v9M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.5 5.5a9 9 0 0 0 0 13"
    "M18.5 5.5a9 9 0 0 1 0 13",
    "Bluetooth": "M7 7l10 10l-5 5V2l5 5L7 17",
    "Charging": "M13 2L5 14h6l-1 8l8-12h-6z|",
    "Battery": "M2 8h17v8H2zM22 11v2",
    "Start": "M7 4v16l12-8z|",
    "Pause": "M8 5v14M16 5v14",
    "Reset": "M4 12a8 8 0 1 0 3-6.2M4 3v5h5",
    "Download": "M12 3v13M6 11l6 6l6-6M4 21h16",
}
SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g stroke="#fff" stroke-width="2" '
    'stroke-linecap="round" stroke-linejoin="round"><path d="{}" fill="#fff"/><path d="{}" fill="none"/></g></svg>'
)


def part(value: float) -> float:
    return min(1.0, max(0.0, value))


def rounded(radius: int, x: float, y: float) -> tuple[float, float, float]:
    """For a place `x` from the end of a pill and `y` from its middle: how deep inside it is, and which way is out."""
    along = max(0.0, radius - x)
    away = math.hypot(along, y)
    return radius - away, along / away, y / away


def pill() -> bytes:
    """The end of a piece of glass and one column of its straight part: cover, and light on its edge from above."""
    data = bytearray()
    for x in range(PILL + 1):
        for y in range(HEIGHT):
            deep, _, down = rounded(PILL, x + 0.5, y + 0.5 - HEIGHT / 2)
            shine = abs(down) ** 3 * (1 if down < 0 else 0.55)
            light = part(1.5 - deep) * 0.5 * (0.22 + 0.7 * shine)
            if deep < 9:
                light += (1 - max(0.0, deep) / 9) ** 2 * 0.07 * max(0.0, -down)
            data += bytes([round(255 * part(deep + 0.5)), round(255 * part(light))])
    return bytes(data)


def lens() -> bytes:
    """The same for the lens, from its shadow on: cover, light, shadow, and how far it bends along and across the bar,
    in eighths of a pixel."""
    data = bytearray()
    for x in range(-SHADOW, LENS + 1):
        for y in range(HEIGHT):
            deep, side, down = rounded(LENS, x + 0.5, y + 0.5 - HEIGHT / 2)
            shine = down**2 * (1 if down < 0 else 0.7)
            light = part(1.8 - deep) * (0.26 + 0.6 * shine)
            if deep < 10:
                light += (1 - max(0.0, deep) / 10) ** 2 * 0.2 * max(0.0, -down)
            shadow = 0.45 * part(1 + deep / 12) ** 2 if deep < 0.5 else 0.0
            bend = (1 - max(0.0, deep) / 13) ** 2 * 160 if deep < 13 else 0.0
            data += bytes([round(255 * part(deep + 0.5)), round(255 * part(light)), round(255 * shadow)])
            data += bytes([round(side * bend), round(abs(down) * bend * 0.15)])
    return bytes(data)


def main() -> None:
    font = ImageFont.truetype(sys.argv[1], SIZE)
    data = bytearray()

    def add(picture: Image.Image, advance: int) -> str:
        """Stores the part of a full-height picture that is not empty, and returns its table entry."""
        left, top, right, bottom = picture.getbbox() or (0, 0, 0, 0)
        entry = f"Art {{ start: {len(data):_}, left: {left}, top: {top}, width: {right - left}, "
        entry += f"height: {bottom - top}, advance: {advance} }}"
        data.extend(picture.crop((left, top, right, bottom)).transpose(Image.Transpose.TRANSPOSE).tobytes())
        return entry

    letters = []
    for code in range(0x20, 0x7F):
        picture = Image.new("L", (2 * SIZE, HEIGHT))
        ImageDraw.Draw(picture).text((0, BASELINE), chr(code), fill=255, font=font, anchor="ls")
        letters.append(add(picture, round(font.getlength(chr(code)))))
    icons = []
    for path in ICONS.values():
        filled, _, line = path.rpartition("|")
        png = cairosvg.svg2png(SVG.format(filled, line).encode(), output_width=ICON, output_height=ICON)
        picture = Image.new("L", (ICON, HEIGHT))
        picture.paste(Image.open(io.BytesIO(png)).getchannel("A"), (0, (HEIGHT - ICON) // 2))
        icons.append(add(picture, ICON))

    names = "".join(f"/// `{name}`.\n{name},\n" for name in ICONS)
    code = f"""//! The Touch Bar's letters, icons and glass. Made by `tools/make_bar_art.py`: change that, not this.
//!
//! The letters are drawn from the font Inter, whose licence is in `OFL.txt`.

/// One picture: where its pixels start in [`PIXELS`], and where it sits on the bar.
#[derive(Clone, Copy, Debug)]
pub(super) struct Art {{
    pub(super) start: usize,
    pub(super) left: u16,
    pub(super) top: u16,
    pub(super) width: u16,
    pub(super) height: u16,
    /// From this picture's start to the next one's.
    pub(super) advance: u16,
}}

/// How much of each pixel is covered, 0 to 255, column by column.
pub(super) const PIXELS: &[u8] = include_bytes!("art.bin");

/// The end of a piece of glass, column by column, and after it one column of its straight part. Two bytes a pixel:
/// how much is covered, and the light on its edge.
pub(super) const PILL: &[u8] = include_bytes!("pill.bin");

/// The end of the lens in the same way, from the start of its shadow. Five bytes a pixel: how much is covered, the
/// light, the shadow, and how far it bends along and across the bar, in eighths of a pixel.
pub(super) const LENS: &[u8] = include_bytes!("lens.bin");

/// The printable ASCII characters, from the space on.
pub(super) const LETTERS: [Art; {len(letters)}] = [{", ".join(letters)}];

/// The icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Icon {{
{names}}}

impl Icon {{
    pub(super) const fn art(self) -> Art {{
        match self {{
            {"".join(f"Self::{name} => {entry}," for name, entry in zip(ICONS, icons))}
        }}
    }}
}}
"""
    target = Path(__file__).parent.parent / "crates/deck-core/src/bar"
    (target / "art.bin").write_bytes(data)
    (target / "pill.bin").write_bytes(pill())
    (target / "lens.bin").write_bytes(lens())
    (target / "art.rs").write_text(code)
    subprocess.run(["rustfmt", "--edition", "2024", target / "art.rs"], check=True)
    print(f"{len(letters)} letters and {len(icons)} icons, {len(data)} bytes")


if __name__ == "__main__":
    main()
