"""Checks translations, and puts in the ones that people send.

  python tools/translation.py check [code ...]
      Checks lang/<code>/LC_MESSAGES/ferry.po (all of them by default).
      Errors make it fail; warnings are for whoever reviews it.

  python tools/translation.py add FILE.po|FILE.zip CODE "NAME"
      Checks a file and writes it to lang/CODE. NAME is the language in the
      language itself ("Français"). Only texts of Ferry are taken from it,
      and those already translated that it lacks are kept.
"""
import io
import json
import pathlib
import re
import sys
import unicodedata
import zipfile

LANG = pathlib.Path(__file__).resolve().parent.parent / "lang"
NAMES = ["Ferry", "yt-dlp", "ffmpeg", "Deno", "aria2", "7-Zip", "GitHub", "Windows", "Firefox", "Chrome",
         "Real-Debrid", "AllDebrid", "Premiumize", "TorBox", "Debrid-Link", "MP3", "MP4", "MKV", "SHA-256"]
ESC = {"n": "\n", "t": "\t"}


def unescape(s):
    return re.sub(r"\\(.)", lambda m: ESC.get(m[1], m[1]), s)


def escape(s):
    return s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t")


def parse(text):
    """(context, English) -> translation. Same rules as src/i18n.rs."""
    out, e, at, fuzzy, next_fuzzy = {}, {}, None, False, False

    def add():
        if "msgid" in e and "msgstr" in e and not fuzzy:
            out[(e.get("msgctxt", ""), e["msgid"])] = e["msgstr"]

    for line in map(str.strip, text.splitlines()):
        if line.startswith("#,"):
            next_fuzzy = "fuzzy" in line
            continue
        m = re.match(r'(msgctxt|msgid|msgstr)?\s*"(.*)"$', line)
        if not m:
            continue
        key, value = m[1], unescape(m[2])
        if key in ("msgctxt", "msgid"):
            if "msgstr" in e:
                add()
                e = {}
            if key == "msgctxt" or "msgctxt" not in e:
                fuzzy, next_fuzzy = next_fuzzy, False
        if key:
            at = key
            e[at] = ""
        if at:
            e[at] += value
    add()
    return out


def header(t, name):
    m = re.search(rf"^{name}:(.*)$", t.get(("", ""), ""), re.M)
    return m[1].strip() if m else ""


def q(s):
    # One line, never a command for GitHub's log.
    return json.dumps(s, ensure_ascii=False)


def review(code, name, t, texts, es):
    errors, warnings = [], []
    if not re.fullmatch(r"[a-z]{2,3}(_[A-Z][A-Za-z]{1,3})?", code):
        errors.append(f"the folder must be a language code such as fr or pt_BR, not {q(code)}")
    if not name or len(name) > 40 or not name.isprintable():
        errors.append("X-Language-Name, at the top, must be the language's own name (Français)")
    done = {k: v for k, v in t.items() if k in texts and v}
    unknown = sum(1 for k in t if k[1] and k not in texts)
    if unknown:
        warnings.append(f"{unknown} texts aren't in Ferry any more (ignored)")
    for (ctx, en), v in sorted(done.items()):
        def err(why): errors.append(f"{q(en)} -> {q(v)}: {why}")
        def warn(why): warnings.append(f"{q(en)} -> {q(v)}: {why}")
        n = en.count("{}")
        if v.count("{}") != n:
            err(f"needs {{}} {n} times, has it {v.count('{}')}")
        elif re.search(r"[{}]", v.replace("{}", "")) and not re.search(r"[{}]", en.replace("{}", "")):
            err("has a loose { or }")
        elif n > 1:
            warn("several {}: are they in the same order as in English?")
        # Cc control, Cf invisible (text direction tricks), Co private use.
        # The joiners that Persian, Hindi and others need are fine.
        if any(unicodedata.category(c) in ("Cc", "Cf", "Co") and c not in "\n\u200c\u200d" and c not in en for c in v):
            err("has invisible or control characters")
        for u in re.findall(r"(?:https?://|www\.)[^\s/]*\.[^\s/]+", v):
            if u not in en:
                err("has a link that isn't in the English text")
        if v.count("\n") != en.count("\n"):
            warn("different number of lines")
        if (v[:1] == " ") != (en[:1] == " ") or (v[-1:] == " ") != (en[-1:] == " "):
            warn("a space at the start or end is missing, or extra")
        for w in NAMES:
            if w in en and w not in v:
                warn(f"{w} is a name and stays as it is")
        size = max(len(en), len(es.get((ctx, en), "")))
        if len(en) < 40 and len(v) > size * 1.4 + 4:
            warn("long for its place: check that it fits")
    print(f"\n## {q(name)} ({q(code)}): {len(done)} of {len(texts)} texts, {len(errors)} errors, {len(warnings)} to look at")
    for e in errors:
        print(f"- ERROR {e}")
    if code != "es":
        for w in warnings:
            print(f"- look: {w}")
    return errors, done


def read(path):
    data = path.read_bytes()
    if path.suffix == ".zip":
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            po = [i for i in z.infolist() if i.filename.endswith(".po") and "__MACOSX" not in i.filename]
            if len(po) != 1:
                sys.exit(f"expected one .po in the zip, found {len(po)}")
            if po[0].file_size > 2_000_000:
                sys.exit("the .po is too big")
            data = z.read(po[0])
    return data.decode("utf-8-sig")


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    texts = [k for k in parse((LANG / "ferry.pot").read_text("utf-8")) if k[1]]
    known = set(texts)
    po = lambda code: LANG / code / "LC_MESSAGES" / "ferry.po"
    es = parse(po("es").read_text("utf-8"))
    args = sys.argv[1:]
    if args[:1] == ["check"]:
        bad = False
        for code in args[1:] or sorted(d.name for d in LANG.iterdir() if d.is_dir()):
            if not po(code).is_file():
                print(f"- ERROR {q(code)}: no LC_MESSAGES/ferry.po in it")
                bad = True
                continue
            t = parse(po(code).read_text("utf-8-sig"))
            bad |= bool(review(code, header(t, "X-Language-Name"), t, known, es)[0])
        sys.exit(1 if bad else 0)
    if args[:1] == ["add"] and len(args) == 4:
        file, code, name = args[1:]
        errors, done = review(code, name, parse(read(pathlib.Path(file))), known, es)
        if errors:
            sys.exit("\nNot added: fix the errors first.")
        out = po(code)
        if out.is_file():
            old = {k: v for k, v in parse(out.read_text("utf-8-sig")).items() if k in known and v}
            print(f"\nchanged: {sum(1 for k in done if old.get(k, done[k]) != done[k])}, kept from before: {len(old.keys() - done.keys())}")
            done = {**old, **done}
        s = "".join(f'"{h}\\n"\n' for h in ["Project-Id-Version: Ferry", f"Language: {code}", f"X-Language-Name: {escape(name)}",
                                           "MIME-Version: 1.0", "Content-Type: text/plain; charset=UTF-8", "Content-Transfer-Encoding: 8bit"])
        s = 'msgid ""\nmsgstr ""\n' + s
        for ctx, en in texts:
            s += "\n" + (f'msgctxt "{escape(ctx)}"\n' if ctx else "") + f'msgid "{escape(en)}"\nmsgstr "{escape(done.get((ctx, en), ""))}"\n'
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(s, "utf-8", newline="\n")
        print(f"\nwritten: {out.relative_to(LANG.parent).as_posix()}")
        return
    sys.exit(__doc__)


if __name__ == "__main__":
    main()
