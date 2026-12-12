// Ferry browser extension (Chrome / Edge / Brave: Manifest V3; Firefox: MV2).
//
// When the browser starts a download, the browser's copy is cancelled and the
// link goes to Ferry together with the cookies, the page it came from and the
// user agent, so links that need you to be signed in still work. Ferry asks
// where to save it, then shows a small progress window.
//
// Ferry is reached on http://127.0.0.1:17860. If it is closed, the extension
// asks the native messaging host (ferry.exe itself) to start it in the tray.
// If that fails too, the browser downloads as usual.

const api = globalThis.browser ?? globalThis.chrome;
const API = "http://127.0.0.1:17860";
const HOST = "com.ferry.app";

// Links handed back to the browser: don't catch them again.
const skip = new Set();

async function call(path, body, timeoutMs = 800) {
  const ctl = new AbortController();
  const t = setTimeout(() => ctl.abort(), timeoutMs);
  try {
    const res = await fetch(API + path, {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Ferry": "1" },
      body: JSON.stringify(body ?? {}),
      signal: ctl.signal,
    });
    return res.ok ? await res.json() : null;
  } catch {
    return null;
  } finally {
    clearTimeout(t);
  }
}

// Ask ferry.exe (native messaging host) to start Ferry and take the message.
async function viaHost(message, timeoutMs = 15000) {
  try {
    const reply = await Promise.race([
      api.runtime.sendNativeMessage(HOST, message),
      new Promise((resolve) => setTimeout(() => resolve(null), timeoutMs)),
    ]);
    return reply && reply.ok ? reply : null;
  } catch {
    return null; // host not installed (Ferry never ran) or failed
  }
}

async function settings() {
  const { enabled = true, launch = true } = await api.storage.local.get(["enabled", "launch"]);
  return { enabled, launch };
}

