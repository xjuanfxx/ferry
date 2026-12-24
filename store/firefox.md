# Ferry on addons.mozilla.org

What to paste in the listing. The add-on (`ferry-browser@ferry.app`) is
already in the Developer Hub from the unlisted signing; the listed version
is a new version of that same add-on, not a new add-on.

## Upload

Developer Hub → **Manage My Submissions** → *Ferry* → **Upload New Version**
→ **On this site** (check it: an add-on that only has unlisted versions may
default to "On your own") → `dist/ferry-extension-firefox.zip`
(`python tools/pack_extension.py`). Source code: **No** (nothing is minified
or generated). Compatibility: Firefox for desktop only (not Android).

## Listing

**Name:** Ferry

**Add-on URL:** `ferry`

**Summary** (250 characters max):

> Sends your downloads to Ferry, a free download manager for Windows and Linux: faster, resumable downloads with the site's cookies, and videos from the page. Needs the Ferry app (github.com/xjuanfxx/ferry).

**Description:**

> Ferry is a free, open-source download manager for Windows and Linux. This extension connects Firefox to it.
>
> **What it does**
> - Downloads you start in Firefox go to Ferry, with the site's cookies and the page they came from, so links that need you signed in still work.
> - A small button over videos, the toolbar popup and the right-click menu send a page's video or audio to Ferry, which asks the quality and where to save it.
> - If Ferry is closed, the extension opens it in the tray.
> - You can leave small files or chosen sites to Firefox, or turn the extension off from its popup.
>
> **Needs the Ferry app**
> The extension does nothing on its own: install Ferry, for Windows or Linux, from https://github.com/xjuanfxx/ferry/releases (Settings → Browser can also add this extension for you).
>
> **Privacy**
> Nothing is collected or sent anywhere else. The extension only talks to Ferry on your own computer (127.0.0.1 and Firefox's native messaging). No analytics, no accounts, no remote servers.
>
> Open source (GPL-3.0): https://github.com/xjuanfxx/ferry

**Categories:** Download Management

**Tags:** download manager, downloads, video, windows, linux

**Support site:** https://github.com/xjuanfxx/ferry/issues

**Homepage:** https://xjuanfxx.github.io/ferry/

**License:** GNU General Public License v3.0

**This add-on requires payment, non-free services or software, or additional hardware:** No (Ferry is free). Mention in the description that it needs the Ferry app (done above).

**Privacy policy** (paste as text):

> Ferry for Firefox does not collect, store or transmit any personal data to the developer or to third parties.
>
> To hand a download over, the extension sends the download's address, file name, size, the page it came from and that site's cookies to the Ferry application running on the same computer, through Firefox's native messaging and a local connection to 127.0.0.1. This information never leaves your computer through the extension. Ferry then downloads the file directly from the site, as Firefox would.
>
> Settings (on/off, open Ferry when closed) are kept in Firefox's local extension storage. There is no analytics, tracking or remote server.

**Screenshots** (1280×800, in this order, with these captions):

1. `store/ferry-firefox-1.png`: "Downloads you start in Firefox go to Ferry, with the site's cookies, so they're faster and can be resumed." / "Las descargas que empiezas en Firefox van a Ferry, con las cookies del sitio, así son más rápidas y se pueden reanudar."
2. `store/ferry-firefox-2.png`: "The toolbar popup: catch downloads, open Ferry when it's closed, the button on videos." / "El popup de la barra: capturar descargas, abrir Ferry si está cerrado, el botón en los vídeos."
3. `store/ferry-firefox-3.png`: "Ferry can also save a page's video: a small button appears over it." / "Ferry también puede guardar el vídeo de una página: aparece un botoncito encima."
4. `store/ferry-firefox-4.png`: "Choose video or audio and the quality, or let Ferry use your saved preset." / "Elige vídeo o audio y la calidad, o deja que Ferry use tu preset guardado."

The video frame is Big Buck Bunny (© Blender Foundation, CC BY 3.0). The downloads in the first one are from a local test server.

## Spanish (Add a localization → Español)

**Summary:**

> Envía tus descargas a Ferry, un gestor de descargas gratuito para Windows y Linux: descargas más rápidas y reanudables con las cookies del sitio, y vídeos de la página. Necesita la app Ferry (github.com/xjuanfxx/ferry).

**Description:**

> Ferry es un gestor de descargas gratuito y de código abierto para Windows y Linux. Esta extensión conecta Firefox con él.
>
> **Qué hace**
> - Las descargas que empiezas en Firefox van a Ferry, con las cookies del sitio y la página de origen, así que los enlaces que piden iniciar sesión siguen funcionando.
> - Un botón pequeño sobre los vídeos, el popup de la barra y el menú del clic derecho envían el vídeo o el audio de la página a Ferry, que pregunta la calidad y dónde guardarlo.
> - Si Ferry está cerrado, la extensión lo abre en la bandeja.
> - Puedes dejar a Firefox los archivos pequeños o los sitios que elijas, o desactivar la extensión desde su popup.
>
> **Necesita la app Ferry**
> La extensión no hace nada sola: instala Ferry, para Windows o Linux, desde https://github.com/xjuanfxx/ferry/releases (en Ajustes → Navegador también puede añadir esta extensión por ti).
>
> **Privacidad**
> No se recoge ni se envía nada a ningún otro sitio. La extensión solo habla con Ferry en tu propio ordenador (127.0.0.1 y la mensajería nativa de Firefox). Sin analíticas, sin cuentas, sin servidores remotos.
>
> Código abierto (GPL-3.0): https://github.com/xjuanfxx/ferry

## Notes to reviewer

> This extension is the browser side of Ferry, an open-source download manager for Windows and Linux (https://github.com/xjuanfxx/ferry). To test it, install Ferry from the latest release (on Windows, Ferry-Setup.exe, per user, no admin; on Linux, Ferry-x86_64.AppImage), open it once (it registers its native messaging host, `com.ferry.app`), then start any download in Firefox: it appears in Ferry instead.
>
> Permissions:
> - `downloads`: to see downloads Firefox starts and hand them to Ferry (the Firefox download is cancelled once Ferry takes it; small files and sites the user lists stay in Firefox).
> - `cookies`: the link's cookies go with it to Ferry, so downloads that need the user signed in work.
> - `nativeMessaging`: to reach Ferry, and to open it in the tray when it is closed.
> - `<all_urls>` and the content script: the button over videos on any site, and reading the cookies of any download's site.
> - `webRequest`: to notice video stream playlists (.m3u8/.mpd) a page loads, so the popup can offer them. Read only, nothing is blocked or changed.
> - `contextMenus`: "Download with Ferry" on links and videos.
> - `storage`: the on/off and "open Ferry" settings; session storage for the streams found per tab.
> - `alarms`: a once-a-minute local check that Ferry is running, for the popup's status.
>
> Everything goes to 127.0.0.1 (Ferry's local server, port 17860) or native messaging. No remote servers. The source is plain JavaScript, not minified or bundled; the same files are in the repository's `extension/` folder.
