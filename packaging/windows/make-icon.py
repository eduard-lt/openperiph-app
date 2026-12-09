"""Make packaging/windows/openperiph.ico from the app mark (crates/ui/icons/app-mark.svg).

    python packaging/windows/make-icon.py

The mark is drawn here with Pillow from the SVG's geometry (24-unit grid:
ring centre 12,12, radius 8.5, stroke 3 with round caps, open from -90 to
-30 degrees; dot at 16.6,4.2, radius 1.9), at 1024 px, then scaled down to
each icon size. Keep the numbers in step with app-mark.svg.
"""

from pathlib import Path

from PIL import Image, ImageDraw

COLOUR = (0x4F, 0x5B, 0xD5, 255)
BIG = 1024
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
OUT = Path(__file__).with_name("openperiph.ico")


def mark(px: int) -> Image.Image:
    u = px / 24
    img = Image.new("RGBA", (px, px), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    cx = cy = 12 * u
    r, w = 8.5 * u, 3 * u
    # Pillow angles run clockwise from 3 o'clock, like SVG's y-down sweep.
    box = [cx - r - w / 2, cy - r - w / 2, cx + r + w / 2, cy + r + w / 2]
    d.arc(box, start=-30, end=270, fill=COLOUR, width=round(w))
    # Round caps at both ends of the arc.
    for x, y in ((19.36, 7.75), (12, 3.5)):
        d.ellipse([x * u - w / 2, y * u - w / 2, x * u + w / 2, y * u + w / 2], fill=COLOUR)
    dx, dy, dr = 16.6 * u, 4.2 * u, 1.9 * u
    d.ellipse([dx - dr, dy - dr, dx + dr, dy + dr], fill=COLOUR)
    return img


big = mark(BIG)
images = [big.resize((s, s), Image.LANCZOS) for s in SIZES]
images[-1].save(OUT, format="ICO", sizes=[(s, s) for s in SIZES], append_images=images[:-1])
print(f"{OUT} ({OUT.stat().st_size} bytes)")
