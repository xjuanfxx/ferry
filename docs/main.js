// Fade sections in as they scroll into view.
(() => {
  // Content stays visible if this script never runs.
  if (!("IntersectionObserver" in window)) return;
  const els = [...document.querySelectorAll("[data-rv]")];
  // What is already on screen shows at once; the rest fades in on scroll.
  const vh = window.innerHeight;
  els.forEach((e) => { if (e.getBoundingClientRect().top < vh) e.classList.add("in"); });
  document.documentElement.classList.add("js");
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (e.isIntersecting) {
        e.target.classList.add("in");
        io.unobserve(e.target);
      }
    }
  }, { rootMargin: "0px 0px -8% 0px" });
  els.forEach((e) => io.observe(e));
})();

// Show the latest release's version in the hero pill.
fetch("https://api.github.com/repos/xjuanfxx/ferry/releases/latest")
  .then((r) => (r.ok ? r.json() : null))
  .then((j) => {
    if (j && j.tag_name) document.getElementById("ver").textContent = j.tag_name;
  })
  .catch(() => {});
