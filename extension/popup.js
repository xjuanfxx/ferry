const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);

// English and Spanish, by the browser's language.
const T = {
  en: {
    tagline: "download manager",
    checking: "Checking…",
    connected: "Connected",
    ready: "Ready for your downloads",
    closed: "Ferry is closed",
    closedSub: "It opens by itself when a download starts",
    closedOff: "Downloads stay in the browser",
    downloading: (n, s) => `${n} downloading · ${s}/s`,
    catch: "Catch browser downloads",
    catchSub: "They start in Ferry right away.",
    launch: "Open Ferry when it's closed",
    launchSub: "Otherwise the browser downloads as usual.",
    open: "Open Ferry",
    opening: "Opening…",
    hint: "Right-click a link → “Download with Ferry”",
    video: "Page video",
    videoTip: "Download this page's video with Ferry (needs Settings → Video in Ferry)",
    streams: "Video streams on this page",
    send: "Download",
    sent: "Sent",
  },
  es: {
    tagline: "gestor de descargas",
    checking: "Comprobando…",
    connected: "Conectado",
    ready: "Listo para tus descargas",
    closed: "Ferry está cerrado",
    closedSub: "Se abre solo cuando empieza una descarga",
    closedOff: "Las descargas se quedan en el navegador",
    downloading: (n, s) => `${n} descargando · ${s}/s`,
    catch: "Capturar las descargas",
    catchSub: "Empiezan en Ferry al momento.",
    launch: "Abrir Ferry si está cerrado",
    launchSub: "Si no, el navegador descarga como siempre.",
    open: "Abrir Ferry",
    opening: "Abriendo…",
    hint: "Clic derecho en un enlace → “Descargar con Ferry”",
    video: "Vídeo de la página",
    videoTip: "Descargar el vídeo de esta página con Ferry (necesita Ajustes → Vídeo en Ferry)",
    streams: "Vídeos en streaming en esta página",
    send: "Descargar",
    sent: "Enviado",
  },
};
const t = T[(navigator.language || "en").toLowerCase().startsWith("es") ? "es" : "en"];
for (const el of document.querySelectorAll("[data-t]")) {
  const v = t[el.dataset.t];
  if (typeof v === "string") el.textContent = v;
}

function human(b) {
  const u = ["B", "KB", "MB", "GB"];
  let i = 0;
  while (b >= 1024 && i < u.length - 1) { b /= 1024; i++; }
  return `${b.toFixed(i ? 1 : 0)} ${u[i]}`;
}

const boxes = {};
for (const [id, fallback] of [["enabled", true], ["launch", true]]) {
  const box = (boxes[id] = $(id));
  api.storage.local.get(id).then((v) => {
    box.checked = v[id] ?? fallback;
  });
  box.addEventListener("change", () => {
    api.storage.local.set({ [id]: box.checked });
    refresh();
  });
}

async function refresh() {
  const info = await fetch("http://127.0.0.1:17860/ping", { method: "POST", headers: { "X-Ferry": "1" } })
    .then((r) => (r.ok ? r.json() : null))
    .catch(() => null);
  const status = $("status");
  if (info && info.app === "ferry") {
    status.className = "status on" + (info.active > 0 ? " busy" : "");
    $("status-title").textContent = t.connected;
    $("status-sub").textContent = info.active > 0 ? t.downloading(info.active, human(info.speed || 0)) : t.ready;
    $("ver").textContent = "v" + info.version;
    $("ver").hidden = false;
  } else {
    status.className = "status";
    $("status-title").textContent = t.closed;
    $("status-sub").textContent = boxes.launch.checked ? t.closedSub : t.closedOff;
  }
}

$("open").addEventListener("click", async () => {
  const label = $("open").querySelector("span");
  label.textContent = t.opening;
  await api.runtime.sendMessage({ cmd: "open" }).catch(() => null);
  window.close();
});

// The page's video (yt-dlp in Ferry), and streams the page loaded.
$("video").title = t.videoTip;
api.tabs.query({ active: true, currentWindow: true }).then(async ([tab]) => {
  const page = tab && /^https?:/i.test(tab.url || "") ? tab.url : "";
  $("video").disabled = !page;
  $("video").addEventListener("click", async () => {
    await api.runtime.sendMessage({ cmd: "video", url: page, referrer: page }).catch(() => null);
    window.close();
  });
  if (!tab) return;
  const r = await api.runtime.sendMessage({ cmd: "streams", tabId: tab.id }).catch(() => null);
  const list = (r && r.streams) || [];
  if (!list.length) return;
  const box = $("streams");
  for (const url of list) {
    const row = document.createElement("div");
    row.className = "stream";
    const name = document.createElement("span");
    const u = new URL(url);
    name.textContent = u.host + u.pathname.slice(u.pathname.lastIndexOf("/"));
    name.title = url;
    const b = document.createElement("button");
    b.textContent = t.send;
    b.addEventListener("click", async () => {
      b.disabled = true;
      await api.runtime.sendMessage({ cmd: "video", url, referrer: page }).catch(() => null);
      b.textContent = t.sent;
    });
    row.append(name, b);
    box.append(row);
  }
  box.hidden = false;
});

refresh();
setInterval(refresh, 1000);
