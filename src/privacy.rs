//! Anti-fingerprinting: payload JavaScript yang disuntikkan di awal dokumen.
//!
//! Ide dan sebagian skrip diadaptasi dari RustChrome (MIT, github.com/RustChrome/RustChrome),
//! dengan beberapa perbedaan: bahasa browser tidak dipaksa en-US (UI ini berbahasa
//! pengguna), zona waktu hanya diubah di mode ketat, dan tidak ada klaim anonimitas.
//! Ini mitigasi, bukan Tor.
//!
//! Aturan yang dipegang:
//! * jangan berbohong soal mesin render (UA tidak diubah di skrip; host yang
//!   membuang token `Edg/` lewat pengaturan engine),
//! * jangan merusak situs biasa tanpa alasan (WebGL tetap jalan, hanya vendor/
//!   renderer yang diseragamkan; WebRTC tetap ada kecuali mode ketat),
//! * noise canvas berbasis seed per sesi, bukan pola tetap: pola tetap justru
//!   jadi pengenal lintas sesi yang stabil.

use std::time::{SystemTime, UNIX_EPOCH};

/// Nilai acak yang diambil sekali per sesi. Seed yang sama di dalam satu sesi
/// membuat situs tetap berfungsi, seed baru tiap start menghapus identitas
/// lintas sesi.
#[derive(Clone, Copy, Debug)]
pub struct SessionSeed(pub u32);

impl SessionSeed {
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        // Penghitung proses: dua panggilan dalam nanodetik yang sama tetap
        // mendapat seed berbeda (penting untuk uji dan untuk rotasi identitas).
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as u64;
        let mut x = nanos ^ ((std::process::id() as u64) << 32) ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 29;
        SessionSeed((x as u32) | 1)
    }
}

impl Default for SessionSeed {
    fn default() -> Self {
        Self::new()
    }
}

const ANTI_FP_TEMPLATE: &str = r##"
(() => {
  const SEED = __SEED__ >>> 0;
  const STRICT = __STRICT__;
  const def = (o, p, v) => { try { Object.defineProperty(o, p, { get: () => v, configurable: true }); } catch (e) {} };

  // Nilai desktop yang umum, bukan 2 core / 4 GB yang justru jarang dan mudah dikenali.
  def(navigator, 'hardwareConcurrency', 8);
  def(navigator, 'deviceMemory', 8);
  def(navigator, 'doNotTrack', '1');
  def(navigator, 'webdriver', false);

  // Jam: hanya di mode ketat, karena mengubah zona waktu harian bisa membingungkan.
  if (STRICT) {
    try {
      Date.prototype.getTimezoneOffset = () => 0;
      const dts = Date.prototype.toString;
      Date.prototype.toString = function () {
        return dts.call(this).replace(/GMT[+-]\d{4}[^)]*\)/, 'GMT+0000 (Coordinated Universal Time)');
      };
      const ro = Intl.DateTimeFormat.prototype.resolvedOptions;
      Intl.DateTimeFormat.prototype.resolvedOptions = function () {
        const o = ro.apply(this, arguments);
        try { o.timeZone = 'UTC'; } catch (e) {}
        return o;
      };
    } catch (e) {}
  }

  // Enumerasi perangkat media dikosongkan (id perangkat tetap terbaca tanpa izin).
  try {
    if (navigator.mediaDevices) {
      navigator.mediaDevices.enumerateDevices = () => Promise.resolve([]);
    }
  } catch (e) {}

  // Noise canvas: fungsi murni dari (indeks byte, seed sesi).
  const bit = (i) => {
    let x = (i ^ SEED) >>> 0;
    x = Math.imul(x ^ (x >>> 15), 0x2c1b3c6d) >>> 0;
    x = Math.imul(x ^ (x >>> 12), 0x297a2d39) >>> 0;
    return (x >>> 16) & 1;
  };
  const salt = (d) => {
    const n = d.data.length;
    for (let i = 0; i + 4 <= n; i += 16) d.data[i] = (d.data[i] ^ bit(i)) & 255;
  };
  try {
    const proto = CanvasRenderingContext2D.prototype;
    const gid = proto.getImageData;
    const tdu = HTMLCanvasElement.prototype.toDataURL;
    let painting = false;
    proto.getImageData = function () {
      const d = gid.apply(this, arguments);
      if (!painting) { try { salt(d); } catch (e) {} }
      return d;
    };
    HTMLCanvasElement.prototype.toDataURL = function () {
      try {
        const c = document.createElement('canvas');
        c.width = this.width; c.height = this.height;
        const x = c.getContext('2d');
        if (!x) return tdu.apply(this, arguments);
        x.drawImage(this, 0, 0);
        painting = true;
        const d = gid.call(x, 0, 0, c.width, c.height);
        painting = false;
        salt(d);
        x.putImageData(d, 0, 0);
        return tdu.apply(c, arguments);
      } catch (e) {
        return tdu.apply(this, arguments);
      }
    };
  } catch (e) {}

  // WebGL tetap tersedia (peta, game, situs 3D), hanya dua string identitas GPU
  // yang diseragamkan. Mode ketat mencabut konteksnya.
  try {
    for (const name of ['WebGLRenderingContext', 'WebGL2RenderingContext']) {
      const C = window[name];
      if (!C) continue;
      const gp = C.prototype.getParameter;
      C.prototype.getParameter = function (p) {
        if (p === 37445) return 'Generic';
        if (p === 37446) return 'Generic Renderer';
        return gp.apply(this, arguments);
      };
    }
    if (STRICT) {
      const orig = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type) {
        const t = String(type).toLowerCase();
        if (t === 'webgl' || t === 'webgl2' || t === 'experimental-webgl') return null;
        return orig.apply(this, arguments);
      };
    }
  } catch (e) {}

  // WebRTC: minta kandidat relay saja (tanpa alamat LAN). Mode ketat menghapusnya.
  try {
    if (STRICT) {
      delete window.RTCPeerConnection;
      delete window.webkitRTCPeerConnection;
      delete window.RTCDataChannel;
    } else if (window.RTCPeerConnection) {
      const RTC = window.RTCPeerConnection;
      const Patched = function (cfg, ...rest) {
        const c = Object.assign({}, cfg || {});
        c.iceTransportPolicy = 'relay';
        return new RTC(c, ...rest);
      };
      Patched.prototype = RTC.prototype;
      try { Object.setPrototypeOf(Patched, RTC); } catch (e) {}
      def(window, 'RTCPeerConnection', Patched);
    }
  } catch (e) {}
})();
"##;

