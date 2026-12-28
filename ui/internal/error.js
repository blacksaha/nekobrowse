// Error page: explains a failed navigation and runs real network diagnostics.
(() => {
  const post = (m) => window.chrome && window.chrome.webview && window.chrome.webview.postMessage(JSON.stringify(m));
  const params = new URLSearchParams(location.search);
  const failed = params.get("u") || "";
  const code = Number(params.get("c") || 0);

  const set = (id, html) => { const el = document.getElementById(id); if (el) el.innerHTML = html; };
  const pill = (kind, text) => `<span class="pill ${kind}">${text}</span>`;
  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

  // COREWEBVIEW2_WEB_ERROR_STATUS -> plain Indonesian explanation.
  const REASONS = {
    1: "Sertifikat keamanan situs ini tidak cocok dengan alamatnya.",
    2: "Sertifikat keamanan situs ini sudah kedaluwarsa.",
    3: "Sertifikat klien ditolak oleh server.",
    4: "Sertifikat keamanan situs ini sudah dicabut.",
    5: "Sertifikat keamanan situs ini tidak valid.",
    6: "Server situs tidak bisa dihubungi.",
    7: "Server terlalu lama merespons (timeout).",
    8: "Server memberi respons yang tidak valid.",
    9: "Koneksi dibatalkan.",
    10: "Koneksi direset oleh server.",
    11: "Koneksi terputus di tengah jalan.",
    12: "Tidak bisa terhubung ke server.",
    13: "Nama domain tidak ditemukan (DNS gagal).",
    14: "Permintaan dibatalkan.",
    15: "Pengalihan (redirect) gagal.",
    16: "Terjadi kesalahan tak terduga.",
    17: "Situs ini meminta login.",
    18: "Proxy meminta login.",
    19: "Respons server tidak bisa dibaca.",
    20: "Pengalihan ke koneksi tidak aman diblokir.",
  };

  const addr = document.getElementById("addr");
  if (addr) addr.textContent = failed || "alamat tidak diketahui";
  const why = document.getElementById("why");
  if (why) why.textContent = REASONS[code] || "Alamatnya tidak merespons atau tidak bisa dijangkau.";
  const codeEl = document.getElementById("code");
  if (codeEl && code) codeEl.textContent = `Kode kesalahan engine: ${code}`;

  document.getElementById("retry")?.addEventListener("click", () => post({ type: "error:retry" }));
  document.getElementById("home")?.addEventListener("click", () => post({ type: "nav:go", url: "neko://home" }));

  window.chrome?.webview?.addEventListener("message", (ev) => {
    let msg;
    try { msg = typeof ev.data === "string" ? JSON.parse(ev.data) : ev.data; } catch { return; }
    if (!msg || msg.type !== "diag") return;
    set("net", msg.networkOk ? pill("ok", "terhubung") : pill("bad", "tidak ada internet"));
    set("dns", msg.dnsOk
      ? pill("ok", "ok") + " " + esc((msg.dnsIps || []).join(", "))
      : pill("bad", `gagal menemukan ${esc(msg.host || "host")}`));
    set("tcp", msg.tcpOk
      ? pill("ok", `terhubung ke port ${esc(String(msg.port || ""))}`)
      : pill("bad", `port ${esc(String(msg.port || ""))} tidak bisa dibuka`));
    set("lat", typeof msg.latencyMs === "number" ? pill("ok", `${msg.latencyMs} ms`) : pill("bad", "tidak terukur"));
  });

  // The diagnostics run on a worker thread in the browser; results come back
  // as a "diag" message. Only ask when there is a real address.
  if (failed) post({ type: "net:diagnose", url: failed });
})();
