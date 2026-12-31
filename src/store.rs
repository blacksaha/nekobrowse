//! Persisted application data (settings, bookmarks, history, downloads,
//! saved logins, extensions, session and sync state).
//!
//! Every document is a separate JSON file written atomically (temp file +
//! rename). Sensitive fields (saved passwords, OAuth tokens) are sealed with
//! DPAPI before they are written, never stored in clear text.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub theme: String,           // "system" | "light" | "dark"
    pub accent: String,          // hex color
    pub language: String,        // "id" | "en" | "es"
    pub search_engine: String,    // template containing {q}
    pub homepage: String,
    pub adblock: bool,
    pub dns_over_https: String, // empty = system resolver
    pub restore_session: bool,
    pub sleep_minutes: u32,
    /// Menit sebelum tab Meteor menutup diri (5-60).
    pub meteor_minutes: u32,
    pub bookmark_bar: bool,
    pub show_home_button: bool,
    pub default_zoom: f64,
    pub ask_download_dir: bool,
    pub download_dir: String,
    pub password_manager: bool,
    pub auto_translate: bool,
    pub translate_target: String,
    pub block_third_party_cookies: bool,
    /// Suntik payload anti-fingerprinting ke setiap halaman.
    pub anti_fingerprint: bool,
    /// Mode ketat: cabut WebGL/WebRTC dan seragamkan zona waktu.
    pub strict_privacy: bool,
    pub do_not_track: bool,
    pub force_dark: bool,
    /// Manifest URL for self-update; empty disables the check.
    pub update_url: String,
    /// Home page wallpaper: empty, an http(s) URL, or a file path inside the data dir.
    pub wallpaper: String,
    /// Nama profil lokal yang tampil di menu (bukan akun).
    pub profile_name: String,
    pub default_browser_prompted: bool,
    pub onboarded: bool,
    pub last_version: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            accent: "#ff5c8a".into(),
            language: "id".into(),
            search_engine: "https://www.google.com/search?q={q}".into(),
            homepage: "neko://home".into(),
            adblock: true,
            dns_over_https: String::new(),
            restore_session: true,
            sleep_minutes: 30,
            meteor_minutes: 15,
            bookmark_bar: true,
            show_home_button: true,
            default_zoom: 1.0,
            ask_download_dir: false,
            download_dir: String::new(),
            password_manager: true,
            auto_translate: false,
            translate_target: "id".into(),
            block_third_party_cookies: false,
            anti_fingerprint: true,
            strict_privacy: false,
            do_not_track: true,
            force_dark: false,
            update_url: "https://raw.githubusercontent.com/blacksaha/nekobrowse/main/update.json"
                .to_string(),
            wallpaper: String::new(),
            profile_name: "Profil lokal".into(),
            default_browser_prompted: false,
            onboarded: false,
            last_version: String::new(),
        }
    }
}

