"""Labels a new issue from what was chosen in its form (.github/ISSUE_TEMPLATE).

    BODY="$(cat issue.md)" LABELS="bug" python tools/issue_labels.py
    python tools/issue_labels.py --test

Prints the labels to add, one per line. It only reads the form's own answers,
matched whole against the list below; the rest of the text is ignored.
"""
import os
import re
import sys

AREAS = {
    # bug.yml, "Where"
    "Downloads (links)": "area: downloads",
    "Torrents and magnets": "area: torrents",
    "Extracting archives": "area: downloads",
    "Browser extension": "area: extension",
    "Queue, schedule or speed limits": "area: downloads",
    "The window (texts, colours, sizes)": "area: interface",
    "Installing or updating": "area: installer",
    # feature.yml, "What it's about"
    "Downloads and queue": "area: downloads",
    "Torrents": "area: torrents",
    "Video and audio": "area: video",
    "Debrid services": "area: debrid",
    "The window": "area: interface",
}
SYSTEMS = {"Windows 11": "windows 11", "Windows 10": "windows 10", "Linux": "linux"}
ASKED = {"Where": AREAS, "What it's about": AREAS, "System": SYSTEMS}


def labels(body, have=()):
    out = []
    # A form arrives as "### Question", an empty line and the answer.
    for q, a in re.findall(r"^### (.+?)[ \t]*\n+([^\n]*)", body.replace("\r\n", "\n"), re.M):
        label = ASKED.get(q, {}).get(a.strip())
        if label and label not in out:
            out.append(label)
    # Written without a form: nobody said what it is.
    if not have and not out:
        out.append("needs triage")
    return [x for x in out if x not in have]


def test():
    import pathlib
    forms = pathlib.Path(__file__).resolve().parent.parent / ".github/ISSUE_TEMPLATE"
    text = (forms / "bug.yml").read_text(encoding="utf-8") + (forms / "feature.yml").read_text(encoding="utf-8")
    for option in [*AREAS, *SYSTEMS, *ASKED]:
        assert option in text, f"not in the forms any more: {option}"
    form = "### Where\n\nThe window (texts, colours, sizes)\n\n### What happens\n\nLinux\n\n### System\n\nWindows 10\n"
    assert labels(form, ["bug"]) == ["area: interface", "windows 10"]
    assert labels(form.replace("\n", "\r\n"), ["bug", "windows 10"]) == ["area: interface"]
    assert labels("### Where\n\nSomething else\n", ["bug"]) == []
    assert labels("Hello, it fails on Linux") == ["needs triage"]
    assert labels("") == ["needs triage"]
    print("ok")


if __name__ == "__main__":
    if sys.argv[1:] == ["--test"]:
        test()
    else:
        print("\n".join(labels(os.environ.get("BODY") or "", [x for x in os.environ.get("LABELS", "").split(",") if x])))
