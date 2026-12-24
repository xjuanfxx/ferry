"""Puts the English summary and description of store/firefox.md on the
extension's page at addons.mozilla.org. Nothing else there changes.

    python tools/amo_listing.py          (only shows what would change)
    python tools/amo_listing.py --send   (AMO_JWT_ISSUER / AMO_JWT_SECRET)
"""
import difflib
import html
import json
import pathlib
import re
import sys
import time
import urllib.error
import urllib.request

from amo_signed import ADDON, API, token

PAGE = pathlib.Path(__file__).resolve().parent.parent / "store" / "firefox.md"
URL = f"{API}/addons/addon/{ADDON}/"


def quoted(text, title):
    """The quoted lines right after a bold title, without their "> "."""
    lines = text.split(f"**{title}", 1)[1].splitlines()[1:]
    start = next(i for i, l in enumerate(lines) if l.startswith(">"))
    out = []
    for l in lines[start:]:
        if not l.startswith(">"):
            break
        out.append(l[1:].removeprefix(" "))
    return "\n".join(out)


def plain(s):
    """As shown: AMO answers with HTML, the file has Markdown."""
    return html.unescape(re.sub(r"<[^>]+>|\*\*", "", s)).strip()


def shown():
    # AMO keeps its answers for some minutes: an address of its own avoids them.
    req = urllib.request.Request(f"{URL}?t={time.time_ns()}", headers={"User-Agent": "ferry-release"})
    with urllib.request.urlopen(req, timeout=60) as r:
        d = json.load(r)
    return {k: plain(d[k]["en-US"]) for k in ("summary", "description")}


def main(send):
    text = PAGE.read_text(encoding="utf-8").split("\n## Spanish", 1)[0]
    new = {"summary": quoted(text, "Summary"), "description": quoted(text, "Description")}
    if len(new["summary"]) > 250:
        raise SystemExit("the summary is over 250 characters")
    now, changes = shown(), 0
    for k, v in new.items():
        for l in difflib.unified_diff(now[k].splitlines(), plain(v).splitlines(), k, "new", lineterm="", n=0):
            print(l)
            changes += 1
    if not changes:
        print("the page already has these texts")
    if not send or not changes:
        return
    body = json.dumps({k: {"en-US": v} for k, v in new.items()}).encode()
    req = urllib.request.Request(URL, body, {"Authorization": f"JWT {token()}", "Content-Type": "application/json", "User-Agent": "ferry-release"}, method="PATCH")
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            print("sent:", r.status)
    except urllib.error.HTTPError as e:
        raise SystemExit(f"AMO said {e.code}: {e.read().decode(errors='replace')[:500]}")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main("--send" in sys.argv[1:])
