<p align="center"><img src="assets/logo-256.png" width="96" alt="Ferry logo"></p>

<h1 align="center">Ferry</h1>

<p align="center">An ultra-light download manager for Windows. No WebView, about 10 MB of RAM.</p>

Ferry is written in Rust with a [Slint](https://slint.dev) interface drawn by the CPU (software renderer). The downloading itself is done by [aria2-next](https://github.com/AnInsomniacy/aria2-next), which runs alongside it.

## Features

- Segmented downloads (up to 16 connections each) with live speed, progress and time left.
- Paste a link and press Enter; Ctrl+V anywhere fills the link bar.
- Details panel with a 60-second speed graph, free disk space and recent downloads.
- Downloads survive restarts; failed ones can be retried with one click.
- Duplicate check: download again with another name, replace, show the existing one or skip.
- Browser extension for Chrome and Edge: downloads you start in the browser go to Ferry, with the site's cookies (see [extension/](extension/README.md)).
- Tray icon, single instance, update notice.
- English and Spanish.

The plan and progress are in [ROADMAP.md](ROADMAP.md) (in Spanish).

## Build

Requires Rust (MSVC toolchain) on Windows.

```powershell
$env:CARGO_TARGET_DIR = "$env:TEMP\ferry-target"   # avoids Windows' 260-character path limit
cargo build --release
```

Put `aria2-next.exe` from the [aria2-next releases](https://github.com/AnInsomniacy/aria2-next/releases) next to `ferry.exe` (or point the `FERRY_ARIA2` environment variable to it). Ferry also works with the original `aria2c.exe`.

The app icon is drawn by `tools/make_icon.py` (needs Pillow), which writes everything in `assets/`.

## Third-party

aria2-next is © aria2 and aria2-next contributors, licensed under GPL-2.0. Ferry runs it as a separate program; its source code is at https://github.com/AnInsomniacy/aria2-next.
