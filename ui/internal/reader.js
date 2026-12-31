// NekoBrowse Reader view: ekstrak artikel utama, tampilkan versi bersih yang
// bisa dibaca. Dijalankan di halaman aktif lewat ExecuteScript; klik kedua
// menutupnya kembali. Gaya dipasang lewat constructed stylesheet supaya tidak
// diblokir CSP halaman.
(() => {
  if (window.__nekoReaderClose) {
    window.__nekoReaderClose();
    return;
  }

  const textLen = (el) => ((el.innerText || el.textContent || "").trim().length);
  const BLOCKS = "h2,h3,h4,p,blockquote,pre,ul,ol,figure,img";

  function bestContainer() {
    const direct = document.querySelector("article, [role=article], main, [role=main]");
    if (direct && textLen(direct) > 400) return direct;
    const score = new Map();
    document.querySelectorAll("p").forEach((p) => {
      const n = textLen(p);
      if (n < 40 || !p.parentElement) return;
      score.set(p.parentElement, (score.get(p.parentElement) || 0) + n);
    });
    let best = null;
    let bestScore = 0;
    score.forEach((s, el) => {
      if (s > bestScore) {
        best = el;
        bestScore = s;
      }
    });
    return best && bestScore > 300 ? best : document.body;
  }

  const root = bestContainer();
  const blocks = [];
  root.querySelectorAll(BLOCKS).forEach((el) => {
    const tag = el.tagName;
    if (tag !== "IMG" && textLen(el) < 25) return;
    // buang paragraf yang sudah tercakup induknya (mis. di dalam blockquote)
    if (blocks.some((b) => b !== el && b.contains(el))) return;
    blocks.push(el);
  });
  if (blocks.length < 2) {
    return; // halaman ini kemungkinan bukan artikel
  }

  const h1 = document.querySelector("h1");
  const title = (h1 && textLen(h1) > 3 ? h1.innerText : document.title).trim();
  const authorMeta = document.querySelector('meta[name="author"]');
  const authorEl = document.querySelector("[rel=author], .byline, .author");
  const byline = ((authorMeta && authorMeta.content) || (authorEl && textLen(authorEl) < 80 ? authorEl.innerText : "") || "").trim();

  const css = `
    #neko-reader { position: fixed; inset: 0; z-index: 2147483646; overflow-y: auto;
      background: #fbf8f4; color: #23201d; font-family: Georgia, "Iowan Old Style", "Times New Roman", serif;
      -webkit-font-smoothing: antialiased; }
    #neko-reader .nr-panel { max-width: 680px; margin: 0 auto; padding: 64px 24px 140px; }
    #neko-reader .nr-title { font-size: 34px; line-height: 1.2; margin: 0 0 8px; letter-spacing: -0.01em; }
    #neko-reader .nr-byline { font-family: ui-sans-serif, system-ui, sans-serif; font-size: 11px;
      letter-spacing: 0.06em; text-transform: uppercase; opacity: 0.5; margin: 0 0 30px; }
    #neko-reader p { font-size: 19.5px; line-height: 1.72; margin: 0 0 1.15em; }
    #neko-reader h2 { font-size: 26px; line-height: 1.3; margin: 1.6em 0 0.5em; }
    #neko-reader h3, #neko-reader h4 { font-size: 21px; line-height: 1.35; margin: 1.4em 0 0.4em; }
    #neko-reader img { max-width: 100%; height: auto; border-radius: 6px; margin: 0.4em 0 1em; }
    #neko-reader blockquote { margin: 1.4em 0; padding-left: 1em; border-left: 3px solid #e086a5;
      font-style: italic; opacity: 0.9; }
    #neko-reader pre { overflow-x: auto; background: rgba(0,0,0,0.05); padding: 12px 14px;
      border-radius: 8px; font-size: 13.5px; line-height: 1.5; }
    #neko-reader ul, #neko-reader ol { font-size: 19px; line-height: 1.7; padding-left: 1.4em; }
    #neko-reader .nr-bar { position: fixed; top: 14px; right: 16px; display: flex; gap: 8px;
      font-family: ui-sans-serif, system-ui, sans-serif; }
    #neko-reader .nr-btn { border: 1px solid rgba(0,0,0,0.15); background: rgba(255,255,255,0.85);
      color: inherit; font: inherit; font-size: 13px; padding: 6px 12px; border-radius: 999px;
      cursor: pointer; backdrop-filter: blur(6px); }
    #neko-reader .nr-btn:hover { background: #fff; }
    @media (prefers-color-scheme: dark) {
      #neko-reader { background: #17151a; color: #e6e2dc; }
      #neko-reader .nr-btn { border-color: rgba(255,255,255,0.2); background: rgba(40,38,45,0.85); }
      #neko-reader .nr-btn:hover { background: #34313a; }
      #neko-reader pre { background: rgba(255,255,255,0.08); }
      #neko-reader blockquote { border-color: #b8627f; }
    }`;

  const host = document.createElement("div");
  host.id = "neko-reader";
  const panel = document.createElement("div");
  panel.className = "nr-panel";
  const bar = document.createElement("div");
  bar.className = "nr-bar";

  const mkBtn = (label, title, fn) => {
    const b = document.createElement("button");
    b.className = "nr-btn";
    b.textContent = label;
    b.title = title;
    b.addEventListener("click", fn);
    bar.appendChild(b);
    return b;
  };
  mkBtn("Kembali", "Tutup mode baca (Esc)", () => close());
  mkBtn("A−", "Perkecil teks", () => setSize(-1));
  mkBtn("A+", "Perbesar teks", () => setSize(1));

  const h = document.createElement("h1");
  h.className = "nr-title";
  h.textContent = title;
  panel.appendChild(h);
  if (byline) {
    const b = document.createElement("p");
    b.className = "nr-byline";
    b.textContent = byline;
    panel.appendChild(b);
  }
  blocks.forEach((el) => {
    if (el.tagName === "IMG") {
      const img = document.createElement("img");
      img.src = el.currentSrc || el.src;
      img.alt = el.alt || "";
      if (img.src) panel.appendChild(img);
      return;
    }
    panel.appendChild(el.cloneNode(true));
  });

  host.appendChild(bar);
  host.appendChild(panel);

  const style = document.createElement("style");
  style.id = "neko-reader-style";
  style.textContent = css;
  const useSheet = "adoptedStyleSheets" in document && typeof CSSStyleSheet === "function" && "replaceSync" in CSSStyleSheet.prototype;
  if (useSheet) {
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(css);
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
      style.sheetRef = sheet;
    } catch (e) {
      document.head.appendChild(style);
    }
  } else {
    document.head.appendChild(style);
  }

  document.documentElement.appendChild(host);
  host.scrollTop = 0;

  let size = 19.5;
  function setSize(delta) {
    size = Math.min(28, Math.max(14, size + delta * 1.5));
    panel.querySelectorAll("p, li").forEach((p) => (p.style.fontSize = size + "px"));
  }

  function onKey(e) {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  }
  document.addEventListener("keydown", onKey, true);

  function close() {
    document.removeEventListener("keydown", onKey, true);
    if (style.sheetRef) {
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== style.sheetRef);
    }
    style.remove();
    host.remove();
    delete window.__nekoReaderClose;
  }
  window.__nekoReaderClose = close;
})();
