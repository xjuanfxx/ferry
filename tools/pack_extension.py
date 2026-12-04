"""Builds the browser extension for each browser family.

    python tools/pack_extension.py

writes dist/extension-chrome/ and dist/extension-firefox/ (load either one
unpacked) plus a .zip of each for the stores.
"""
import shutil
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "extension"
DIST = ROOT / "dist"
SHARED = ["background.js", "popup.html", "popup.js", "icons"]


def build(name, manifest):
    out = DIST / f"extension-{name}"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    for item in SHARED:
        src = SRC / item
        if src.is_dir():
            shutil.copytree(src, out / item)
        else:
            shutil.copy2(src, out / item)
    shutil.copy2(SRC / manifest, out / "manifest.json")
    zpath = DIST / f"ferry-extension-{name}.zip"
    with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED) as z:
        for f in sorted(out.rglob("*")):
            if f.is_file():
                z.write(f, f.relative_to(out).as_posix())
    print("wrote", out.relative_to(ROOT), "and", zpath.relative_to(ROOT))


if __name__ == "__main__":
    build("chrome", "manifest.json")
    build("firefox", "manifest.firefox.json")
