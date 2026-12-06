<p align="center"><img src="icons/icon128.png" width="88" alt="Ferry"></p>

<h1 align="center">Ferry for your browser</h1>

<p align="center">Sends the downloads you start in the browser to <a href="https://github.com/xjuanfxx/ferry">Ferry</a>, with the site's cookies, so they download faster and still work when you need to be signed in.</p>

<p align="center">
  <img alt="Chrome" src="https://img.shields.io/badge/Chrome-✓-e8b26a?style=flat-square">
  <img alt="Edge" src="https://img.shields.io/badge/Edge-✓-e8b26a?style=flat-square">
  <img alt="Brave" src="https://img.shields.io/badge/Brave-✓-e8b26a?style=flat-square">
  <img alt="Vivaldi" src="https://img.shields.io/badge/Vivaldi-✓-e8b26a?style=flat-square">
  <img alt="Firefox" src="https://img.shields.io/badge/Firefox-✓-e8b26a?style=flat-square">
</p>

<br>

It works in Chrome, Edge, Brave, Vivaldi and other Chromium browsers (Manifest V3), and in Firefox (Manifest V2, which Firefox still fully supports and which grants site access at install).

## 📦 Install

The easy way is from Ferry itself: **Settings → Browser**, then pick your browser. Ferry writes the extension to a folder, copies its path and opens the browser's extensions page. Until the extension is in the stores:

| Browser | Steps |
|---|---|
| **Chrome · Edge · Brave · Vivaldi** | Turn on **Developer mode**, click **Load unpacked** and paste the folder |
| **Firefox** | **Load Temporary Add-on…** and pick `manifest.json` in the folder. It stays until Firefox closes, until Mozilla signs the add-on |

<details>
<summary>From the source code</summary>

- **Chromium:** open `chrome://extensions` (or `edge://extensions`), turn on *Developer mode*, then *Load unpacked* and pick this `extension` folder, or `dist/extension-chrome` after `python tools/pack_extension.py`.
- **Firefox:** run `python tools/pack_extension.py`, open `about:debugging#/runtime/this-firefox` → *Load Temporary Add-on…* and pick `dist/extension-firefox/manifest.json`.

</details>

## 🎛️ The popup

Click the extension's button to see whether Ferry is connected, how many downloads are running and how fast. It has an **Open Ferry** button and two switches:

- **Catch browser downloads**: off, and the browser downloads as usual.
- **Open Ferry when it's closed**: off, and downloads stay in the browser while Ferry isn't running.

In English and Spanish, following the browser's language.

## ⚙️ How it works

- **Catching a download.** When a download starts, the browser's copy is cancelled. The link goes to Ferry with the site's cookies, the page it came from and the browser's user agent. In Chromium browsers this happens before the file is written and before any *Save as* dialog (`downloads.onDeterminingFilename`). Firefox has no such event, so there it's taken over as soon as it starts.
- **Links Ferry can't use stay in the browser.** Before taking a download, the extension asks Ferry to fetch its first byte with the same cookies (`POST /probe`). Links that work only once (the browser has just used them, like files from game server panels) and sites behind a browser check (Cloudflare) answer "no", so the browser keeps its download, which is already running.
- **In Ferry.** A small window confirms the folder and the name, and what to do if the file already exists. Then a progress popup shows speed and time left, with **Pause** and **Cancel**, and **Open** or **Show in folder** when it's done.
- **Debrid.** Caught downloads are sent marked as `caught`, and Ferry downloads them directly: the browser could already fetch them. Hoster links you send with the right-click menu go through your debrid service, if you have one set up.
- **When Ferry is closed.** The extension starts it in the tray through native messaging, with `ferry.exe` as its own host. If the browser keeps its hosts in a job that ends their children, Ferry asks Explorer to start it instead, so it isn't killed when the host exits.
- **Right-click** a link, image, video or audio → **Download with Ferry**.

The extension ID in Chromium is fixed by the `key` in `manifest.json`: `ebcelebbmdemhjeiemjlphphofkflbeo`. In Firefox it's `ferry-browser@ferry.app`.

## 🔌 For developers

### Native messaging host

On every start, Ferry writes `%APPDATA%\Ferry\native\chrome.json` and `firefox.json` and points these per-user registry keys at them (no admin rights):

```
HKCU\Software\Google\Chrome\NativeMessagingHosts\com.ferry.app
HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.ferry.app
HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.ferry.app
HKCU\Software\Chromium\NativeMessagingHosts\com.ferry.app
HKCU\Software\Vivaldi\NativeMessagingHosts\com.ferry.app
HKCU\Software\Mozilla\NativeMessagingHosts\com.ferry.app
```

When the browser runs `ferry.exe` as the host, it shows no window. It starts Ferry in the tray if needed, waits for the local endpoint and hands the download over. Messages: `{"cmd":"ping"}` and `{"cmd":"add", ...the same fields as /add}`.

### Local endpoint

Ferry listens on `http://127.0.0.1:17860`, only on this computer. Web pages can't use it. Requests must carry an `X-Ferry` header, which forces a CORS preflight that Ferry always refuses, and requests from web-page origins are refused too.

| Endpoint | Body | Answer / effect |
|---|---|---|
| `POST /ping` | – | `{"app":"ferry","version":"…","active":n,"speed":bytes_per_s}` |
| `POST /add` | `{"urls":[…], "filename", "referrer", "cookies", "userAgent", "dir", "size", "caught", "show"}` | Starts the downloads. `"caught": true` means the browser was already downloading it, so no debrid. `"show": true` brings the window up and uses the link bar instead, as a second `ferry.exe` does |
| `POST /probe` | `{"url", "cookies", "referrer", "userAgent"}` | `{"ok": true}` if the link works for Ferry too, or `{"ok": false, "reason": "once" \| "check" \| "denied" \| "busy"}` and the browser keeps the download |
| `POST /show` | – | Brings the window to the front |
