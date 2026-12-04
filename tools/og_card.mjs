// Renders docs/og/card.html to docs/og-card.png (1200×630) through a
// Chromium browser already started with --remote-debugging-port (default 9334)
// and docs/ served on http://127.0.0.1:8801:
//
//   brave.exe --headless=new --remote-debugging-port=9334 --user-data-dir=<temp>
//   python -m http.server 8801 --bind 127.0.0.1   (in docs/)
//   node tools/og_card.mjs
import { writeFileSync } from "node:fs";

const port = process.env.CDP_PORT || 9334;
const page = process.env.CARD_URL || "http://127.0.0.1:8801/og/card.html";
const out = new URL("../docs/og-card.png", import.meta.url);

const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let id = 0;
const waiting = new Map();
const events = [];
ws.addEventListener("message", (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && waiting.has(msg.id)) {
    waiting.get(msg.id)(msg);
    waiting.delete(msg.id);
  } else if (msg.method) events.push(msg.method);
});
const send = (method, params = {}) =>
  new Promise((r) => {
    const n = ++id;
    waiting.set(n, r);
    ws.send(JSON.stringify({ id: n, method, params }));
  });

await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1200, height: 630, deviceScaleFactor: 1, mobile: false });
await send("Page.navigate", { url: page });
for (let i = 0; i < 100 && !events.includes("Page.loadEventFired"); i++) await new Promise((r) => setTimeout(r, 100));
await send("Runtime.evaluate", { expression: "document.fonts.ready.then(() => 1)", awaitPromise: true });
await new Promise((r) => setTimeout(r, 500));
const shot = await send("Page.captureScreenshot", { format: "png", clip: { x: 0, y: 0, width: 1200, height: 630, scale: 1 } });
writeFileSync(out, Buffer.from(shot.result.data, "base64"));
await send("Page.close");
ws.close();
console.log("wrote", out.pathname);
