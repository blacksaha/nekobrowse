//! Self-update: fetch a small JSON manifest, compare versions, download the
//! new build, verify its SHA-256, stage it, and swap it in on the next start.
//!
//! Manifest format:
//! { "version": "1.1.0", "url": "https://host/nekobrowse-1.1.0.exe", "sha256": "<hex>" }
//!
//! The download is only ever staged after its hash matches the manifest, and
//! the hash is re-checked right before the executable is replaced.

use std::path::{Path, PathBuf};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(serde::Deserialize, Debug)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

/// Numeric dotted version compare: is `candidate` newer than `current`?
pub fn is_newer(current: &str, candidate: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let (a, b) = (parts(current), parts(candidate));
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if y != x {
            return y > x;
        }
    }
    false
}

pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    let m: Manifest = serde_json::from_slice(bytes).map_err(|e| format!("manifest tidak valid: {e}"))?;
    if m.version.is_empty() || m.url.is_empty() || m.sha256.len() != 64 {
        return Err("manifest tidak lengkap".into());
    }
    if !m.url.starts_with("https://") && !m.url.starts_with("http://") {
        return Err("url manifest bukan http(s)".into());
    }
    Ok(m)
}

/// Minimal HTTP(S) GET on top of WinHTTP.
#[cfg(windows)]
pub fn http_get(url: &str) -> Result<Vec<u8>, String> {
    use windows::core::HSTRING;
    use windows::Win32::Networking::WinHttp::*;

    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("hanya http(s)".into());
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse::<u16>().map_err(|e| e.to_string())?),
        _ => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("host kosong".into());
    }

    unsafe {
        let session = WinHttpOpen(
            &HSTRING::from("NekoBrowse-updater/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen gagal".into());
        }
        let _ = WinHttpSetTimeouts(session, 4000, 4000, 6000, 8000);
        let connect = WinHttpConnect(session, &HSTRING::from(host), port, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("koneksi gagal".into());
        }
        let request = WinHttpOpenRequest(
            connect,
            &HSTRING::from("GET"),
            &HSTRING::from(path),
            None,
            None,
            std::ptr::null(),
            if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) },
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("request gagal".into());
        }
        let result = (|| -> Result<Vec<u8>, String> {
            WinHttpSendRequest(request, None, None, 0, 0, 0).map_err(|e| format!("kirim: {e}"))?;
            WinHttpReceiveResponse(request, std::ptr::null_mut()).map_err(|e| format!("respons: {e}"))?;
            let mut out = Vec::new();
            loop {
                let mut avail: u32 = 0;
                WinHttpQueryDataAvailable(request, &mut avail).map_err(|e| format!("query: {e}"))?;
                if avail == 0 {
                    break;
                }
                if out.len() + avail as usize > 64 * 1024 * 1024 {
                    return Err("unduhan terlalu besar".into());
                }
                let mut buf = vec![0u8; avail as usize];
                let mut read: u32 = 0;
                WinHttpReadData(request, buf.as_mut_ptr() as *mut _, avail, &mut read)
                    .map_err(|e| format!("baca: {e}"))?;
                if read == 0 {
                    break;
                }
                buf.truncate(read as usize);
                out.extend_from_slice(&buf);
            }
            if out.is_empty() {
                return Err("respons kosong".into());
            }
            Ok(out)
        })();
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        result
    }
}

#[cfg(not(windows))]
pub fn http_get(_url: &str) -> Result<Vec<u8>, String> {
    Err("hanya didukung di Windows".into())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StagedMeta {
    version: String,
    file: String,
    sha256: String,
}

/// Verify the download against the manifest hash and write it to `dir`.
pub fn stage(dir: &Path, m: &Manifest, bytes: &[u8]) -> Result<PathBuf, String> {
    let got = crate::crypto::sha256_hex(bytes);
    if !got.eq_ignore_ascii_case(&m.sha256) {
        return Err(format!("hash tidak cocok: manifest {}, unduhan {got}", m.sha256));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("dir update: {e}"))?;
    let name = format!("nekobrowse-{}.exe", m.version);
    let final_path = dir.join(&name);
    let part = dir.join(format!("{name}.part"));
    std::fs::write(&part, bytes).map_err(|e| format!("tulis unduhan: {e}"))?;
    std::fs::rename(&part, &final_path).map_err(|e| format!("rename unduhan: {e}"))?;
    let meta = StagedMeta { version: m.version.clone(), file: name, sha256: m.sha256.to_lowercase() };
    let meta_json = serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("update.json"), meta_json).map_err(|e| format!("tulis meta: {e}"))?;
    Ok(final_path)
}

