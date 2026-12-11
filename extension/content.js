// Ferry: a small "Download" button over videos on any page (while the
// pointer is over one). It sends the page (or the embedded player) to Ferry,
// whose video add-on asks which quality to get. Off in the popup.
(() => {
  if (window.__ferryVideoButton) return;
  window.__ferryVideoButton = true;
  const api = globalThis.browser ?? globalThis.chrome;
  const es = (navigator.language || "").toLowerCase().startsWith("es");
  const T = es
    ? { get: "Descargar", sent: "Enviado a Ferry", off: "Ferry no está abierto", tip: "Descargar este vídeo con Ferry" }
    : { get: "Download", sent: "Sent to Ferry", off: "Ferry isn't open", tip: "Download this video with Ferry" };

  let enabled = true;
  api.storage.local.get("overlay").then((v) => (enabled = v.overlay ?? true)).catch(() => {});
  api.storage.onChanged.addListener((c) => {
    if (c.overlay) {
      enabled = c.overlay.newValue ?? true;
      if (!enabled) hide();
    }
  });

  // The button lives in a closed shadow root: the page's styles can't touch it.
  let host = null;
  let btn = null;
  let label = null;
  function build() {
    host = document.createElement("ferry-video-button");
    host.style.cssText = "all:initial;position:fixed;z-index:2147483647;top:0;left:0;display:none;";
    const root = host.attachShadow({ mode: "closed" });
    root.innerHTML = `<style>
      button {
        all: initial; box-sizing: border-box; cursor: pointer;
        display: inline-flex; align-items: center; height: 26px; padding: 0 3px;
        border-radius: 999px; border: 1px solid #e8b26a55;
        background: #0c0c0ee0; color: #ededef; backdrop-filter: blur(8px);
        font: 600 12px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
        box-shadow: 0 4px 14px #0006; transition: background .12s, transform .08s;
      }
      button:hover, button.busy { background: #1a1712f0; border-color: #e8b26a; padding-right: 10px; }
      button:active { transform: scale(.96); }
      .ic { flex: none; width: 18px; height: 18px; border-radius: 999px; display: grid; place-items: center; background: #e8b26a; color: #17130c; }
      svg { width: 11px; height: 11px; }
      /* Only the icon until the pointer is on it. */
      .t { max-width: 0; overflow: hidden; white-space: nowrap; transition: max-width .18s ease, margin .18s ease; }
      button:hover .t, button.busy .t { max-width: 160px; margin-left: 6px; }
    </style><button title="${T.tip}"><span class="ic"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M3.5 13.5h9"/></svg></span><span class="t"></span></button>`;
    btn = root.querySelector("button");
    label = root.querySelector(".t");
    label.textContent = T.get;
    btn.addEventListener("mouseenter", () => clearTimeout(hideTimer));
    btn.addEventListener("click", send);
    (document.body || document.documentElement).appendChild(host);
  }

  let current = null;
  let hideTimer = 0;
  let busy = false;

  function hide() {
    if (host && !busy) host.style.display = "none";
    current = null;
  }

  function place(v) {
    const r = v.getBoundingClientRect();
    host.style.display = "block";
    // Right edge stays put while the label grows to the left.
    host.style.left = "auto";
    host.style.right = Math.max(4, innerWidth - Math.min(r.right, innerWidth) + 10) + "px";
    host.style.top = Math.max(4, r.top + 10) + "px";
  }

  // Big enough and on screen: not thumbnails or hidden players.
  function usable(v) {
    // Hover previews in lists (YouTube's home, and any video inside a link):
    // the button would send the list page, not that video.
    if (v.closest("a[href], ytd-video-preview, #inline-player, ytd-thumbnail, ytd-rich-grid-media")) return false;
    const r = v.getBoundingClientRect();
    return r.width >= 220 && r.height >= 120 && r.bottom > 0 && r.top < innerHeight && getComputedStyle(v).visibility !== "hidden";
  }

  // Players lay their own layers over the <video>: look by position.
  function videoAt(x, y) {
    for (const v of document.querySelectorAll("video")) {
      const r = v.getBoundingClientRect();
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom && usable(v)) return v;
    }
    return null;
  }

  let pending = false;
  document.addEventListener(
    "mousemove",
    (e) => {
      if (!enabled || pending || document.fullscreenElement) return;
      pending = true;
      requestAnimationFrame(() => {
        pending = false;
        const v = videoAt(e.clientX, e.clientY);
        if (v) {
          if (!host) build();
          clearTimeout(hideTimer);
          current = v;
          if (!busy) label.textContent = T.get;
          place(v);
        } else if (current) {
          clearTimeout(hideTimer);
          hideTimer = setTimeout(hide, 600);
        }
      });
    },
    { passive: true },
  );
  // Any scroll (the page or a panel inside it, like Instagram's reels):
  // the video moves under the button, so hide it until the pointer moves.
  document.addEventListener("scroll", () => !busy && hide(), { capture: true, passive: true });
  addEventListener("wheel", () => !busy && hide(), { passive: true });
  addEventListener("resize", () => !busy && hide(), { passive: true });
  document.addEventListener("fullscreenchange", hide);

  async function send(e) {
    e.preventDefault();
    e.stopPropagation();
    if (busy) return;
    busy = true;
    // The page itself (yt-dlp knows the site), or the embedded player with
    // the page it sits in.
    const top = window === window.top;
    const url = location.href;
    const referrer = top ? location.href : document.referrer || location.href;
    let ok = false;
    try {
      const r = await api.runtime.sendMessage({ cmd: "video", url, referrer });
      ok = !!(r && r.ok);
    } catch {}
    btn.classList.add("busy");
    label.textContent = ok ? T.sent : T.off;
    setTimeout(() => {
      busy = false;
      btn.classList.remove("busy");
      label.textContent = T.get;
      if (!current) hide();
    }, 1800);
  }
})();
