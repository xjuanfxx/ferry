"""Builds the browser extension for each browser family.

    python tools/pack_extension.py

writes dist/extension-chrome/ and dist/extension-firefox/ (load either one
unpacked) plus a .zip of each for the stores.
"""
import json
import re
import shutil
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "extension"
DIST = ROOT / "dist"
# The same files Ferry writes from Settings → Browser (src/extension.rs), so
# the two can't drift apart.
SHARED = re.findall(r'\("([^"]+)", include_bytes!', (ROOT / "src" / "extension.rs").read_text(encoding="utf-8"))


def build(name, manifest):
    out = DIST / f"extension-{name}"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    for item in SHARED:
        (out / item).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(SRC / item, out / item)
    shutil.copy2(SRC / manifest, out / "manifest.json")
    # Every script the manifest names must be there.
    m = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
    named = [js for cs in m.get("content_scripts", []) for js in cs["js"]]
    named += m.get("background", {}).get("scripts", [])
    named += [m["background"]["service_worker"]] if "service_worker" in m.get("background", {}) else []
    missing = [f for f in named if not (out / f).is_file()]
    if missing:
        raise SystemExit(f"{name}: the manifest names files that aren't packed: {missing}")
    zpath = DIST / f"ferry-extension-{name}.zip"
    with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED) as z:
        for f in sorted(out.rglob("*")):
            if f.is_file():
                z.write(f, f.relative_to(out).as_posix())
    print("wrote", out.relative_to(ROOT), "and", zpath.relative_to(ROOT))


if __name__ == "__main__":
    build("chrome", "manifest.json")
    build("firefox", "manifest.firefox.json")
