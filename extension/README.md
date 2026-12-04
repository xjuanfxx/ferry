# Ferry browser extension

Sends the downloads your browser starts to Ferry. Works in Chrome, Edge, Brave, Vivaldi and other Chromium browsers (Manifest V3) and in Firefox (Manifest V2, which Firefox still fully supports and which grants the site access at install).

## Install (for now, unpacked)

Run Ferry once first: it registers itself so the extension can start it later.

**Chrome / Edge / Brave**
1. Open `chrome://extensions` (or `edge://extensions`).
2. Turn on **Developer mode**.
3. Click **Load unpacked** and pick this `extension` folder (or `dist/extension-chrome` after `python tools/pack_extension.py`).

**Firefox** (until the add-on is signed by Mozilla, it stays only until Firefox closes)
1. Run `python tools/pack_extension.py`.
2. Open `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on…** → pick `dist/extension-firefox/manifest.json`.

## How it works

- When a download starts, the browser's copy is cancelled and the link goes to Ferry with the site's cookies, the page it came from and the browser's user agent, so downloads that need you to be signed in still work.
- Ferry starts it right away (no questions; a file that already exists is saved as `name.1.ext`) and shows a small progress window in the corner with **Pause/Resume** and **Cancel**, and **Open** / **Open folder** when it is done.
- If Ferry is closed, the extension starts it in the tray through native messaging (`ferry.exe` is its own host). This can be turned off in the extension's button; then the browser downloads as usual.
- In Chromium browsers the download is taken over before the file is written and before any "Save as" dialog (`downloads.onDeterminingFilename`). Firefox has no such event, so there it is taken over as soon as it starts.
- Right-click a link, image, video or audio → **Download with Ferry**.

The extension ID in Chromium is fixed by the `key` in `manifest.json`: `ebcelebbmdemhjeiemjlphphofkflbeo`. In Firefox it is `ferry-browser@ferry.app`.

### Native messaging host

On every start Ferry writes `%APPDATA%\Ferry\native\chrome.json` and `firefox.json` and points these per-user registry keys at them (no admin rights):

```
HKCU\Software\Google\Chrome\NativeMessagingHosts\com.ferry.app
HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.ferry.app
HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.ferry.app
HKCU\Software\Chromium\NativeMessagingHosts\com.ferry.app
HKCU\Software\Vivaldi\NativeMessagingHosts\com.ferry.app
HKCU\Software\Mozilla\NativeMessagingHosts\com.ferry.app
```

When the browser runs `ferry.exe` as the host, it shows no window: it starts Ferry with `--background` if needed, waits for the local endpoint and hands the download over. Messages: `{"cmd":"ping"}` and `{"cmd":"add", ...same fields as /add}`.

### Local endpoint

Ferry listens on `http://127.0.0.1:17860`, only on this computer. Web pages can't use it: requests must carry an `X-Ferry` header, which forces a CORS preflight that Ferry always refuses, and requests from web-page origins are refused too.

| Endpoint | Body | |
|---|---|---|
| `POST /ping` | – | `{"app":"ferry","version":"…"}` |
| `POST /add` | `{"urls":[…], "filename", "referrer", "cookies", "userAgent", "dir", "show"}` | starts the downloads with a progress popup (`"show": true`: bring the window up and use the link-bar path instead, as a second `ferry.exe` does) |
| `POST /show` | – | brings the window to the front |
