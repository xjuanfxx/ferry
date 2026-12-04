const box = document.getElementById("enabled");
const status = document.getElementById("status");
const statusText = document.getElementById("status-text");

chrome.storage.local.get("enabled").then(({ enabled = true }) => {
  box.checked = enabled;
});
box.addEventListener("change", () => chrome.storage.local.set({ enabled: box.checked }));

fetch("http://127.0.0.1:17860/ping", { method: "POST", headers: { "X-Ferry": "1" } })
  .then((r) => (r.ok ? r.json() : null))
  .catch(() => null)
  .then((info) => {
    if (info && info.app === "ferry") {
      status.classList.add("on");
      statusText.textContent = `Connected to Ferry ${info.version}`;
    } else {
      statusText.textContent = "Ferry is not running";
    }
  });
