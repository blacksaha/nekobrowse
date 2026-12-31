(() => {
  const post = (m) => window.chrome?.webview?.postMessage(JSON.stringify(m));
  const $ = (s) => document.querySelector(s);
  const $$ = (s) => Array.from(document.querySelectorAll(s));

  const read = (el) => {
    if (el.type === "checkbox") return el.checked;
    if (el.dataset.kind === "num") {
      const n = parseFloat(el.value);
      return Number.isFinite(n) ? n : 0;
    }
    return el.value;
  };

  const fill = (el, v) => {
    if (v === undefined || v === null) return;
    if (el.type === "checkbox") el.checked = !!v;
    else el.value = String(v);
  };

  const apply = (s) => {
    if (!s) return;
    for (const el of $$("[data-key]")) {
      if (document.activeElement === el) continue;
      fill(el, s[el.dataset.key]);
    }
  };

  for (const el of $$("[data-key]")) {
    el.addEventListener("change", () => {
      post({ type: "settings:set", key: el.dataset.key, value: read(el) });
    });
  }

  for (const b of $$("button[data-clear]")) {
    b.addEventListener("click", () => {
      const what = b.dataset.clear;
      if (what === "cookies,cache" && !confirm("Hapus cookie, cache dan data situs semua situs?")) return;
      post({ type: "data:clear", what });
      b.textContent = "Dihapus";
      setTimeout(() => { post({ type: "page:init" }); }, 1200);
    });
  }

  for (const b of $$("button[data-cmd]")) {
    b.addEventListener("click", () => {
      const cmd = b.dataset.cmd;
      if (cmd === "defaultapps") post({ type: "defaultapps" });
      else if (cmd === "updatecheck") post({ type: "update:check" });
      else if (cmd === "downloads") post({ type: "downloads:show" });
      else if (cmd.startsWith("open:")) post({ type: "nav:go", url: cmd.slice(5) });
    });
  }

  window.chrome?.webview?.addEventListener("message", (ev) => {
    let m = ev.data;
    if (typeof m === "string") {
      try { m = JSON.parse(m); } catch { return; }
    }
    if (!m || typeof m !== "object") return;
    if (m.type === "page-data") {
      apply(m.settings);
      if (m.version) $("#ver").textContent = "v" + m.version;
      $("#engine").textContent = navigator.userAgent;
    } else if (m.type === "settings" && m.settings) {
      apply(m.settings);
    } else if (m.type === "update:status") {
      const el = $("#update-status");
      if (el) el.textContent = m.message || "";
    }
  });

  post({ type: "page:init" });
})();
