<p align="center"><img src="docs/og-card.png" width="860" alt="Ferry: Carries everything. Weighs nothing. A screenshot of the app next to the title."></p>

<p align="center">
  <a href="https://github.com/xjuanfxx/ferry/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/xjuanfxx/ferry?color=e8b26a&label=release&style=flat-square"></a>
  <a href="https://github.com/xjuanfxx/ferry/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/xjuanfxx/ferry/total?color=e8b26a&style=flat-square"></a>
  <a href="https://github.com/xjuanfxx/ferry/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/xjuanfxx/ferry/build.yml?style=flat-square"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0b0b0d?style=flat-square">
  <img alt="Linux: AppImage for x86_64" src="https://img.shields.io/badge/Linux-AppImage-0b0b0d?style=flat-square">
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-0b0b0d?style=flat-square"></a>
</p>

<p align="center">
  <a href="https://github.com/sponsors/xjuanfxx"><img alt="Sponsor on GitHub" src="https://img.shields.io/badge/sponsor-GitHub-db61a2?style=flat-square&logo=githubsponsors&logoColor=white"></a>
  <a href="https://ko-fi.com/xjuanfx"><img alt="Support on Ko-fi" src="https://img.shields.io/badge/support-Ko--fi-ff5e5b?style=flat-square&logo=kofi&logoColor=white"></a>
  <a href="https://liberapay.com/xjuanfx"><img alt="Support on Liberapay" src="https://img.shields.io/badge/support-Liberapay-f6c915?style=flat-square&logo=liberapay&logoColor=black"></a>
</p>

<h3 align="center">
  <a href="https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-Setup.exe">⬇️ Download for Windows</a> ·
  <a href="https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-x86_64.AppImage">🐧 Download for Linux</a> ·
  <a href="https://xjuanfxx.github.io/ferry/">🌐 Website</a> ·
  <a href="ROADMAP.md">🗺️ Roadmap</a> ·
  <a href="#-support-ferry">💛 Support</a>
</h3>

<br>