/// Check the manifest and stage the new build. Ok(None) when up to date.
pub fn check_and_stage(manifest_url: &str, dir: &Path) -> Result<Option<String>, String> {
    let bytes = http_get(manifest_url)?;
    let m = parse_manifest(&bytes)?;
    if !is_newer(CURRENT_VERSION, &m.version) {
        return Ok(None);
    }
    let exe = http_get(&m.url)?;
    stage(dir, &m, &exe)?;
    Ok(Some(m.version))
}

/// Run a check in the background; never blocks the UI.
pub fn spawn_check(manifest_url: String) {
    std::thread::spawn(move || {
        let dir = crate::store::data_dir().join("update");
        match check_and_stage(&manifest_url, &dir) {
            Ok(Some(v)) => eprintln!("[neko] update {v} siap dipasang pada start berikutnya"),
            Ok(None) => eprintln!("[neko] update: sudah versi terbaru ({CURRENT_VERSION})"),
            Err(e) => eprintln!("[neko] cek update gagal: {e}"),
        }
    });
}

/// Apply a staged update over `exe_path`. The old binary is kept as `.old`.
pub fn apply_staged(dir: &Path, exe_path: &Path) -> Result<Option<String>, String> {
    let meta_path = dir.join("update.json");
    let Ok(raw) = std::fs::read(&meta_path) else { return Ok(None) };
    let meta: StagedMeta = serde_json::from_slice(&raw).map_err(|e| format!("meta update: {e}"))?;
    let staged = dir.join(&meta.file);
    let bytes = std::fs::read(&staged).map_err(|e| format!("baca update: {e}"))?;
    let got = crate::crypto::sha256_hex(&bytes);
    if !got.eq_ignore_ascii_case(&meta.sha256) {
        let _ = std::fs::remove_file(&meta_path);
        let _ = std::fs::remove_file(&staged);
        return Err("hash update tidak cocok, dibatalkan".into());
    }
    let old = exe_path.with_extension("exe.old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe_path, &old).map_err(|e| format!("rename exe lama: {e}"))?;
    if let Err(e) = std::fs::copy(&staged, exe_path) {
        let _ = std::fs::rename(&old, exe_path);
        return Err(format!("pasang update: {e}"));
    }
    let _ = std::fs::remove_file(&meta_path);
    let _ = std::fs::remove_file(&staged);
    Ok(Some(meta.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("1.0.0", "1.0.1"));
        assert!(is_newer("1.0.0", "1.1"));
        assert!(is_newer("0.9.9", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.2.0", "1.1.9"));
        assert!(!is_newer("1.0.0", "v1.0"));
    }

    #[test]
    fn manifest_validation() {
        let good = br#"{"version":"1.1.0","url":"https://example.com/a.exe","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
        assert!(parse_manifest(good).is_ok());
        assert!(parse_manifest(br#"{"version":"1.1.0","url":"ftp://x/a.exe","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#).is_err());
        assert!(parse_manifest(br#"{"version":"1.1.0","url":"https://x/a.exe","sha256":"short"}"#).is_err());
        assert!(parse_manifest(b"not json").is_err());
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neko-update-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn staging_rejects_bad_hash_and_accepts_good_one() {
        let dir = tmp_dir("stage");
        let payload = b"new browser binary";
        let good = crate::crypto::sha256_hex(payload);
        let bad = Manifest { version: "9.9.9".into(), url: "https://x/a.exe".into(), sha256: "0".repeat(64) };
        assert!(stage(&dir, &bad, payload).is_err());
        assert!(!dir.join("update.json").exists());
        let m = Manifest { version: "9.9.9".into(), url: "https://x/a.exe".into(), sha256: good };
        let path = stage(&dir, &m, payload).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        assert!(dir.join("update.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_swaps_executable() {
        let dir = tmp_dir("apply");
        let exe = dir.join("nekobrowse.exe");
        std::fs::write(&exe, b"old binary").unwrap();
        let payload = b"new binary";
        let m = Manifest { version: "9.9.9".into(), url: "https://x/a.exe".into(), sha256: crate::crypto::sha256_hex(payload) };
        stage(&dir, &m, payload).unwrap();
        let applied = apply_staged(&dir, &exe).unwrap();
        assert_eq!(applied.as_deref(), Some("9.9.9"));
        assert_eq!(std::fs::read(&exe).unwrap(), payload);
        assert!(exe.with_extension("exe.old").exists());
        assert!(!dir.join("update.json").exists());
        // second call is a no-op
        assert!(apply_staged(&dir, &exe).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_refuses_tampered_staged_file() {
        let dir = tmp_dir("tamper");
        let exe = dir.join("nekobrowse.exe");
        std::fs::write(&exe, b"old binary").unwrap();
        let payload = b"new binary";
        let m = Manifest { version: "9.9.9".into(), url: "https://x/a.exe".into(), sha256: crate::crypto::sha256_hex(payload) };
        let path = stage(&dir, &m, payload).unwrap();
        std::fs::write(&path, b"tampered!").unwrap();
        assert!(apply_staged(&dir, &exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old binary");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
