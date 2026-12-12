// Ferry: a small "Download" button over videos on any page (while the
// pointer is over one); a click on it asks "Video | Audio". It sends the page
// (or the embedded player) to Ferry: its preset for that choice, or the
// quality dialog. Off in the popup.
(() => {
  if (window.__ferryVideoButton) return;
  window.__ferryVideoButton = true;
  const api = globalThis.browser ?? globalThis.chrome;
  const es = (navigator.language || "").toLowerCase().startsWith("es");
  const T = es
    ? { video: "Vídeo", audio: "Audio", sent: "Enviado a Ferry", off: "Ferry no está abierto", tip: "Descargar este vídeo con Ferry" }
    : { video: "Video", audio: "Audio", sent: "Sent to Ferry", off: "Ferry isn't open", tip: "Download this video with Ferry" };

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
    host.style.cssText = "all:initial;position:fixed;z-index:2147483647;top:0;left:0;display:none;will-change:transform;";
    const root = host.attachShadow({ mode: "closed" });
    // Only opacity and transform change (the GPU does those without laying
    // the page out again), and no blur behind it: smooth over a playing video.
    root.innerHTML = `<style>
      .w { position: relative; width: 26px; height: 26px; font: 600 12px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; }
      button {
        all: initial; box-sizing: border-box; cursor: pointer; position: absolute; inset: 0;
        display: grid; place-items: center; border-radius: 50%;
        background: #0c0c0e; border: 1px solid #e8b26a66; box-shadow: 0 3px 10px #0006;
      }
      .ic { width: 18px; height: 18px; border-radius: 50%; display: grid; place-items: center; background: #e8b26a; color: #17130c; transition: transform .1s ease-out; }
      button:active .ic { transform: scale(.88); }
      svg { width: 11px; height: 11px; }
      .t {
        position: absolute; right: 30px; top: 0; height: 26px; padding: 0 10px; box-sizing: border-box;
        display: flex; align-items: center; white-space: nowrap; border-radius: 13px;
        background: #0c0c0e; color: #ededef; border: 1px solid #e8b26a66; box-shadow: 0 3px 10px #0006;
        opacity: 0; transform: translate3d(6px, 0, 0); pointer-events: none;
        transition: opacity .12s ease-out, transform .12s ease-out; will-change: opacity, transform;
      }
      .w.open .t, .w.busy .t { opacity: 1; transform: none; pointer-events: auto; }
      .t { padding: 0 3px; gap: 2px; }
      .k { all: initial; font: inherit; color: #ededef; cursor: pointer; height: 20px; padding: 0 9px; border-radius: 10px; display: flex; align-items: center; }
      .k:hover { background: #e8b26a; color: #17130c; }
      .m { display: none; padding: 0 7px; }
      .w.busy .k { display: none; }
      .w.busy .m { display: block; }
    </style><div class="w"><span class="t"><button class="k" data-k="video"></button><button class="k" data-k="audio"></button><span class="m"></span></span><button title="${T.tip}"><span class="ic"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M3.5 13.5h9"/></svg></span></button></div>`;
    btn = root.querySelector(".w");
    label = root.querySelector(".m");
    for (const k of root.querySelectorAll(".k")) {
      k.textContent = T[k.dataset.k];
      k.title = T.tip;
      k.addEventListener("click", (e) => send(e, k.dataset.k));
    }
    btn.addEventListener("mouseenter", () => clearTimeout(hideTimer));
    // The round button opens (or closes) the choice: video or audio.
    root.querySelector("button:not(.k)").addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (!busy) btn.classList.toggle("open");
    });
    (document.body || document.documentElement).appendChild(host);
  }

  let current = null;
  let hideTimer = 0;
  let busy = false;

  function hide() {
    if (host && !busy) {
      host.style.display = "none";
      btn.classList.remove("open");
    }
    current = null;
  }

  // Moved with a transform, and only when it changes.
  let at = "";
  function place(v) {
    const r = v.getBoundingClientRect();
    const x = Math.round(Math.max(4, Math.min(r.right, innerWidth) - 36));
    const y = Math.round(Math.max(4, r.top + 10));
    const t = `translate3d(${x}px,${y}px,0)`;
    if (t !== at) host.style.transform = at = t;
    if (host.style.display !== "block") host.style.display = "block";
  }

  // Big enough and on screen: not thumbnails or hidden players.
  function usable(v) {
    // Hover previews in lists (YouTube's home, and any video inside a link):
    // the button would send the list page, not that video.
    if (v.closest("a[href], ytd-video-preview, #inline-player, ytd-thumbnail, ytd-rich-grid-media")) return false;
    // Mini players (YouTube's corner player while browsing): the page is
    // another one, and the button would cover the player's own close button.
    if (v.closest("ytd-miniplayer, .ytp-player-minimized, [class*='miniplayer' i], [class*='mini-player' i]")) return false;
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

  // Once the button has stayed a moment over a video, Ferry asks the site
  // about it in the background (once per page address).
  let asked = "";
  let askTimer = 0;
  function where() {
    const top = window === window.top;
    return { url: location.href, referrer: top ? location.href : document.referrer || location.href };
  }
  function prefetchSoon() {
    if (asked === location.href || askTimer) return;
    askTimer = setTimeout(() => {
      askTimer = 0;
      if (!current || asked === location.href) return;
      asked = location.href;
      try { api.runtime.sendMessage({ cmd: "prefetch", ...where() }); } catch {}
    }, 700);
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
          place(v);
          prefetchSoon();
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
  // The choice closes on a click elsewhere, or Esc.
  document.addEventListener("click", (e) => btn && e.target !== host && btn.classList.remove("open"), true);
  document.addEventListener("keydown", (e) => e.key === "Escape" && btn && btn.classList.remove("open"), true);

  async function send(e, kind) {
    e.preventDefault();
    e.stopPropagation();
    if (busy) return;
    busy = true;
    btn.classList.remove("open");
    // The page itself (yt-dlp knows the site), or the embedded player with
    // the page it sits in.
    const { url, referrer } = where();
    const title = window === window.top ? document.title : "";
    let ok = false;
    try {
      const r = await api.runtime.sendMessage({ cmd: "video", url, referrer, title, kind });
      ok = !!(r && r.ok);
    } catch {}
    btn.classList.add("busy");
    label.textContent = ok ? T.sent : T.off;
    setTimeout(() => {
      busy = false;
      btn.classList.remove("busy");
      if (!current) hide();
    }, 1800);
  }
})();