async function cookiesFor(url) {
  try {
    const list = await api.cookies.getAll({ url });
    return list.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

async function payload(urls, filename = "", referrer = "", size = 0, cookies = null) {
  return {
    urls,
    size: size > 0 ? size : 0,
    filename: (filename || "").split(/[\\/]/).pop(),
    referrer,
    cookies: urls.length === 1 ? (cookies ?? (await cookiesFor(urls[0]))) : "",
    userAgent: navigator.userAgent,
  };
}

/** Sends links to Ferry, starting it if needed. True when Ferry took them.
 *  `cookies`: the link's cookies when they were already read. */
async function sendToFerry(urls, filename, referrer, size = 0, caught = false, cookies = null) {
  const body = await payload(urls, filename, referrer, size, cookies);
  // A download the browser already started: Ferry fetches it as it is,
  // without a debrid service.
  body.caught = caught;
  if (await call("/add", body, 3000)) return true;
  const { launch } = await settings();
  if (!launch) return false;
  return !!(await viaHost({ cmd: "add", ...body }));
}

/** Is Ferry there to take a download (starting it when allowed)? */
async function ferryReady() {
  if (await call("/ping")) return true;
  const { launch } = await settings();
  return launch && !!(await viaHost({ cmd: "ping" }));
}

const catchable = (url) => /^(https?|ftp):/i.test(url || "");

// Does the link also work for Ferry? Some don't: links that work only once
// (the browser has just used it, e.g. game server panels) and sites behind a
// browser check (Cloudflare). Those stay with the browser, whose download is
// already running. Ferry asks for the first byte with the browser's cookies;
// an older Ferry (or no answer) means yes, as before.
function probe(item, url, cookies) {
  const size = item.totalBytes > 0 ? item.totalBytes : item.fileSize > 0 ? item.fileSize : 0;
  return call("/probe", { url, cookies, size, referrer: item.referrer || "", userAgent: navigator.userAgent }, 6000);
}

/** Take this download? The answer, with the link's cookies (read once). */
async function shouldCatch(item) {
  const url = item.finalUrl || item.url;
  // blob:, data: and similar are made inside the page: only the browser has them.
  if (!catchable(url)) return { yes: false };
  if (skip.has(url)) {
    skip.delete(url);
    return { yes: false };
  }
  const { enabled } = await settings();
  if (!enabled) return { yes: false };
  const cookies = await cookiesFor(url);
  // The probe's answer also says Ferry is there: no separate /ping first.
  let r = await probe(item, url, cookies);
  if (!r) {
    // No answer: Ferry is closed (start it if allowed) or too old for /probe.
    if (!(await ferryReady())) return { yes: false };
    r = await probe(item, url, cookies);
  }
  return { yes: !r || r.ok !== false, cookies };
}

async function takeOver(item, cookies = null) {
  const url = item.finalUrl || item.url;
  try { await api.downloads.cancel(item.id); } catch {}
  try { await api.downloads.erase({ id: item.id }); } catch {}
  const ok = await sendToFerry([url], item.filename, item.referrer || "", item.totalBytes || item.fileSize || 0, true, cookies);
  if (!ok) {
    // Ferry went away in the meantime: let the browser have it after all.
    skip.add(url);
    api.downloads.download({ url });
  }
}

if (api.downloads.onDeterminingFilename) {
  // Chromium: decide before the file is written and before any "Save as"
  // dialog, so nothing flashes in the browser.
  api.downloads.onDeterminingFilename.addListener((item, suggest) => {
    shouldCatch(item).then(({ yes, cookies }) => {
      if (yes) {
        takeOver(item, cookies);
      } else {
        suggest();
      }
    });
    return true; // we answer asynchronously
  });
} else {
  // Firefox has no onDeterminingFilename: take it over as soon as it starts.
  api.downloads.onCreated.addListener(async (item) => {
    if (item.state !== "in_progress") return;
    const { yes, cookies } = await shouldCatch(item);
    if (yes) {
      await takeOver(item, cookies);
      try { await api.downloads.removeFile(item.id); } catch {}
    }
  });
}

/** A video page (or stream) for Ferry's video add-on (yt-dlp): Ferry
 *  asks which quality to get. */
async function videoBody(url, referrer, title, kind = "") {
  const body = await payload([url], "", referrer);
  body.video = true;
  // "video" or "audio": Ferry uses its preset for it, or opens the dialog on it.
  body.kind = kind;
  // A name for the download when Ferry starts it right away (a preset).
  body.title = (title || "").slice(0, 300);
  // Sites check their cookies per domain (Vimeo, Instagram…): send them
  // whole so Ferry can hand yt-dlp a cookies file.
  try {
    const list = await api.cookies.getAll({ url });
    body.cookieJar = list.map((c) => ({
      domain: c.domain, path: c.path, secure: c.secure, hostOnly: c.hostOnly,
      expirationDate: c.expirationDate || 0, name: c.name, value: c.value,
    }));
  } catch {}
  return body;
}

async function sendVideo(url, referrer, title = "", kind = "") {
  const body = await videoBody(url, referrer, title, kind);
  if (await call("/add", body, 3000)) return true;
  const { launch } = await settings();
  return launch && !!(await viaHost({ cmd: "add", ...body }));
}

// Right-click menu on links and media, and "Download video" anywhere on a page.
const es = (navigator.language || "").toLowerCase().startsWith("es");
api.runtime.onInstalled.addListener(() => {
  api.contextMenus.removeAll(() => {
    api.contextMenus.create({
      id: "ferry-link",
      title: es ? "Descargar con Ferry" : "Download with Ferry",
      contexts: ["link", "image", "video", "audio"],
    });
    api.contextMenus.create({
      id: "ferry-video",
      title: es ? "Descargar vídeo con Ferry" : "Download video with Ferry",
      contexts: ["page", "video", "link", "frame"],
    });
    api.contextMenus.create({
      id: "ferry-audio",
      title: es ? "Descargar audio con Ferry" : "Download audio with Ferry",
      contexts: ["page", "video", "audio", "link", "frame"],
    });
  });
});

api.contextMenus.onClicked.addListener(async (info, tab) => {
  const page = info.pageUrl || tab?.url || "";
  if (info.menuItemId === "ferry-video" || info.menuItemId === "ferry-audio") {
    // A link to a video page, a <video> with a real address (not blob:),
    // or else the page (or frame) itself.
    const url = [info.linkUrl, info.srcUrl, info.frameUrl, page].find(catchable);
    const kind = info.menuItemId === "ferry-audio" ? "audio" : "video";
    if (url) await sendVideo(url, page, url === page ? tab?.title || "" : "", kind);
    return;
  }
  const url = info.linkUrl || info.srcUrl;
  if (!catchable(url)) return;
  await sendToFerry([url], "", page);
});

// Streaming video (HLS .m3u8, DASH .mpd) the page loads: kept per tab so
// the popup can offer it. Chrome's worker sleeps, so they also go in
// session storage where there is one.
const streams = new Map();
const isStream = (url) => /\.(m3u8|mpd)(\?|#|$)/i.test(new URL(url).pathname + "?");
async function streamsOf(tabId) {
  if (!streams.has(tabId) && api.storage.session) {
    const v = await api.storage.session.get("s" + tabId);
    if (v["s" + tabId]) streams.set(tabId, v["s" + tabId]);
  }
  return streams.get(tabId) || [];
}
async function saveStreams(tabId, list) {
  streams.set(tabId, list);
  if (api.storage.session) await api.storage.session.set({ ["s" + tabId]: list });
}
if (api.webRequest) {
  api.webRequest.onBeforeRequest.addListener(
    (d) => {
      if (d.tabId < 0 || !catchable(d.url)) return;
      try {
        if (!isStream(d.url)) return;
      } catch {
        return;
      }
      streamsOf(d.tabId).then((list) => {
        // One per server: the first is the master playlist, the rest are
        // its qualities (yt-dlp offers those from the master).
        const host = new URL(d.url).host;
        if (list.some((u) => new URL(u).host === host)) return;
        if (list.length < 4) saveStreams(d.tabId, [...list, d.url]);
      });
    },
    { urls: ["<all_urls>"], types: ["xmlhttprequest", "media", "other"] },
  );
  api.tabs.onUpdated.addListener((tabId, change) => {
    if (change.url) saveStreams(tabId, []);
  });
  api.tabs.onRemoved.addListener((tabId) => {
    streams.delete(tabId);
    if (api.storage.session) api.storage.session.remove("s" + tabId);
  });
}

// Say hello so Ferry's Settings → Browser shows the extension is there.
// Chrome only wakes this script for an event, so code at the top alone ran
// when the popup opened: hello again when the browser starts, and every
// minute (also covers Ferry opening after the browser).
call("/ping");
api.runtime.onStartup.addListener(() => call("/ping"));
if (api.alarms) {
  api.alarms.create("ferry-hello", { periodInMinutes: 1 });
  api.alarms.onAlarm.addListener((a) => {
    if (a.name === "ferry-hello") call("/ping");
  });
}

// The popup's "Open Ferry" button: start Ferry if needed, then show it.
api.runtime.onMessage.addListener((msg, _sender, reply) => {
  if (msg && msg.cmd === "streams") {
    streamsOf(msg.tabId).then((list) => reply({ streams: list }));
    return true;
  }
  if (msg && msg.cmd === "video") {
    sendVideo(msg.url, msg.referrer || "", msg.title || "", msg.kind || "").then((ok) => reply({ ok }));
    return true;
  }
  // The button showed over a video: Ferry (only if it's running) asks the
  // site already, so the click finds the answer ready.
  if (msg && msg.cmd === "prefetch") {
    videoBody(msg.url, msg.referrer || "", "")
      .then((body) => call("/prefetch", body, 1500))
      .then(() => reply({}), () => reply({}));
    return true;
  }
  if (msg && msg.cmd === "open") {
    (async () => {
      if (!(await call("/ping"))) await viaHost({ cmd: "ping" });
      reply({ ok: !!(await call("/show")) });
    })();
    return true;
  }
  return false;
});
