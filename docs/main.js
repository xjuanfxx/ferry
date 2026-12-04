const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];

// ── title: each word in its own box, so they come in one after another
{
  const h = $("[data-split]");
  let i = 0;
  const wrap = (node) => {
    [...node.childNodes].forEach((n) => {
      if (n.nodeType === 3) {
        const frag = document.createDocumentFragment();
        n.textContent.split(/(\s+)/).forEach((part) => {
          if (!part) return;
          if (/^\s+$/.test(part)) frag.append(part);
          else {
            const s = document.createElement("span");
            s.className = "w";
            s.style.setProperty("--i", i++);
            s.textContent = part;
            frag.append(s);
          }
        });
        n.replaceWith(frag);
      } else if (n.nodeType === 1) wrap(n);
    });
  };
  if (h) wrap(h);
  document.documentElement.classList.add("split");
}

// ── smooth scrolling
let lenis = null;
if (!reduce && window.Lenis) {
  lenis = new Lenis({ lerp: 0.13, smoothWheel: true, wheelMultiplier: 1.05 });
  const raf = (t) => {
    lenis.raf(t);
    requestAnimationFrame(raf);
  };
  requestAnimationFrame(raf);
}
$$('a[href^="#"]').forEach((a) =>
  a.addEventListener("click", (e) => {
    const id = a.getAttribute("href");
    const el = id === "#top" || id === "#" ? document.body : $(id);
    if (!el) return;
    e.preventDefault();
    if (lenis) lenis.scrollTo(el === document.body ? 0 : el, { offset: -72, duration: 1.5 });
    else if (el === document.body) window.scrollTo({ top: 0, behavior: reduce ? "auto" : "smooth" });
    else el.scrollIntoView({ behavior: reduce ? "auto" : "smooth" });
  })
);

// ── top bar, and the hero screenshot that straightens up as you scroll
const topBar = $(".top");
const shot = $("#heroShot");
function onScroll() {
  topBar.classList.toggle("scrolled", window.scrollY > 16);
  if (reduce || !shot) return;
  const r = shot.getBoundingClientRect();
  const vh = window.innerHeight;
  const t = Math.min(1, Math.max(0, (vh - r.top) / (vh * 0.8)));
  const e = 1 - Math.pow(1 - t, 3);
  shot.style.setProperty("--tilt", (18 * (1 - e)).toFixed(2) + "deg");
  shot.style.setProperty("--lift", (0.92 + 0.08 * e).toFixed(4));
}
if (lenis) lenis.on("scroll", onScroll);
else window.addEventListener("scroll", onScroll, { passive: true });
window.addEventListener("resize", onScroll);
onScroll();

// ── reveals both ways: in when it reaches the screen, out when it leaves
//    (siblings of one group one after another)
$$("[data-rv]").forEach((el) => {
  const sibs = [...el.parentElement.children].filter((c) => c.hasAttribute("data-rv"));
  el.style.setProperty("--i", Math.min(sibs.indexOf(el), 6));
});
const rv = new IntersectionObserver(
  (es) => es.forEach((e) => e.target.classList.toggle("in", e.isIntersecting)),
  { rootMargin: "0px 0px -10% 0px", threshold: 0.12 }
);
$$("[data-rv]").forEach((el) => rv.observe(el));

// ── figures count up to their value each time they appear
const count = (el) => {
  const to = +el.dataset.count;
  const t0 = performance.now();
  const dur = 1400;
  const step = (t) => {
    const k = Math.min(1, (t - t0) / dur);
    el.textContent = Math.round(to * (1 - Math.pow(1 - k, 4)));
    if (k < 1) el._raf = requestAnimationFrame(step);
  };
  cancelAnimationFrame(el._raf);
  el._raf = requestAnimationFrame(step);
};
if (!reduce) {
  $$("[data-count]").forEach((el) => (el.textContent = "0"));
  const co = new IntersectionObserver(
    (es) => es.forEach((e) => {
      const el = e.target.querySelector("[data-count]");
      if (!el) return;
      if (e.isIntersecting) count(el);
      else {
        cancelAnimationFrame(el._raf);
        el.textContent = "0";
      }
    }),
    { threshold: 0.4 }
  );
  $$(".stat").forEach((s) => co.observe(s));
}

// ── cards: the glow follows the pointer
$$(".card, .flow-step").forEach((c) =>
  c.addEventListener("pointermove", (e) => {
    const r = c.getBoundingClientRect();
    c.style.setProperty("--mx", e.clientX - r.left + "px");
    c.style.setProperty("--my", e.clientY - r.top + "px");
  })
);

// ── questions open and close with a height animation
$$(".faq details").forEach((d) => {
  const sum = $("summary", d);
  const body = $(".faq-a", d);
  let anim = null;
  sum.addEventListener("click", (e) => {
    if (reduce) return;
    e.preventDefault();
    if (anim) anim.cancel();
    if (!d.open) {
      d.open = true;
      d.classList.add("opening");
      const h = body.scrollHeight;
      anim = body.animate([{ height: "0px", opacity: 0 }, { height: h + "px", opacity: 1 }], { duration: 480, easing: "cubic-bezier(0.16, 1, 0.3, 1)" });
      anim.onfinish = () => {
        d.classList.remove("opening");
        anim = null;
      };
    } else {
      d.classList.add("closing");
      const h = body.offsetHeight;
      anim = body.animate([{ height: h + "px", opacity: 1 }, { height: "0px", opacity: 0 }], { duration: 380, easing: "cubic-bezier(0.16, 1, 0.3, 1)" });
      anim.onfinish = () => {
        d.open = false;
        d.classList.remove("closing");
        anim = null;
      };
    }
  });
});

// ── nothing animates off screen: the light round the frames and the ribbon
{
  const po = new IntersectionObserver((es) => es.forEach((e) => e.target.classList.toggle("off", !e.isIntersecting)), { rootMargin: "100px" });
  $$(".frame, .final-card, .marquee").forEach((el) => po.observe(el));
}

// ── images and logos: no right-click menu or dragging
$$("img").forEach((im) => im.setAttribute("draggable", "false"));
document.addEventListener("contextmenu", (e) => {
  if (e.target.closest("img, svg, figure, .frame, .brand")) e.preventDefault();
});
document.addEventListener("dragstart", (e) => {
  if (e.target.closest && e.target.closest("img, svg, a")) e.preventDefault();
});

// ── hero entrance once the fonts and the screenshot are ready (so nothing jumps or shows late),
//    waiting 900 ms at most; two frames of margin so the hidden state paints before animating
{
  const waits = [];
  if (document.fonts && document.fonts.ready) waits.push(document.fonts.ready);
  const img = $("#heroShot img");
  if (img && img.decode) waits.push(img.decode().catch(() => {}));
  let done = false;
  const ready = () => {
    if (done) return;
    done = true;
    requestAnimationFrame(() => requestAnimationFrame(() => document.documentElement.classList.add("ready")));
    setTimeout(() => document.documentElement.classList.add("ready"), 120);
  };
  Promise.race([Promise.all(waits), new Promise((r) => setTimeout(r, 900))]).then(ready);
}

// ── latest published version (if GitHub doesn't answer, the page's own stays)
fetch("https://api.github.com/repos/xjuanfxx/ferry/releases/latest")
  .then((r) => (r.ok ? r.json() : null))
  .then((j) => {
    if (j && j.tag_name) $("#ver").textContent = j.tag_name;
  })
  .catch(() => {});