/// Payload anti-fingerprinting untuk sesi ini.
pub fn antifp_js(seed: SessionSeed, strict: bool) -> String {
    ANTI_FP_TEMPLATE
        .replace("__SEED__", &seed.0.to_string())
        .replace("__STRICT__", if strict { "true" } else { "false" })
}

/// Skrip pemeriksa: melaporkan apa yang bisa dibaca halaman.
pub const PROBE_JS: &str = r##"
(() => {
  const fnv = (str) => {
    let h = 0x811c9dc5;
    for (let i = 0; i < str.length; i++) {
      h ^= str.charCodeAt(i);
      h = Math.imul(h, 0x01000193) >>> 0;
    }
    return ('00000000' + h.toString(16)).slice(-8);
  };
  const canvasHash = () => {
    try {
      const c = document.createElement('canvas');
      c.width = 220; c.height = 60;
      const x = c.getContext('2d');
      if (!x) return 'no-2d';
      x.textBaseline = 'top';
      x.font = '16px Arial';
      x.fillStyle = '#f60';
      x.fillRect(0, 0, 220, 60);
      x.fillStyle = '#069';
      x.fillText('NekoBrowse probe', 4, 8);
      x.fillStyle = 'rgba(102,204,0,0.7)';
      x.fillText('gnirts tset', 90, 30);
      const d = x.getImageData(0, 0, 220, 60);
      let s = '';
      for (let i = 0; i < d.data.length; i += 97) s += String.fromCharCode(d.data[i]);
      return fnv(s);
    } catch (e) { return 'err:' + e.name; }
  };
  const gl = () => {
    try {
      const c = document.createElement('canvas');
      const g = c.getContext('webgl') || c.getContext('experimental-webgl');
      if (!g) return { available: false };
      const dbg = g.getExtension('WEBGL_debug_renderer_info');
      return {
        available: true,
        vendor: dbg ? String(g.getParameter(dbg.UNMASKED_VENDOR_WEBGL)) : 'masked',
        renderer: dbg ? String(g.getParameter(dbg.UNMASKED_RENDERER_WEBGL)) : 'masked'
      };
    } catch (e) { return { available: false, error: e.name }; }
  };
  const out = {
    ua: navigator.userAgent,
    hc: navigator.hardwareConcurrency,
    mem: navigator.deviceMemory || null,
    langs: (navigator.languages || []).join(','),
    tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
    tzoff: new Date().getTimezoneOffset(),
    dnt: navigator.doNotTrack,
    webdriver: navigator.webdriver,
    webrtc: typeof window.RTCPeerConnection,
    devices: navigator.mediaDevices && navigator.mediaDevices.enumerateDevices ? 'api' : 'none',
    canvas1: canvasHash(),
    canvas2: canvasHash(),
    webgl: gl()
  };
  return JSON.stringify(out);
})()
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_is_seeded_and_complete() {
        let js = antifp_js(SessionSeed(12345), false);
        assert!(js.contains("12345"));
        assert!(js.contains("hardwareConcurrency"));
        assert!(js.contains("iceTransportPolicy"));
        assert!(!js.contains("__SEED__"));
        assert!(!js.contains("__STRICT__"));
    }

    #[test]
    fn strict_mode_differs() {
        let a = antifp_js(SessionSeed(1), false);
        let b = antifp_js(SessionSeed(1), true);
        assert!(a.contains("const STRICT = false"));
        assert!(b.contains("const STRICT = true"));
    }

    #[test]
    fn seeds_are_odd_and_vary() {
        let a = SessionSeed::new();
        let b = SessionSeed::new();
        assert_eq!(a.0 % 2, 1);
        assert_ne!(a.0, b.0, "dua sesi tidak boleh berbagi seed canvas");
    }

    #[test]
    fn probe_reports_what_we_check() {
        for key in ["canvas1", "webgl", "tzoff", "hc", "webrtc", "devices"] {
            assert!(PROBE_JS.contains(key), "probe tidak memuat {key}");
        }
    }
}
