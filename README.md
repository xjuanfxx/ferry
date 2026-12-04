<p align="center"><img src="assets/logo-256.png" width="96" alt="Ferry logo"></p>

<h1 align="center">Ferry</h1>

<p align="center">An ultra-light download manager for Windows. No WebView, about 50 MB of RAM in total and 0% CPU when idle.</p>

<p align="center">
  <a href="https://github.com/xjuanfxx/ferry/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/xjuanfxx/ferry?color=e8b26a&label=release"></a>
  <a href="https://github.com/xjuanfxx/ferry/actions/workflows/build.yml"><img alt="Build" src="https://github.com/xjuanfxx/ferry/actions/workflows/build.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
</p>

<p align="center">
  <a href="https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-Setup.exe"><b>Download for Windows</b></a> ·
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
- **Torrents:** magnet links and `.torrent` files (Open .torrent… in New download, or double-click one once Ferry is set to open them). They download peer to peer and stop when complete.
- **Debrid services**, like JDownloader's multihosters: add your Real-Debrid, AllDebrid, Premiumize or TorBox API key in Settings → Debrid. Each hoster link goes to the first service that supports its host, and to the next one if that fails. Torrents a service already has cached come straight from it at full speed; the rest go peer to peer. Keys are stored encrypted on your PC and only sent to their own service.
- **Installer and one-click updates:** `Ferry-Setup.exe` installs for your user only (no admin rights) and Ferry then updates itself from Settings → Updates, after checking the download against the release's checksums. The download engine (aria2-next) keeps itself up to date the same way, from its own releases.
- Tray icon (the X asks once whether to keep Ferry in the tray or quit), folding category list, single instance, English and Spanish.

<p align="center">
  <img src="docs/shots/confirm.png" width="400" alt="The Add download window">
  <img src="docs/shots/progress.png" width="370" alt="The progress window">
</p>

## Install

1. Download [`Ferry-Setup.exe`](https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-Setup.exe) and run it. Ferry goes to `%LOCALAPPDATA%\Programs\Ferry`, with a Start menu entry and an entry in Settings → Apps to uninstall it. Optionally: a desktop shortcut, start with Windows, open `.torrent` files and magnet links.
2. Install the browser extension from Ferry: **Settings → Browser**, pick your browser. Ferry writes the extension to a folder, copies its path and opens the browser's extensions page (until it is in the stores):
   - **Chrome / Edge / Brave / Vivaldi:** turn on **Developer mode**, click **Load unpacked** and paste the folder.
   - **Firefox:** **Load Temporary Add-on…** and pick `manifest.json` in that folder (it stays until Firefox closes, until the add-on is signed).

Prefer no installer? [`Ferry-windows-x64.zip`](https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-windows-x64.zip) runs from any folder (`ferry.exe` and `aria2-next.exe` must stay together); it only gets a notice when there is a new version.

Windows SmartScreen or Defender may warn about `ferry.exe` because it is new and not code-signed. Every release is built by [GitHub Actions](https://github.com/xjuanfxx/ferry/actions) from the public code, and `SHA256SUMS.txt` lists the checksums.

More on the extension, the local endpoint and native messaging: [extension/README.md](extension/README.md).

## Performance

Measured on an 8-core PC (CPU as a share of the whole machine):

| | Ferry | aria2-next | Total |
|---|---|---|---|
| Idle, window open | 0.05% CPU · 37 MB | 0% · 12–26 MB | ~0.07% CPU · 50–65 MB |
| Two downloads at 65 MB/s, window open | 0.5% · 39 MB | 1.6% · 46–51 MB | ~2% CPU · ~90 MB |
| Three downloads, window in the tray | 0.02% · 39 MB | 1.6% · 49–74 MB | ~1.7% CPU · 85–110 MB |

Ferry's own private memory is 11–13 MB; the rest of its working set is shared Windows code.

## Build

Requires Rust (MSVC toolchain) on Windows.

```powershell
$env:CARGO_TARGET_DIR = "$env:TEMP\ferry-target"   # avoids Windows' 260-character path limit
cargo build --release
python tools/pack_extension.py                      # dist/extension-chrome and dist/extension-firefox
```

The installer is its own crate (`crates/setup`). It carries every file of the folder in `FERRY_PAYLOAD` (without it: `target/release/ferry.exe` and `builds/aria2-next.exe`):

```powershell
$env:FERRY_PAYLOAD = "C:\path\to\folder-with-ferry-and-aria2"
cargo build --release -p ferry-setup                 # target/release/Ferry-Setup.exe
```

Put `aria2-next.exe` from the [aria2-next releases](https://github.com/AnInsomniacy/aria2-next/releases) next to `ferry.exe` (or point the `FERRY_ARIA2` environment variable to it). Ferry also works with the original `aria2c.exe`.

- `tools/make_icon.py` (needs Pillow) draws the logo and writes everything in `assets/`, including the icon, version information and manifest built into the exe.
- `tools/third_party.py` writes the licence notices of every crate in the program.
- Pushing a `v*` tag builds the installer and the zip and publishes them (`.github/workflows/build.yml`).

## License

Ferry is free software under the [GNU General Public License v3.0](LICENSE).

- The interface uses [Slint](https://slint.dev) under its GPL-3.0 licence.
- [aria2-next](https://github.com/AnInsomniacy/aria2-next) (© aria2 and aria2-next contributors, GPL-2.0-or-later) is shipped next to Ferry as a separate program, with its licence in `ARIA2-NEXT-COPYING.txt`; its source code is at https://github.com/AnInsomniacy/aria2-next.
- The other Rust crates are MIT, Apache-2.0, BSD, Zlib, ISC, BSL-1.0 or Unicode licensed; their notices are in `THIRD-PARTY-LICENSES.txt` in each release.