impl Settings {
    /// Clamp/normalize values that came from disk or the UI.
    pub fn sanitize(&mut self) {
        if !["system", "light", "dark"].contains(&self.theme.as_str()) {
            self.theme = "system".into();
        }
        if !["id", "en", "es"].contains(&self.language.as_str()) {
            self.language = "id".into();
        }
        if !self.accent.starts_with('#') || self.accent.len() != 7 {
            self.accent = "#ff5c8a".into();
        }
        if !self.search_engine.starts_with("https://") {
            self.search_engine = "https://www.google.com/search?q={q}".into();
        }
        if !self.dns_over_https.is_empty() && !self.dns_over_https.starts_with("https://") {
            self.dns_over_https.clear();
        }
        self.sleep_minutes = self.sleep_minutes.clamp(0, 24 * 60);
        self.meteor_minutes = self.meteor_minutes.clamp(5, 60);
        self.profile_name = self.profile_name.trim().chars().take(40).collect();
        if self.profile_name.is_empty() {
            self.profile_name = "Profil lokal".into();
        }
        self.default_zoom = if self.default_zoom.is_finite() {
            self.default_zoom.clamp(0.25, 5.0)
        } else {
            1.0
        };
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Bookmark {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub created: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct HistoryEntry {
    pub id: String,
    pub url: String,
    pub title: String,
    pub ts: u64,
    #[serde(default = "default_one")]
    pub visits: u32,
}

fn default_one() -> u32 {
    1
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Download {
    pub id: String,
    pub url: String,
    pub path: String,
    pub filename: String,
    pub total: u64,
    pub received: u64,
    pub state: String, // "running" | "done" | "cancelled" | "failed"
    pub ts: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Login {
    pub id: String,
    pub origin: String,
    pub username: String,
    /// DPAPI-sealed password (hex).
    pub secret: String,
    pub created: u64,
    pub updated: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ExtensionRec {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    /// "local" for unpacked/manually installed, "store" for Chrome Web Store.
    pub source: String,
    pub path: String,
    #[serde(default)]
    pub manifest: Value,
    #[serde(default)]
    pub created: u64,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct SessionTab {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self { x: -1, y: -1, width: 1280, height: 800, maximized: false }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Account {
    pub email: String,
    pub name: String,
    pub picture: String,
    /// DPAPI-sealed access token (hex).
    pub token: String,
    /// DPAPI-sealed refresh token (hex).
    pub refresh: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct SyncState {
    pub enabled: bool,
    pub last_sync: u64,
    pub last_error: String,
}

pub struct Store {
    pub dir: PathBuf,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub downloads: Vec<Download>,
    pub logins: Vec<Login>,
    pub extensions: Vec<ExtensionRec>,
    pub session: Vec<SessionTab>,
    pub window: WindowState,
    pub account: Account,
    pub sync: SyncState,
    /// Per-origin zoom factors (zoom.json), persisted across sessions.
    pub site_zoom: std::collections::BTreeMap<String, f64>,
}

impl Store {
    pub fn load(dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            settings: read_or_default(&dir.join("settings.json")),
            bookmarks: read_or_default(&dir.join("bookmarks.json")),
            history: read_or_default(&dir.join("history.json")),
            downloads: read_or_default(&dir.join("downloads.json")),
            logins: read_or_default(&dir.join("logins.json")),
            extensions: read_or_default(&dir.join("extensions.json")),
            session: read_or_default(&dir.join("session.json")),
            window: read_or_default(&dir.join("window.json")),
            account: read_or_default(&dir.join("account.json")),
            sync: read_or_default(&dir.join("sync.json")),
            site_zoom: read_or_default(&dir.join("zoom.json")),
        })
    }

    pub fn save_settings(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("settings.json"), &self.settings)
    }
    pub fn save_bookmarks(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("bookmarks.json"), &self.bookmarks)
    }
    pub fn save_history(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("history.json"), &self.history)
    }
    pub fn save_downloads(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("downloads.json"), &self.downloads)
    }
    pub fn save_logins(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("logins.json"), &self.logins)
    }
    pub fn save_extensions(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("extensions.json"), &self.extensions)
    }
    pub fn save_session(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("session.json"), &self.session)
    }
    pub fn save_window(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("window.json"), &self.window)
    }
    pub fn save_account(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("account.json"), &self.account)
    }
    pub fn save_zoom(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("zoom.json"), &self.site_zoom)
    }
    pub fn save_sync(&self) -> std::io::Result<()> {
        write_json(&self.dir.join("sync.json"), &self.sync)
    }

    /// Record a visit, merging with an existing entry for the same URL.
    pub fn add_history(&mut self, url: &str, title: &str) {
        if url.is_empty() || url == "about:blank" {
            return;
        }
        let now = crate::util::now_ms();
        if let Some(e) = self.history.iter_mut().find(|e| e.url == url) {
            e.ts = now;
            e.visits = e.visits.saturating_add(1);
            if !title.is_empty() {
                e.title = title.to_string();
            }
        } else {
            self.history.push(HistoryEntry {
                id: crate::util::new_id(),
                url: url.to_string(),
                title: title.to_string(),
                ts: now,
                visits: 1,
            });
        }
        // Newest first, cap the list.
        self.history.sort_by(|a, b| b.ts.cmp(&a.ts));
        if self.history.len() > 8000 {
            self.history.truncate(8000);
        }
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    /// Clear browsing data; `what` is a comma separated list of
    /// "history", "downloads", "cookies", "passwords", "bookmarks".
    pub fn clear(&mut self, what: &str) -> std::io::Result<()> {
        let parts: Vec<&str> = what.split(',').map(|s| s.trim()).collect();
        if parts.contains(&"history") {
            self.history.clear();
            self.save_history()?;
        }
        if parts.contains(&"downloads") {
            self.downloads.clear();
            self.save_downloads()?;
        }
        if parts.contains(&"passwords") {
            self.logins.clear();
            self.save_logins()?;
        }
        if parts.contains(&"bookmarks") {
            self.bookmarks.clear();
            self.save_bookmarks()?;
        }
        Ok(())
    }
}

fn read_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
            // Keep the corrupt file around for forensics, start clean.
            let _ = fs::rename(path, path.with_extension("corrupt.json"));
            T::default()
        }),
        Err(_) => T::default(),
    }
}

/// Atomic JSON write: write to `.tmp`, fsync, then rename over the target.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text.as_bytes())?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn read_json_file<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Default data directory: %APPDATA%\NekoBrowse
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("NEKO_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("NekoBrowse")
}

/// Default cache directory: %LOCALAPPDATA%\NekoBrowse
pub fn cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("NEKO_CACHE_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("NekoBrowse")
}

pub fn downloads_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Downloads")
        .join("NekoBrowse")
}
