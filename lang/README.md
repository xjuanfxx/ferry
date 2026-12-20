# Translating Ferry

You don't need to know how to program. There are about 470 texts, most of them a few words long, and you can stop whenever you like: what's missing shows in English.

1. **Get the file.** Open [ferry.pot](ferry.pot) and press the download button (the arrow, top right).
2. **Translate it.** Open it with [Poedit](https://poedit.net) (free), press *Create new translation* and choose your language. Pick a text, write yours below, and go on to the next. Save when you're done.
3. **Send it.** Put the `.po` file you saved in a zip and drop it in [this form](https://github.com/xjuanfxx/ferry/issues/new?template=translation.yml). You need a free GitHub account.

That's all. We check the file, read it through (with the help of an AI) and ask you if something isn't clear. Your language then comes in the next version, in Settings → General.

To fix or finish a language Ferry already has, start from its file instead: `lang/<language>/LC_MESSAGES/ferry.po`.

## Good to know

- `{}` is where Ferry puts a number or a name. Keep every one, in the same order: `{} of {}` → `{} de {}`.
- Short is better: buttons and columns are narrow.
- Names stay as they are: Ferry, yt-dlp, Real-Debrid…
- Keep the spaces a text has at its start or end.
- When the same English word appears twice, Poedit shows a context: `one download` is for a single one, `several` for many.

## If you use Git

Copy `lang/ferry.pot` to `lang/<code>/LC_MESSAGES/ferry.po` (`fr`, `de`, `pt_BR`…), fill in `Language` and `X-Language-Name` at the top (`Français`) and open a pull request. Nothing else has to change: Ferry finds the file when it's built.

`python tools/translation.py check` looks for mistakes, the same check that runs on your pull request. For a file that came in a zip: `python tools/translation.py add file.zip fr "Français"`.

A new text in Ferry is `tr("…")` in the code or `@tr("…")` in `ui/app.slint`. Add its Spanish, then `FERRY_POT=1 cargo test template` writes `ferry.pot` again.
