# Ferry browser extension

Sends the downloads your browser starts to Ferry. Chrome, Edge, Brave and other Chromium browsers (Manifest V3). Firefox comes later.

## Install (for now, unpacked)

1. Open `chrome://extensions` (or `edge://extensions`).
2. Turn on **Developer mode**.
3. Click **Load unpacked** and pick this `extension` folder.

## How it works

- When a download starts and Ferry is running, the browser's copy is cancelled and the link goes to Ferry together with the site's cookies, the page it came from and the browser's user agent, so downloads that need you to be signed in still work.
- If Ferry is closed, the browser downloads as usual.
- Right-click a link, image, video or audio → **Download with Ferry**.
- The toolbar button shows whether Ferry is running and has a switch to stop catching downloads.

Ferry listens on `http://127.0.0.1:17860`, only on this computer. Web pages can't use it: requests must carry an `X-Ferry` header, which forces a CORS preflight that Ferry always refuses, and requests from web-page origins are refused too.

| Endpoint | Body | |
|---|---|---|
| `POST /ping` | – | `{"app":"ferry","version":"…"}` |
| `POST /add` | `{"urls":[…], "filename", "referrer", "cookies", "userAgent", "dir"}` | adds the links (same path as the link bar: duplicate check, category folders) |
| `POST /show` | – | brings the window to the front |
