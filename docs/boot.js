// Loaded in <head>. Marks that JS is on, so the entrance animations can start hidden
// without a flash (an inline script would be blocked by the CSP). If main.js never
// runs, everything is shown after a few seconds so no content stays hidden.
document.documentElement.classList.add("js");

// The page is never shown inside another site's frame (GitHub Pages can't send
// X-Frame-Options or frame-ancestors, so this does it from here).
if (window.top !== window.self) {
  document.documentElement.style.display = "none";
  try { window.top.location.replace(window.self.location.href); } catch (e) {}
}

setTimeout(() => {
  const root = document.documentElement;
  if (root.classList.contains("ready")) return;
  root.classList.add("split", "ready");
  document.querySelectorAll("[data-rv]").forEach((el) => el.classList.add("in"));
}, 6000);
