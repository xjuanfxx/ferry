"""Makes the fonts Ferry carries on Linux (assets/fonts), where Windows' own
aren't available. Windows builds only include the icons, for Windows 10.

    python tools/make_fonts.py FOLDER

FOLDER has, from Microsoft's repositories:
  FluentSystemIcons-Regular.ttf and .json   (fluentui-system-icons, MIT)
  selawk.ttf, selawksb.ttf, selawkb.ttf     (Selawik, OFL: as they are)
  CascadiaMono-Regular/-SemiBold/-Bold.ttf  (cascadia-code, OFL: cut down
                                             and so renamed "Ferry Mono")
Needs fonttools.
"""
import json
import pathlib
import re
import shutil
import sys

from fontTools import subset
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

# The code each icon has in "Segoe Fluent Icons" -> its open twin.
ICONS = {
    0xE708: "weather_moon", 0xE70D: "chevron_down", 0xE70E: "chevron_up", 0xE710: "add", 0xE711: "dismiss",
    0xE712: "more_horizontal", 0xE713: "settings", 0xE714: "video", 0xE71B: "link", 0xE721: "search",
    0xE72C: "arrow_clockwise", 0xE72E: "lock_closed", 0xE738: "subtract", 0xE73E: "checkmark", 0xE73F: "arrow_minimize",
    0xE74A: "arrow_up", 0xE74B: "arrow_down", 0xE74D: "delete", 0xE768: "play", 0xE769: "pause",
    0xE76C: "chevron_right", 0xE774: "globe", 0xE783: "error_circle", 0xE7B8: "archive", 0xE7BA: "warning",
    0xE7C2: "arrow_move", 0xE7C3: "document", 0xE7E8: "power", 0xE81C: "history", 0xE823: "clock",
    0xE838: "folder_open", 0xE894: "dismiss", 0xE896: "arrow_download", 0xE8A0: "panel_right_expand", 0xE8A5: "document",
    0xE8A7: "open", 0xE8B5: "arrow_import", 0xE8B7: "folder", 0xE8BB: "dismiss", 0xE8C8: "copy",
    0xE8CB: "arrow_sort", 0xE8D6: "music_note_2", 0xE8E5: "document_arrow_right", 0xE8FD: "text_bullet_list", 0xE921: "subtract",
    0xE922: "maximize", 0xE923: "square_multiple", 0xE945: "flash", 0xE958: "target", 0xE9D9: "pulse_square",
    0xEB9F: "image", 0xEC4A: "top_speed", 0xECAA: None, 0xF012: "folder_zip",
}
# None: drawn here (see `program`).
ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "fonts"
EM = 2048
# The open icons leave a margin around them; Windows' fill the whole square.
GROW = 1.2


def program(pen):
    """Three tiles in an L, as Windows shows a program."""
    side, line = 760, 124
    x0, y0 = (EM - 2 * side - line) / 2, (EM - 2 * side - line) / 2
    for col, row in ((0, 1), (1, 1), (0, 0)):
        x, y = x0 + col * side, y0 + row * side
        a, b = (x, y, x + side + line, y + side + line), (x + line, y + line, x + side, y + side)
        for corners in ([(a[0], a[1]), (a[0], a[3]), (a[2], a[3]), (a[2], a[1])], [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])]):
            pen.moveTo(corners[0])
            for p in corners[1:]:
                pen.lineTo(p)
            pen.closePath()


def icons(src):
    used = {int(c, 16) for c in re.findall(r"\\u\{([EF][0-9A-F]{3})\}", (ROOT / "ui/app.slint").read_text(encoding="utf-8"))}
    assert used <= set(ICONS), f"icons with no open twin: {[hex(c) for c in used - set(ICONS)]}"
    font = TTFont(src / "FluentSystemIcons-Regular.ttf")
    codes = json.loads((src / "FluentSystemIcons-Regular.json").read_text())
    cmap, glyphs = font.getBestCmap(), font.getGlyphSet()
    names, drawn = {}, {".notdef": TTGlyphPen(None).glyph()}
    for code in sorted(used):
        names[code] = f"uni{code:04X}"
        pen = TTGlyphPen(None)
        if ICONS[code] is None:
            program(pen)
            drawn[names[code]] = pen.glyph()
            continue
        g = glyphs[cmap[codes[f"ic_fluent_{ICONS[code]}_20_regular"]]]
        k = EM / font["head"].unitsPerEm * GROW
        # The square the icon was drawn in, around the middle of ours.
        mid = (font["hhea"].ascent + font["hhea"].descent) / 2
        g.draw(TransformPen(pen, (k, 0, 0, k, EM / 2 - g.width / 2 * k, EM / 2 - mid * k)))
        drawn[names[code]] = pen.glyph()
    fb = FontBuilder(EM, isTTF=True)
    fb.setupGlyphOrder(list(drawn))
    fb.setupCharacterMap(names)
    fb.setupGlyf(drawn)
    fb.setupHorizontalMetrics({n: (EM, fb.font["glyf"][n].xMin if hasattr(fb.font["glyf"][n], "xMin") else 0) for n in drawn})
    fb.setupHorizontalHeader(ascent=EM, descent=0)
    fb.setupNameTable({
        "copyright": "Copyright (c) 2020 Microsoft Corporation (Fluent UI System Icons, MIT License)",
        "familyName": "Ferry Icons", "styleName": "Regular", "fullName": "Ferry Icons", "psName": "FerryIcons-Regular",
    })
    fb.setupOS2(sTypoAscender=EM, sTypoDescender=0, sTypoLineGap=0, usWinAscent=EM, usWinDescent=0)
    fb.setupPost()
    fb.save(OUT / "FerryIcons.ttf")


def mono(src):
    for style in ("Regular", "SemiBold", "Bold"):
        opts = subset.Options(layout_features=[], hinting=False, name_IDs=["*"], notdef_outline=True)
        font = subset.load_font(src / f"CascadiaMono-{style}.ttf", opts)
        s = subset.Subsetter(opts)
        s.populate(unicodes=[*range(0x20, 0x250), *range(0x370, 0x530), *range(0x2010, 0x2070), 0x20AC, *range(0x2190, 0x2194), 0x2212, 0x2713])
        s.subset(font)
        # The licence keeps the name "Cascadia Code" for the original.
        for n in font["name"].names:
            if n.nameID in (1, 3, 4, 6, 16, 18, 21, 25):
                n.string = re.sub("Cascadia ?Mono", lambda m: "FerryMono" if m[0] == "CascadiaMono" else "Ferry Mono", n.toUnicode())
        font.save(OUT / f"FerryMono-{style}.ttf")


if __name__ == "__main__":
    folder = pathlib.Path(sys.argv[1])
    OUT.mkdir(parents=True, exist_ok=True)
    icons(folder)
    mono(folder)
    for f in ("selawk.ttf", "selawksb.ttf", "selawkb.ttf"):
        shutil.copy(folder / f, OUT / f)
    for f in sorted(OUT.glob("*.ttf")):
        print(f.name, f.stat().st_size, [TTFont(f)["name"].getDebugName(i) for i in (1, 2, 16, 17)], TTFont(f)["OS/2"].usWeightClass)
