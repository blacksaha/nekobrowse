// Extensions page: lists user scripts (the extension shim) with toggle/remove.
(() => {
  const post = (m) => window.chrome && window.chrome.webview && window.chrome.webview.postMessage(JSON.stringify(m));
  const list = document.getElementById("list");

  function render(items) {
    list.innerHTML = "";
    if (!items.length) {
      const p = document.createElement("div");
      p.className = "empty";
      p.textContent = "Belum ada user script.";
      list.appendChild(p);
      return;
    }
    for (const e of items) {
      const row = document.createElement("div");
      row.className = "row";
      const name = document.createElement("div");
      name.className = "name";
      name.textContent = e.name;
      const meta = document.createElement("div");
      meta.className = "meta";
      meta.textContent = Array.isArray(e.matches) && e.matches.length ? e.matches.join(", ") : "semua situs";
      const tog = document.createElement("button");
      tog.textContent = e.enabled ? "Aktif" : "Nonaktif";
      if (e.enabled) tog.className = "on";
      tog.addEventListener("click", () => post({ type: "userscripts:toggle", id: e.id, enabled: !e.enabled }));
      const del = document.createElement("button");
      del.textContent = "Hapus";
      del.addEventListener("click", () => post({ type: "userscripts:remove", id: e.id }));
      row.append(name, meta, tog, del);
      list.appendChild(row);
    }
  }

  window.chrome?.webview?.addEventListener("message", (ev) => {
    let msg;
    try { msg = typeof ev.data === "string" ? JSON.parse(ev.data) : ev.data; } catch { return; }
    if (!msg || msg.type !== "page-data") return;
    render(msg.extensions || []);
  });

  post({ type: "page:init" });
})();