**Ferry** is a download manager for Windows and Linux that splits every file into up to 16 connections and takes over your browser's downloads, in about 40 MB of RAM and with no CPU while it waits. It's native Rust with a [Slint](https://slint.dev) interface drawn by the CPU (no WebView, no Electron). The downloading is done by [aria2-next](https://github.com/AnInsomniacy/aria2-next), running next to it.

<p align="center"><img src="docs/shots/main.png" width="860" alt="Ferry's main window: categories on the left, the download list in the middle and the overview panel on the right"></p>

## ✨ Features

<table>
<tr>
<td width="50%" valign="top">

### ⚡ Fast and resumable
Up to **16 connections per file**, with live speed, progress and time left. Unfinished downloads pick up where they stopped: Ferry saves them before the PC **sleeps, hibernates or shuts down**, and goes on by itself afterwards. A dropped connection is retried on its own, and anything that still fails retries in one click.

</td>
<td width="50%" valign="top">

### 🌐 Takes over the browser
An extension for **Chrome, Edge, Brave, Vivaldi, Opera and Firefox** hands each download to Ferry with the site's cookies, so links that need you to be signed in still work. If Ferry is closed, it opens it in the tray. Right-click any link for *Download with Ferry*; small files or sites you choose can stay with the browser.

</td>
</tr>
<tr>
<td valign="top">

### 🧲 Torrents too
Magnet links and `.torrent` files, peer to peer. Pick only the files you want; they stop when they're complete, or keep sharing up to a ratio or a time you choose. DHT, peer exchange and encryption-only in Settings, and peers, trackers and upload in the details. Ferry can also be the program that opens them.

</td>
<td valign="top">

### 💎 Debrid services
**Real-Debrid, AllDebrid, Premiumize, TorBox and Debrid-Link**, like JDownloader's multihosters. Paste a hoster link and it downloads at full speed through your premium account ([how it decides](#-how-debrid-is-used)), within each service's connection limits.

</td>
</tr>
<tr>
<td valign="top">

### 🗂️ Sorted for you
Video, audio, archives, documents, programs, images and disk images, each in its own subfolder if you like. Finished archives (ZIP, RAR, 7z, TAR, `.tar.gz` and friends, also in parts) are extracted into their own folder with the 7-Zip that comes with Ferry. Tabs for active, queued, done and failed, plus a duplicate check: keep both, replace, show or skip.

</td>
<td valign="top">

### 📊 See what's happening
A 60-second speed graph, free disk space, recent downloads and every detail of the selected file. A small window confirms each browser download, and a progress popup has Pause and Cancel.

</td>
</tr>
<tr>
<td valign="top">

### 🎬 Video and audio from websites
An optional add-on (yt-dlp, ffmpeg and Deno, installed from *Settings → Video*) saves a page's video as MP4 or MKV, or just the audio as MP3, M4A or Opus, streaming video (HLS/DASH) included. Pick the quality each time or save a preset; whole playlists too. A small button over videos sends them from the browser.

</td>
<td valign="top">

### 🔄 Updates itself, stays out of the way
New versions install in one click, checked against the release's checksums; the download engine and the video add-on keep themselves up to date too. It lives in the tray, opens instantly, and comes in light, dark or system theme, in English and Spanish. No account, no ads, no telemetry.

</td>
</tr>
<tr>
<td valign="top">

### ⏰ On your terms
Speed limits for everything or one file, downloads only on the days and hours you pick, and sleep or shut down the PC when everything is done. An HTTP or SOCKS5 proxy, or the system's own.

</td>
<td valign="top">

### 🛡️ Know it's intact
Paste the site's SHA-256, SHA-1 or MD5 when you add a link, or check a finished file against it from the menu. A sound and a notification tell you when something finishes or fails.

</td>
</tr>
</table>

<p align="center">
  <img src="docs/shots/confirm.png" width="400" alt="The Add download window">
  <img src="docs/shots/progress.png" width="370" alt="The progress window">
</p>

## 📦 Install

### Windows 10 and 11

**Download [`Ferry-Setup.exe`](https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-Setup.exe) and run it.** It installs for your user only, in `%LOCALAPPDATA%\Programs\Ferry`, with no admin rights. Optional extras: a desktop shortcut, start with Windows, and opening `.torrent` files and magnet links.

> [!TIP]
> Prefer no installer? [`Ferry-windows-x64.zip`](https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-windows-x64.zip) runs from any folder. Keep `ferry.exe`, `aria2-next.exe` and 7-Zip's `7z.exe` and `7z.dll` together. It gets a notice when there's a new version instead of updating itself.

> [!NOTE]
> Windows SmartScreen or Defender may warn about `ferry.exe` because it's new and not code-signed yet. Every release is built by [GitHub Actions](https://github.com/xjuanfxx/ferry/actions) from the public code, and `SHA256SUMS.txt` lists the checksums.

### Linux

**Download [`Ferry-x86_64.AppImage`](https://github.com/xjuanfxx/ferry/releases/latest/download/Ferry-x86_64.AppImage), allow it to run and open it.** It's a single file with everything inside, and nothing to install:

```bash
chmod +x Ferry-x86_64.AppImage
./Ferry-x86_64.AppImage
```

Keep it in a folder of yours, such as `~/Applications`. Ferry adds itself to the applications menu, can open magnet links and `.torrent` files, and updates itself in one click. It needs a 64-bit PC (x86_64) and glibc 2.35 or newer: Ubuntu 22.04, Debian 12, Fedora, Arch, openSUSE, and anything as recent.

<details>
<summary>What's different on Linux</summary>

- **GNOME** only shows tray icons with an extension, such as [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/). Without it, open Ferry again to bring its window back.
- **A browser installed as Flatpak or Snap** can't open Ferry when it's closed: the browser downloads the file itself. With Ferry open, it works as usual.
- Finished downloads can't be dragged out of Ferry; use *Show in folder*.
- API keys are encrypted with the desktop's keyring (GNOME Keyring or KWallet). Without one, they last until you close Ferry.

Tried on Fedora 45 with GNOME 51 and KDE Plasma 6.8 (Wayland), with Firefox, LibreWolf, Brave and Chromium. Something off on your desktop? [Tell us](https://github.com/xjuanfxx/ferry/issues/new?template=bug.yml).

</details>

### Then, in Ferry

1. **Add the browser extension:** *Settings → Browser*, then pick your browser. Ferry writes the extension to a folder, copies its path and opens the browser's extensions page:
   - **Chrome / Edge / Brave / Vivaldi:** turn on *Developer mode*, click *Load unpacked* and paste the folder.
   - **Firefox** (and Zen, LibreWolf, Floorp, Waterfox): get it from [addons.mozilla.org](https://addons.mozilla.org/firefox/addon/ferry/) and click *Add to Firefox*. It stays installed and updates itself. Or drag [`ferry-extension-firefox.xpi`](https://github.com/xjuanfxx/ferry/releases/latest/download/ferry-extension-firefox.xpi), signed by Mozilla, onto a Firefox window.
2. **Want video?** *Settings → Video → Install* adds yt-dlp, ffmpeg and Deno (about 160 MB, optional).

## 💎 How debrid is used

Add your API keys in *Settings → Debrid*. They're stored encrypted on your PC (with Windows DPAPI, or the desktop's keyring on Linux) and only sent to their own service.

| Link | What happens |
|---|---|
| A hoster link you **paste** or send with **right-click → Download with Ferry** | Goes to the first service that supports its host, then the next one if that fails |
| A download the extension **catches from the browser** | Downloads **directly**: the browser could already fetch it |
| A host listed under **Never use for** (e.g. `bzzhr.to, gofile.io`) | Always downloads directly |
| A **magnet or `.torrent`** | Cached ones come straight from the service; the rest go peer to peer. Can be switched off |
| A **folder** (MEGA, 1fichier, MediaFire, Rapidgator, Turbobit) | Read through Real-Debrid or AllDebrid; you pick which files to download |
| A link with a **password** | Ferry asks for it and tries again |

> [!NOTE]
> Debrid-Link, folder links and link passwords are new and were tested against simulated services, not real accounts. If one fails for you, [open an issue](https://github.com/xjuanfxx/ferry/issues/new?template=debrid.yml) (never paste your API key).

## 📈 Performance

Measured on Windows, on an 8-core PC (CPU as a share of the whole machine):

| | Ferry | aria2-next | Total |
|---|---|---|---|
| Idle, window open | 0.05% CPU · 37 MB | 0% · 12–26 MB | **~0.07% CPU · 50–65 MB** |
| Two downloads at 65 MB/s, window open | 0.5% · 39 MB | 1.6% · 46–51 MB | **~2% CPU · ~90 MB** |
| Three downloads, window in the tray | 0.02% · 39 MB | 1.6% · 49–74 MB | **~1.7% CPU · 85–110 MB** |

Ferry's own private memory is 11–16 MB; the rest of its working set is shared Windows code. On Linux (Fedora 45, KDE Plasma) Ferry took 37–49 MB, without the engine.

**Extracting is the heavy part.** While an archive is being extracted, the bundled 7-Zip runs on its own and uses far more than Ferry. Measured on the same PC (i5-10300H, 8 threads, NVMe), a 573 MiB 7z that unpacks to 1 GiB:

| | Time | 7-Zip CPU (average / peak) | 7-Zip memory (peak) |
|---|---|---|---|
| *Fast* mode (all threads) | 4.1 s | 33% / 71% | up to 1.6 GB |
| *Light* mode (2 threads, low priority) | 5.5 s | 20% / 25% | 0.4 GB |

It's over in seconds and 7-Zip closes when it's done. *Light* is the default: one archive at a time, two threads, below-normal priority, so the PC stays responsive. *Fast* extracts everything at once with every thread. Pick one, or turn extraction off, in *Settings → Downloads*.

## 🗺️ Roadmap

The short version; the full, detailed one (in Spanish) is [ROADMAP.md](ROADMAP.md).

**Downloads**
- [x] Multi-connection, resumable downloads that survive restarts
- [x] Progress saved before sleep, hibernation and shutdown, and downloads that go on by themselves
- [x] Speed limits, a schedule by hours and weekdays, sleep or shut down when done
- [x] Automatic retries, HTTP and SOCKS5 proxies, checksum checks
- [x] Categories with their own folders, auto-extraction (ZIP, RAR, 7z, TAR) with saved passwords
- [x] High, normal and low priority queues
- [x] Connection details per download: pieces, connections, server, headers
- [x] Import a list of links from a text file

**Browser**
- [x] Extension for Chrome, Edge, Brave, Vivaldi, Opera and Firefox: catches downloads with the site's cookies
- [x] Opens Ferry in the tray when it's closed; small files or chosen sites can stay with the browser
- [x] Firefox extension signed by Mozilla and listed on addons.mozilla.org
- [ ] The extension in the Chrome Web Store and Edge Add-ons

**Torrents and debrid**
- [x] Magnets and `.torrent` files, picking files, seeding up to a ratio or time
- [x] Real-Debrid, AllDebrid, Premiumize and TorBox, with fallback between them and their limits respected
- [x] Debrid-Link
- [x] Folder links (MEGA, 1fichier…) through Real-Debrid or AllDebrid, and password-protected links

**Video**
- [x] Video and audio from websites as an optional add-on (yt-dlp + ffmpeg + Deno), streaming video (HLS/DASH) included
- [x] Quality presets, playlists, a download button over videos

**Polish**
- [x] Installer, one-click updates, light, dark and system themes
- [x] English and Spanish
- [ ] More languages, translated by the community: [add yours with one file](lang/README.md)
- [ ] A code-signed `ferry.exe`
- [x] **Linux**, as an AppImage that updates itself
- [ ] A Flatpak for Linux
- [ ] macOS

## 💛 Support Ferry

Ferry is free and stays free. If it saves you time, you can help keep it going:

- [GitHub Sponsors](https://github.com/sponsors/xjuanfxx)
- [Ko-fi](https://ko-fi.com/xjuanfx)
- [Liberapay](https://liberapay.com/xjuanfx)

A star, a bug report or telling a friend helps too.

## 🛠️ Build

<details>
<summary>Requires Rust: the MSVC toolchain on Windows, a C compiler and fontconfig on Linux.</summary>

**Windows**

```powershell
$env:CARGO_TARGET_DIR = "$env:TEMP\ferry-target"   # avoids Windows' 260-character path limit
cargo build --release
python tools/pack_extension.py                      # dist/extension-chrome and dist/extension-firefox
```

The installer is its own crate (`crates/setup`). It carries every file in the `FERRY_PAYLOAD` folder (without it: `target/release/ferry.exe`, `builds/aria2-next.exe` and `LICENSE`):

```powershell
$env:FERRY_PAYLOAD = "C:\path\to\folder-with-ferry-and-aria2"
cargo build --release -p ferry-setup                 # target/release/Ferry-Setup.exe
```

Put `aria2-next.exe` from the [aria2-next releases](https://github.com/AnInsomniacy/aria2-next/releases) next to `ferry.exe`, or point the `FERRY_ARIA2` environment variable to it. Ferry also works with the original `aria2c.exe`.

For extracting archives, put `7z.exe` and `7z.dll` from [7-Zip](https://github.com/ip7z/7zip/releases) next to `ferry.exe` (the release takes them from the official x64 `.msi`), or point `FERRY_7Z` to a `7z.exe`. An installed 7-Zip also works.

**Linux**

```bash
sudo apt install build-essential pkg-config libfontconfig1-dev   # Debian, Ubuntu
cargo build --release
tools/appimage.sh                                    # dist/Ferry-x86_64.AppImage; what it needs is at its top
```

Without the AppImage, put `aria2-next` from the [aria2-next releases](https://github.com/AnInsomniacy/aria2-next/releases) and 7-Zip's `7zz` next to `ferry`.

**Tools**

- `tools/make_icon.py` (needs Pillow) draws the logo and writes everything in `assets/`, including the icon, version information and manifest built into the exe.
- `tools/third_party.py` writes the licence notices of every crate in the program.
- `tools/og_card.mjs` renders `docs/og-card.png` from `docs/og/card.html`.
- Pushing a `v*` tag builds the installer, the zip and the AppImage and publishes them (`.github/workflows/build.yml`).

</details>

More on the extension, the local endpoint and native messaging: [extension/README.md](extension/README.md).

## 📜 License

Ferry is free software under the [GNU General Public License v3.0](LICENSE).

- The interface uses [Slint](https://slint.dev) under its GPL-3.0 licence.
- [aria2-next](https://github.com/AnInsomniacy/aria2-next) (© aria2 and aria2-next contributors, GPL-2.0-or-later) ships next to Ferry as a separate program. Its licence is in `ARIA2-NEXT-COPYING.txt` and its source code is at https://github.com/AnInsomniacy/aria2-next.
- [7-Zip](https://www.7-zip.org) (© Igor Pavlov, GNU LGPL with the unRAR restriction) ships next to Ferry (`7z.exe` and `7z.dll`, or `7zz` on Linux), a separate program that extracts finished archives. Its licence is in `7-ZIP-LICENSE.txt` and its source code is at https://github.com/ip7z/7zip.
- The other Rust crates are under the MIT, Apache-2.0, BSD, Zlib, ISC, BSL-1.0 or Unicode licences. Their notices are in `THIRD-PARTY-LICENSES.txt` in each release; the AppImage has every licence in `usr/share/doc/ferry` (`--appimage-extract` takes them out).
