# Translating Ferry

Every text of Ferry is in one file per language. To add yours:

1. Copy `lang/ferry.pot` to `lang/<code>/LC_MESSAGES/ferry.po`, where `<code>` is the language: `fr`, `de`, `pt_BR`…
2. At the top, fill in `Language` (the same code) and `X-Language-Name`, the name people will see in Settings, in the language itself: `Français`.
3. Write each translation in its `msgstr`. [Poedit](https://poedit.net) opens the file, or any text editor.
4. Open a pull request.

Nothing else has to change: Ferry finds the file when it's built and shows the language in Settings → General.

Good to know:

- `{}` is a value Ferry fills in (a number, a name). Keep every one, in the same order.
- `msgctxt` says where a text is used when the same English word needs different translations: `one download` is for a single one, `several` for many.
- What you leave empty, or marked `fuzzy`, shows in English, so a half-done translation already works.
- Short is better: buttons and columns are narrow. `lang/es/LC_MESSAGES/ferry.po` (Spanish) is complete, if you want to compare.

To check it, with Rust installed: `cargo test translations -- --nocapture` says how many texts each language has and fails if a `{}` is missing.

For developers: a new text is `tr("…")` in the code or `@tr("…")` in `ui/app.slint`. Add its Spanish, then `FERRY_POT=1 cargo test template` writes `ferry.pot` again.
