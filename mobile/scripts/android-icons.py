#!/usr/bin/env python3
"""Android launcher icons from the desktop icon (needs Pillow).

    pnpm tauri icon icon-source.png      # legacy + round icons (from icon-source.png)
    python3 scripts/android-icons.py     # then: the adaptive foreground layer

The desktop icon is a macOS tile with its own margin and corners, which
Android would mask a second time. icon-source.png is the "P" mark full-bleed
on the tile's colour; the adaptive foreground is the mark alone on a
transparent layer, small enough for the launcher's circle (the safe zone),
over the background colour in values/ic_launcher_background.xml (#161619).
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

HERE = Path(__file__).resolve().parent.parent
DESKTOP_ICON = HERE.parent / "src-tauri/icons/icon.png"
RES = HERE / "src-tauri/gen/android/app/src/main/res"
BG = (22, 22, 25, 255)


def mark() -> Image.Image:
    src = Image.open(DESKTOP_ICON).convert("RGBA")
    m = src.crop((86, 84, 432, 430))  # the "P" with room around it
    w = m.width
    mask = Image.new("L", (w, w), 0)
    ImageDraw.Draw(mask).rounded_rectangle((30, 30, w - 30, w - 30), radius=50, fill=255)
    m.putalpha(mask.filter(ImageFilter.GaussianBlur(12)))  # fade the crop's edges
    return m


def main() -> None:
    m = mark()
    source = Image.new("RGBA", (1024, 1024), BG)
    big = m.resize((int(1024 * 0.78),) * 2, Image.LANCZOS)
    source.alpha_composite(big, ((1024 - big.width) // 2, (1024 - big.height) // 2))
    source.convert("RGB").save(HERE / "icon-source.png")
    for density, px in {"mdpi": 108, "hdpi": 162, "xhdpi": 216, "xxhdpi": 324, "xxxhdpi": 432}.items():
        out = Image.new("RGBA", (px, px), (0, 0, 0, 0))
        fg = m.resize((int(px * 0.56),) * 2, Image.LANCZOS)
        out.alpha_composite(fg, ((px - fg.width) // 2, (px - fg.height) // 2))
        out.save(RES / f"mipmap-{density}/ic_launcher_foreground.png")
    print("wrote icon-source.png and the adaptive foreground layers")


if __name__ == "__main__":
    main()
