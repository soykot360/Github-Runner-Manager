"""Render the original SVG geometry to PNG, ICO and ICNS with Pillow 13.0.0."""

import io
from pathlib import Path
import struct
import xml.etree.ElementTree as ET  # nosemgrep: use-defused-xml -- reads this folder's own icon.svg

import PIL
from PIL import Image, ImageDraw, ImageFont

BASE = Path(__file__).resolve().parent
MASTER = BASE / "icon.svg"
NATIVE = BASE.parent.parent / "desktop" / "branding"
GEOMETRY = ET.fromstring(MASTER.read_text())
SIZES = (16, 32, 48, 64, 128, 256, 512, 1024)


def render(size, geometry=GEOMETRY):
    scale = max(1, size / 128) * 2
    canvas = Image.new("RGBA", (round(128 * scale),) * 2)
    draw = ImageDraw.Draw(canvas)
    for element in geometry:
        if element.tag.endswith("}rect"):
            x, y, width, height, curve = (int(element.attrib[field]) for field in ("x", "y", "width", "height", "rx"))
            draw.rounded_rectangle(tuple(round(v * scale) for v in (x, y, x + width, y + height)),
                                   radius=round(curve * scale), fill=element.attrib["fill"])
        elif element.tag.endswith("}polygon"):
            points = [tuple(round(int(v) * scale) for v in pair.split(",")) for pair in element.attrib["points"].split()]
            draw.polygon(points, fill=element.attrib["fill"])
    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def png(image):
    output = io.BytesIO()
    image.save(output, format="PNG", optimize=True)
    return output.getvalue()


def main():
    if PIL.__version__ != "13.0.0":
        raise SystemExit("Use Pillow 13.0.0 to regenerate the checked-in assets")
    NATIVE.mkdir(exist_ok=True)
    artwork = {size: render(size) for size in SIZES}
    for size, icon in artwork.items():
        target = NATIVE if size == 256 else BASE
        icon.save(target / f"icon-{size}.png", optimize=True)
    artwork[256].save(NATIVE / "icon.ico", sizes=[(size, size) for size in SIZES if size <= 256],
                      append_images=[artwork[size] for size in SIZES if size < 256])
    # macOS menu bar: the bare glyph, 22 points at 2x.
    glyph = render(1024, ET.fromstring((BASE / "icon-monochrome.svg").read_text()))
    box = tuple(value * 8 for value in (15, 18, 107, 110))
    glyph = glyph.crop(box).resize((44, 44), Image.Resampling.LANCZOS)
    glyph.save(NATIVE / "tray-template.png", optimize=True)
    chunks = []
    for size, label in zip((16, 32, 64, 128, 256, 512, 1024),
                           (b"icp4", b"icp5", b"icp6", b"ic07", b"ic08", b"ic09", b"ic10"), strict=True):
        image = png(artwork[size])
        chunks.append(label + struct.pack(">I", len(image) + 8) + image)
    data = b"".join(chunks)
    (NATIVE / "icon.icns").write_bytes(b"icns" + struct.pack(">I", len(data) + 8) + data)

    card = Image.new("RGB", (1280, 640), "#101C2D")
    icon = render(208)
    card.paste(icon, (92, 211), icon)
    typography = ImageDraw.Draw(card)
    typography.rectangle((344, 212, 352, 419), fill="#4ED9B2")
    typography.text((400, 239), "GitHub Runner", font=ImageFont.load_default(78), fill="#F3F7FF")
    typography.text((400, 328), "Manager", font=ImageFont.load_default(78), fill="#F3F7FF")
    card.save(BASE / "social-preview.png", optimize=True)


if __name__ == "__main__":
    main()
