// Ferry browser extension (Chrome / Edge, Manifest V3).
//
// When the browser starts a download and Ferry is running, the browser's copy
// is cancelled and the link goes to Ferry together with the cookies, the page
// it came from and the user agent, so links that need you to be signed in
// still work. If Ferry is closed, the browser downloads as usual.

const API = "http://127.0.0.1:17860";

// Links handed back to the browser (Ferry refused them): don't catch them again.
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

async function enabled() {
  const { enabled = true } = await chrome.storage.local.get("enabled");
  return enabled;
}

async function cookiesFor(url) {
  try {
    const list = await chrome.cookies.getAll({ url });
    return list.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

async function sendToFerry(urls, { filename = "", referrer = "" } = {}) {
  return call("/add", {
    urls,
    filename,
    referrer,
    cookies: urls.length === 1 ? await cookiesFor(urls[0]) : "",
    userAgent: navigator.userAgent,
  }, 3000);
}

const catchable = (url) => /^(https?|ftp):/i.test(url || "");

chrome.downloads.onCreated.addListener(async (item) => {
  const url = item.finalUrl || item.url;
  // blob:, data: and similar are made inside the page: only the browser has them.
  if (!catchable(url) || item.state !== "in_progress") return;
  if (skip.has(url)) {
    skip.delete(url);
    return;
  }
  if (!(await enabled())) return;
  if (!(await call("/ping"))) return; // Ferry is not running

  try { await chrome.downloads.cancel(item.id); } catch {}
  try { await chrome.downloads.erase({ id: item.id }); } catch {}

  const ok = await sendToFerry([url], { filename: item.filename, referrer: item.referrer });
  if (!ok) {
    // Ferry went away in the meantime: let the browser have it after all.
    skip.add(url);
    chrome.downloads.download({ url });
  }
});

// Right-click menu on links and media.
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: "ferry-link",
    title: "Download with Ferry",
    contexts: ["link", "image", "video", "audio"],
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const url = info.linkUrl || info.srcUrl;
  if (!catchable(url)) return;
  await sendToFerry([url], { referrer: info.pageUrl || tab?.url || "" });
});
