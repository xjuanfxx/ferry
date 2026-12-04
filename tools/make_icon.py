"""Draws the Ferry logo (an arrow whose head is a boat hull, over a wave)
and writes assets/logo-*.png, assets/ferry.ico and assets/ferry.res.

Run from the project folder:  python tools/make_icon.py
ferry.res is linked into ferry.exe by build.rs (the Explorer/taskbar icon).
"""
import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "assets"
INK = (23, 19, 12, 255)          # #17130c, same as Theme.on-accent
TOP = (242, 196, 131)            # #f2c483
BOTTOM = (217, 154, 78)          # #d99a4e


def wave_points(x0, y, amp, step, waves):
    """Quadratic wave like the SVG 'q8 -7 16 0 t16 0 ...', sampled."""
    pts = []
    for w in range(waves):
        sx = x0 + w * step
        cy = y - amp if w % 2 == 0 else y + amp
        for i in range(25):
            t = i / 24
            x = (1 - t) ** 2 * sx + 2 * (1 - t) * t * (sx + step / 2) + t ** 2 * (sx + step)
            yy = (1 - t) ** 2 * y + 2 * (1 - t) * t * cy + t ** 2 * y
            pts.append((x, yy))
    return pts


def stroke(d, pts, width, s):
    """Polyline with round caps and joins (coords in 0..100 units)."""
    p = [(x * s, y * s) for x, y in pts]
    r = width * s / 2
    d.line(p, fill=INK, width=int(width * s))
    for x, y in p:
        d.ellipse((x - r, y - r, x + r, y + r), fill=INK)


def draw(size):
    """One icon size, drawn 8x larger and scaled down for smooth edges.
    Small sizes get thicker lines so they still read at 16 px."""
    ss = 8
    big = size * ss
    s = big / 100
    if size <= 24:
        stem, wave, edge = 12, 10, 4
    elif size <= 48:
        stem, wave, edge = 10.5, 8, 3.5
    else:
        stem, wave, edge = 9, 6, 3

    # Amber tile with a diagonal gradient.
    grad = Image.new("RGBA", (big, big))
    gd = ImageDraw.Draw(grad)
    for i in range(big):
        t = i / (big - 1)
        c = tuple(int(TOP[k] + (BOTTOM[k] - TOP[k]) * t) for k in range(3)) + (255,)
        gd.line([(0, i), (big, i)], fill=c)
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, big - 1, big - 1), radius=26 * s, fill=255)
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    img.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(img)
    # Mast/stem of the arrow.
    stroke(d, [(50, 18), (50, 44)], stem, s)
    # Hull = arrow head.
    hull = [(22, 42), (78, 42), (63, 64), (37, 64)]
    d.polygon([(x * s, y * s) for x, y in hull], fill=INK)
    stroke(d, hull + [hull[0]], edge, s)
    # Wave.
    stroke(d, wave_points(18, 80, 7, 16, 4), wave, s)

    return img.resize((size, size), Image.LANCZOS)


def write_res(entries, path):
    """A .res file with one icon group (id 1) made of PNG icon images."""
    def res(type_id, name_id, data, flags):
        header = struct.pack("<II", len(data), 32)
        header += struct.pack("<HHHH", 0xFFFF, type_id, 0xFFFF, name_id)
        header += struct.pack("<IHHII", 0, flags, 0x0409, 0, 0)
        pad = b"\0" * ((4 - len(data) % 4) % 4)
        return header + data + pad

    out = res(0, 0, b"", 0)  # the empty entry every .res file starts with
    group = struct.pack("<HHH", 0, 1, len(entries))
    for n, (size, png) in enumerate(entries, start=1):
        out += res(3, n, png, 0x1010)  # RT_ICON
        dim = 0 if size >= 256 else size
        group += struct.pack("<BBBBHHIH", dim, dim, 0, 0, 1, 32, len(png), n)
    out += res(14, 1, group, 0x1030)  # RT_GROUP_ICON
    path.write_bytes(out)


def write_ico(entries, path):
    head = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    dirs, blobs = b"", b""
    for size, png in entries:
        dim = 0 if size >= 256 else size
        dirs += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset + len(blobs))
        blobs += png
    path.write_bytes(head + dirs + blobs)


def main():
    OUT.mkdir(exist_ok=True)
    entries = []
    for size in (16, 20, 24, 32, 40, 48, 64, 128, 256):
        buf = io.BytesIO()
        draw(size).save(buf, "PNG")
        entries.append((size, buf.getvalue()))
    write_ico(entries, OUT / "ferry.ico")
    write_res(entries, OUT / "ferry.res")
    draw(64).save(OUT / "logo-64.png")
    draw(256).save(OUT / "logo-256.png")
    print("wrote", ", ".join(p.name for p in sorted(OUT.iterdir())))


if __name__ == "__main__":
    main()
