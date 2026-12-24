// Light deterrents against copying the page, as on xjuanfx.com. Nothing here runs in a
// loop: just a few event listeners. Code, file names and anything marked .allow-copy
// (commands, links people want to share) keep working normally. Ferry itself is open
// source: its code is at https://github.com/xjuanfxx/ferry.
(() => {
  const ALLOWED = "input, textarea, select, [contenteditable], code, pre, .allow-copy";
  const inAllowed = (node) => {
    const el = node && (node.nodeType === 1 ? node : node.parentElement);
    return !!(el && el.closest(ALLOWED));
  };

  // no right-click menu (outside code and copyable bits)
  document.addEventListener("contextmenu", (e) => { if (!inAllowed(e.target)) e.preventDefault(); });

  // developer tools, view source and save page shortcuts
  document.addEventListener("keydown", (e) => {
    const k = (e.key || "").toLowerCase();
    const mod = e.ctrlKey || e.metaKey;
    const blocked =
      k === "f12" ||
      (mod && e.shiftKey && ["i", "j", "c", "k"].includes(k)) ||   // inspector, console, element picker
      (mod && e.altKey && ["i", "j", "c", "u"].includes(k)) ||     // the same on macOS
      (mod && !e.shiftKey && ["u", "s"].includes(k));             // view source, save page
    if (blocked) { e.preventDefault(); e.stopPropagation(); }
  }, true);

  // if some text gets copied anyway, the clipboard gets the credit instead
  const credit = () => `Ferry, a free download manager for Windows and Linux — https://xjuanfxx.github.io/ferry/`;
  document.addEventListener("copy", (e) => {
    const sel = document.getSelection();
    if (inAllowed(document.activeElement) || (sel && sel.anchorNode && inAllowed(sel.anchorNode))) return;
    e.preventDefault();
    if (e.clipboardData) e.clipboardData.setData("text/plain", credit());
  });
  document.addEventListener("cut", (e) => { if (!inAllowed(document.activeElement)) e.preventDefault(); });

  // no dragging text or images out of the page
  document.addEventListener("dragstart", (e) => { if (!inAllowed(e.target)) e.preventDefault(); });

  // a note for whoever opens the console anyway
  try {
    console.log("%cStop!", "font: 800 42px system-ui, sans-serif; color: #e8b26a; text-shadow: 0 2px 0 #5a3d14;");
    console.log("%cThis is a browser feature for developers. Anything changed here only changes on your own screen. Ferry is open source: the real code is at https://github.com/xjuanfxx/ferry", "font: 14px system-ui, sans-serif; color: #e7e5e4;");
  } catch (err) {}
})();
