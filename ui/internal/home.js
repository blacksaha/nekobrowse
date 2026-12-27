// Home page: search box and top sites.
(() => {
  const post = (m) => window.chrome && window.chrome.webview && window.chrome.webview.postMessage(JSON.stringify(m));
  const go = (url) => post({ type: "nav:go", url });
  document.getElementById("form").addEventListener("submit", (e) => {
    e.preventDefault();
    const v = document.getElementById("q").value.trim();
    if (v) go(v);
  });
  window.chrome?.webview?.addEventListener("message", (ev) => {
    let msg;
    try { msg = typeof ev.data === "string" ? JSON.parse(ev.data) : ev.data; } catch { return; }
    if (!msg || msg.type !== "page-data") return;
    if (msg.wallpaper) {
      document.body.style.backgroundImage = `url("${msg.wallpaper}")`;
      document.body.classList.add("wallpaper");
    }
    const sites = document.getElementById("sites");
    sites.innerHTML = "";
    (msg.topsites || []).forEach((s) => {
      const el = document.createElement("a");
      el.className = "site";
      el.href = "#";
      let host = s.url;
      try { host = new URL(s.url).hostname.replace(/^www\./, ""); } catch {}
      el.innerHTML = `<span class="fav"></span><span class="name"></span>`;
      el.querySelector(".fav").textContent = (host[0] || "?").toUpperCase();
      el.querySelector(".name").textContent = host;
      el.title = s.url;
      el.addEventListener("click", (e) => { e.preventDefault(); go(s.url); });
      sites.appendChild(el);
    });
  });
  post({ type: "page:init" });
})();
