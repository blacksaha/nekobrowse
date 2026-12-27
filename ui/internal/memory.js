// Memory page: renders the host's page-data payload.
(() => {
  const post = (m) => window.chrome && window.chrome.webview && window.chrome.webview.postMessage(JSON.stringify(m));
  const mb = (n) => (n / (1024 * 1024)).toFixed(1) + " MB";
  const set = (id, text) => { const el = document.getElementById(id); if (el) el.textContent = text; };

  window.chrome?.webview?.addEventListener("message", (ev) => {
    let msg;
    try { msg = typeof ev.data === "string" ? JSON.parse(ev.data) : ev.data; } catch { return; }
    if (!msg || msg.type !== "page-data") return;
    const m = msg.memory || {};
    if (!m.ok) { set("note", "Statistik memori tidak tersedia."); return; }
    set("ws", mb(m.workingSet));
    set("priv", mb(m.privateBytes));
    set("peak", mb(m.peakWorkingSet));
    set("faults", String(m.pageFaults));
    set("tabs", String(m.tabs));
    set("views", String(m.liveWebviews));
    const fill = document.getElementById("fill");
    if (fill) fill.style.width = Math.min(100, (m.privateBytes / (1024 * 1024 * 1024)) * 100) + "%";
    set("note", "Skala bar: 1 GB private bytes. Angka dihitung ulang setiap halaman ini dimuat.");
  });

  post({ type: "page:init" });
})();
