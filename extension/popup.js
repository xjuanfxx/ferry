const api = globalThis.browser ?? globalThis.chrome;
const status = document.getElementById("status");
const statusText = document.getElementById("status-text");

for (const [id, fallback] of [["enabled", true], ["launch", true]]) {
  const box = document.getElementById(id);
  api.storage.local.get(id).then((v) => {
    box.checked = v[id] ?? fallback;
  });
  box.addEventListener("change", () => api.storage.local.set({ [id]: box.checked }));
}

fetch("http://127.0.0.1:17860/ping", { method: "POST", headers: { "X-Ferry": "1" } })
  .then((r) => (r.ok ? r.json() : null))
  .catch(() => null)
  .then((info) => {
    if (info && info.app === "ferry") {
      status.classList.add("on");
      statusText.textContent = `Connected to Ferry ${info.version}`;
    } else {
      statusText.textContent = "Ferry is closed";
    }
  });
