<p align="center"><img src="assets/logo-256.png" width="96" alt="Ferry logo"></p>

<h1 align="center">Ferry</h1>

<p align="center">An ultra-light download manager for Windows. No WebView, about 10 MB of RAM.</p>

<p align="center">
  <a href="https://github.com/xjuanfxx/ferry/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/xjuanfxx/ferry?color=e8b26a&label=release"></a>
  <a href="https://github.com/xjuanfxx/ferry/actions/workflows/build.yml"><img alt="Build" src="https://github.com/xjuanfxx/ferry/actions/workflows/build.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
</p>

<p align="center">
  <a href="https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-windows-x64.zip"><b>Download for Windows</b></a> ·
  <a href="https://xjuanfxx.github.io/ferry/">Website</a> ·
  <a href="ROADMAP.md">Roadmap</a> (Spanish)
</p>

<p align="center"><img src="docs/shots/main.png" width="820" alt="Ferry's main window: categories on the left, the download list in the middle and the overview panel on the right"></p>

Ferry is written in Rust with a [Slint](https://slint.dev) interface drawn by the CPU (software renderer). The downloading itself is done by [aria2-next](https://github.com/AnInsomniacy/aria2-next), which runs alongside it as a separate program.

## Features

- **Fast downloads:** up to 16 connections per file, live speed, progress and time left; downloads survive restarts and failed ones retry with one click.
- **Browser extension** for Chrome, Edge, Brave, Vivaldi and Firefox: downloads you start in the browser go to Ferry with the site's cookies, so links that need you to be signed in still work. If Ferry is closed, the extension opens it in the tray.
- **Confirm and follow:** a small window asks where to save each browser download (and what to do if the file already exists); then a progress window shows speed and time left, with Pause and Cancel.
- **Categories:** video, audio, archives, documents, programs, images and disk images, each in its own subfolder if you want; status tabs for active, queued, done and failed.
- **Details panel:** a 60-second speed graph, free disk space, recent downloads and everything about the selected download.
- **Duplicate check:** download again with another name, replace, show the existing one or skip.
- **Debrid services**, like JDownloader's multihosters: add your Real-Debrid, AllDebrid, Premiumize or TorBox API key in Settings → Debrid, and links to file hosters (and magnets the service already has) download at full speed through your premium account. Keys are stored encrypted on your PC and only sent to their own service.
- Tray icon, single instance, update notice, English and Spanish.

<p align="center">
  <img src="docs/shots/confirm.png" width="400" alt="The Add download window">
  <img src="docs/shots/progress.png" width="370" alt="The progress window">
</p>

## Install

1. Download [`Ferry-windows-x64.zip`](https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-windows-x64.zip) and unzip it anywhere. `ferry.exe` and `aria2-next.exe` must stay in the same folder.
2. Run `ferry.exe` once. It registers itself so the browser extension can start it later.
3. Install the extension (from the same zip, until it is in the stores):
   - **Chrome / Edge / Brave:** open `chrome://extensions`, turn on **Developer mode**, click **Load unpacked** and pick the `extension-chrome` folder.
   - **Firefox:** open `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on…** → pick `extension-firefox/manifest.json` (it stays until Firefox closes, until the add-on is signed).

Windows SmartScreen or Defender may warn about `ferry.exe` because it is new and not code-signed. Every release is built by [GitHub Actions](https://github.com/xjuanfxx/ferry/actions) from the public code, and `SHA256SUMS.txt` lists the checksums.

More on the extension, the local endpoint and native messaging: [extension/README.md](extension/README.md).

## Build

Requires Rust (MSVC toolchain) on Windows.

```powershell
$env:CARGO_TARGET_DIR = "$env:TEMP\ferry-target"   # avoids Windows' 260-character path limit
cargo build --release
python tools/pack_extension.py                      # dist/extension-chrome and dist/extension-firefox
```

Put `aria2-next.exe` from the [aria2-next releases](https://github.com/AnInsomniacy/aria2-next/releases) next to `ferry.exe` (or point the `FERRY_ARIA2` environment variable to it). Ferry also works with the original `aria2c.exe`.

- `tools/make_icon.py` (needs Pillow) draws the logo and writes everything in `assets/`, including the icon, version information and manifest built into the exe.
- `tools/third_party.py` writes the licence notices of every crate in the program.
- Pushing a `v*` tag builds the release zip and publishes it (`.github/workflows/build.yml`).

## License

Ferry is free software under the [GNU General Public License v3.0](LICENSE).

- The interface uses [Slint](https://slint.dev) under its GPL-3.0 licence.
- [aria2-next](https://github.com/AnInsomniacy/aria2-next) (© aria2 and aria2-next contributors, GPL-2.0-or-later) is shipped next to Ferry as a separate program, with its licence in `ARIA2-NEXT-COPYING.txt`; its source code is at https://github.com/AnInsomniacy/aria2-next.
- The other Rust crates are MIT, Apache-2.0, BSD, Zlib, ISC, BSL-1.0 or Unicode licensed; their notices are in `THIRD-PARTY-LICENSES.txt` in each release.
