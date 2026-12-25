"""Collects the licence notices of every crate built into Ferry.

    python tools/third_party.py [output] [target]

The target is Windows unless another one is given (x86_64-unknown-linux-gnu).

MIT, Apache-2.0, BSD and similar licences ask binary distributions to carry
their copyright notices, so the release ships THIRD-PARTY-LICENSES.txt.
"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "dist" / "THIRD-PARTY-LICENSES.txt"
TARGET = sys.argv[2] if len(sys.argv) > 2 else "x86_64-pc-windows-msvc"
NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE")


def main():
    raw = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET],
        cwd=ROOT, capture_output=True, check=True,
    ).stdout
    meta = json.loads(raw.decode("utf-8"))
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]

    # Only what ends up in the program: follow normal (not build/dev) dependencies.
    keep, todo = set(), [root]
    while todo:
        pid = todo.pop()
        if pid in keep:
            continue
        keep.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                todo.append(dep["pkg"])

    parts = [
        "Ferry is licensed under the GNU General Public License v3.0 (see LICENSE).\n"
        "It is built with the following third-party crates and icons. Their licence notices follow.\n"
        "aria2-next, shipped next to Ferry as a separate program, is covered by\n"
        "ARIA2-NEXT-COPYING.txt.\n"
    ]
    pkgs = sorted((p for p in meta["packages"] if p["id"] in keep and p["id"] != root), key=lambda p: p["name"])
    for p in pkgs:
        folder = Path(p["manifest_path"]).parent
        texts = []
        for f in sorted(folder.iterdir()):
            if f.is_file() and f.name.upper().startswith(NAMES):
                try:
                    texts.append((f.name, f.read_text(encoding="utf-8", errors="replace").strip()))
                except OSError:
                    pass
        head = f"{p['name']} {p['version']}  ·  {p.get('license') or 'see files'}"
        if p.get("repository"):
            head += f"\n{p['repository']}"
        body = "\n\n".join(f"--- {n} ---\n{t}" for n, t in texts) or "(no licence file in the crate; licence: " + str(p.get("license")) + ")"
        parts.append("=" * 78 + "\n" + head + "\n" + "=" * 78 + "\n" + body + "\n")

    icons = (ROOT / "assets/fonts/Icons-LICENSE.txt").read_text(encoding="utf-8").strip()
    parts.append("=" * 78 + "\nFluent UI System Icons (as the font \"Ferry Icons\")  ·  MIT\nhttps://github.com/microsoft/fluentui-system-icons\n" + "=" * 78 + "\n" + icons + "\n")

    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text("\n".join(parts), encoding="utf-8")
    print(f"wrote {OUT} ({len(pkgs)} crates)")


if __name__ == "__main__":
    main()
