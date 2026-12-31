//! Application core: the Win32 shell, tab manager and WebView2 event wiring.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use windows::core::{w, BOOL, Error, HSTRING, Interface, PWSTR, Result};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetWindowRect, IsZoomed, KillTimer, PostMessageW,
    RegisterWindowMessageW, SendMessageW, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
    SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SM_CXFRAME, SM_CXPADDEDBORDER, SM_CYFRAME, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_GETMINMAXINFO, WM_NCCALCSIZE, WM_SIZE, MINMAXINFO,
    NCCALCSIZE_PARAMS, SWP_NOACTIVATE, SWP_NOZORDER,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
    ContextMenuRequestedEventHandler,
    DocumentTitleChangedEventHandler, DownloadStartingEventHandler,
    FaviconChangedEventHandler, HistoryChangedEventHandler, IsDocumentPlayingAudioChangedEventHandler,
    NavigationCompletedEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
    SourceChangedEventHandler, StateChangedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler, WindowCloseRequestedEventHandler,
    take_pwstr,
};

use crate::adblock;
use crate::store::{self, Store};
use crate::util;
use crate::webview::{self, WebViewHost};
use crate::win;

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub fn app() -> Option<Rc<App>> {
    APP.with(|a| a.borrow().clone())
}

// Window message / hit-test constants (kept local so we do not depend on
// the exact typed constants of the windows crate).
/// Logical height of the bookmark bar (scaled at layout time).
const BAR_H: u32 = 30;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_TIMER: u32 = 0x0113;
const HT_CAPTION: isize = 2;

pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub pinned: bool,
    pub private: bool,
    pub muted: bool,
    pub audible: bool,
    pub error: bool,
    pub error_url: Option<String>,
    /// One-shot: the next failed navigation is the address behind the error
    /// page, so Back should skip it and keep going.
    pub skip_failed_back: bool,
    pub suspended: bool,
    pub last_used: Cell<u64>,
    pub view: Option<WebViewHost>,
}

impl Tab {
    pub fn to_json(&self, active: bool) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "url": self.url,
            "display": pretty_url(&self.url),
            "title": if self.title.is_empty() { self.url.clone() } else { self.title.clone() },
            "favicon": self.favicon,
            "loading": self.loading,
            "active": active,
            "pinned": self.pinned,
            "private": self.private,
            "muted": self.muted,
            "audible": self.audible,
            "error": self.error,
            "suspended": self.suspended,
            "canBack": self.can_back,
            "canForward": self.can_forward,
        })
    }
}

/// Hapus folder data sementara setelah proses ini keluar: file WebView2 masih
/// terkunci selama browser hidup, jadi penghapusan dititipkan ke proses
/// pembersih (`--cleanup-dir`) yang mencoba berulang.
fn cleanup_dir_later(dir: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--cleanup-dir")
            .arg(dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

/// Turn internal URLs into their friendly form for the omnibox.
pub fn pretty_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("https://neko.local/") {
        let page = rest.trim_end_matches(".html").trim_end_matches('/');
        return format!("neko://{page}");
    }
    url.to_string()
}

/// Map `neko://<page>` to the internal page served from the ui folder.
pub fn internal_url(ui_dir: &Path, url: &str) -> Option<String> {
    let rest = url.strip_prefix("neko://")?;
    let page = rest.trim_matches('/').split(['?', '#']).next().unwrap_or("home");
    let page = if page.is_empty() { "home" } else { page };
    let safe: String = page
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let safe = if safe.is_empty() { "home".to_string() } else { safe };
    let exists = ui_dir.join("internal").join(format!("{safe}.html")).exists();
    let file = if exists { safe } else { "404".to_string() };
    Some(format!("https://neko.local/{file}.html"))
}

pub struct App {
    pub hwnd: HWND,
    pub env: ICoreWebView2Environment,
    pub data_dir: PathBuf,
    pub ui_dir: PathBuf,
    pub ui: RefCell<Option<WebViewHost>>,
    pub ui_ready: Cell<bool>,
    pub tabs: RefCell<Vec<Tab>>,
    pub active: RefCell<Option<String>>,
    pub store: RefCell<Store>,
    pub scale: Cell<f64>,
    pub inset: Cell<i32>,
    pub overlay: Cell<bool>,
    pub fullscreen: Cell<bool>,
    pub adblocked: Cell<u64>,
    pub closed_tabs: RefCell<Vec<store::SessionTab>>,
    pub downloads_active: RefCell<Vec<(String, ICoreWebView2DownloadOperation)>>,
    pub blocklist: adblock::Rules,
    pub job_msg: u32,
    /// Seed acak per sesi untuk noise anti-fingerprinting.
    pub seed: Cell<crate::privacy::SessionSeed>,
    pub deferred: RefCell<Vec<Box<dyn FnOnce(&App)>>>,
    pub pending_password: RefCell<Option<(String, String, String)>>,
    /// Diagnostics results from worker threads, drained by the window procedure.
    pub diag_results: std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>,
    /// Hasil cek pembaruan dari thread latar, dikuras oleh window procedure.
    pub update_results: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    /// This process is a separate private window: it never reads or writes the
    /// shared session/window state, and starts with one InPrivate tab.
    pub private_window: Cell<bool>,
    /// Batas waktu tab Meteor (unix ms, 0 = bukan tab Meteor). Saat lewat,
    /// jendela menutup diri dan folder datanya sementara dihapus.
    pub meteor_deadline: Cell<u64>,
}

/// WM_APP + 1: a worker thread has a diagnostics result ready.
pub const WM_APP_DIAG: u32 = 0x8000 + 1;
pub const WM_APP_UPDATE: u32 = 0x8000 + 2;

impl App {
    pub fn run() -> Result<()> {
        let private_mode = std::env::args().any(|a| a == "--private");
        let data_dir = store::data_dir();
        let cache_dir = store::cache_dir();
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| Error::new(E_FAIL, format!("cache dir: {e}")))?;
        let ui_dir = cache_dir.join("ui");
        crate::assets::write_ui(&ui_dir).map_err(|e| Error::new(E_FAIL, format!("ui assets: {e}")))?;

        let store = Store::load(&data_dir).map_err(|e| Error::new(E_FAIL, format!("data dir: {e}")))?;

        // A verified update staged on a previous run is swapped in before
        // anything else starts, then this process hands over to it.
        let update_dir = data_dir.join("update");
        let exe = std::env::current_exe().unwrap_or_default();
        match crate::update::apply_staged(&update_dir, &exe) {
            Ok(Some(v)) => {
                eprintln!("[neko] update {v} dipasang, menjalankan ulang");
                let _ = std::process::Command::new(&exe).spawn();
                return Ok(());
            }
            Ok(None) => {}
            Err(e) => eprintln!("[neko] update dibatalkan: {e}"),
        }

        let title = if private_mode { "NekoBrowse (Privat)" } else { "NekoBrowse" };
        let hwnd = win::create_main_window(title, store.window.width.max(800), store.window.height.max(600))?;
        let start_maximized = !private_mode && store.window.maximized;
        if !private_mode && (store.window.x != -1 || store.window.y != -1) {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    store.window.x,
                    store.window.y,
                    store.window.width.max(800),
                    store.window.height.max(600),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }

        let mut extra = String::new();
        let mut enable: Vec<&str> = Vec::new();
        // Flag milik sebuah fitur harus digabung dalam SATU --enable-features /
        // --disable-features: Chromium hanya memakai kemunculan terakhir.
        let mut disable: Vec<&str> = Vec::new();
        if !store.settings.dns_over_https.is_empty() {
            enable.push("DnsOverHttps");
            extra.push_str(&format!(
                "--dns-over-https-templates={} ",
                store.settings.dns_over_https
            ));
        }
        if store.settings.do_not_track {
            enable.push("EnableDoNotTrack");
        }
        if store.settings.force_dark {
            extra.push_str("--blink-settings=forceDarkModeEnabled=true,forceDarkModeImagePolicy=2 ");
        }
        if !enable.is_empty() {
            extra.push_str(&format!("--enable-features={} ", enable.join(",")));
        }
        // Default privasi dari pelajaran RustChrome: tanpa prefetch DNS dan ping
        // pelacak, WebRTC tidak boleh membocorkan alamat LAN, dan fitur UI Edge
        // yang tidak dipakai NekoBrowse dimatikan (mengurangi permukaan).
        // Catatan: UserAgentClientHint TIDAK dimasukkan - sudah diuji dan Edge 160
        // tetap mengirim Sec-CH-UA "Microsoft Edge WebView2" walau flag ini ada.
        for f in ["msEdgeSidebarV2", "msEdgeShoppingAssistant", "msFeedback", "msEdgeCollections"] {
            disable.push(f);
        }
        extra.push_str(
            "--dns-prefetch-disable --no-pings \
             --force-webrtc-ip-handling-policy=disable_non_proxied_udp ",
        );
        extra.push_str(&format!("--disable-features={} ", disable.join(",")));
        if store.settings.block_third_party_cookies {
            // Satu-satunya cara WebView2 benar-benar berhenti mengirim cookie pihak
            // ketiga: flag Chromium phaseout (API tracking prevention saja tidak
            // menyentuh cookie). Hanya berlaku saat start.
            extra.push_str("--test-third-party-cookie-phaseout ");
        }
        let env = webview::create_environment(&cache_dir.join("WebView2"), extra.trim())?;

        let app = Rc::new(App {
            hwnd,
            env,
            data_dir,
            ui_dir,
            ui: RefCell::new(None),
            ui_ready: Cell::new(false),
            tabs: RefCell::new(Vec::new()),
            active: RefCell::new(None),
            store: RefCell::new(store),
            scale: Cell::new(win::scale(hwnd)),
            inset: Cell::new(112),
            overlay: Cell::new(false),
            fullscreen: Cell::new(false),
            adblocked: Cell::new(0),
            closed_tabs: RefCell::new(Vec::new()),
            downloads_active: RefCell::new(Vec::new()),
            blocklist: adblock::blocklist(),
            job_msg: unsafe { RegisterWindowMessageW(w!("NekoJobDone")) },
            seed: Cell::new(crate::privacy::SessionSeed::new()),
            deferred: RefCell::new(Vec::new()),
            pending_password: RefCell::new(None),
            diag_results: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            update_results: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            private_window: Cell::new(private_mode),
            meteor_deadline: Cell::new(0),
        });
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
        app.start()?;

        let update_url = app.store.borrow().settings.update_url.clone();
        if !update_url.is_empty() {
            crate::update::spawn_check(update_url);
        }
        win::show(hwnd);
        if start_maximized {
            unsafe {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            }
        }
        win::message_loop()
    }

    fn start(&self) -> Result<()> {
        self.create_ui()?;
        if self.private_window.get() {
            let home = self.store.borrow().settings.homepage.clone();
            self.open_tab(&home, true, true)?;
        } else {
            self.restore_or_home()?;
        }
        self.layout();
        unsafe {
            let _ = SetTimer(Some(self.hwnd), 1, 60_000, None);
        }
        // Tab Meteor: menutup diri setelah N menit, seperti meteor yang habis.
        if let Ok(raw) = std::env::var("NEKO_METEOR_MINUTES") {
            if let Ok(min) = raw.trim().parse::<u32>() {
                if min > 0 {
                    self.meteor_deadline.set(util::now_ms() + (min as u64) * 60_000);
                    self.meteor_tick();
                    unsafe {
                        let _ = SetTimer(Some(self.hwnd), 2, 1_000, None);
                    }
                }
            }
        }
        Ok(())
    }

    fn create_ui(&self) -> Result<()> {
        let rect = self.client_rect();
        let view = WebViewHost::create(&self.env, self.hwnd, rect, false)?;
        view.init_settings(true)?;
        view.map_host("app.local", &self.ui_dir)?;
        view.map_host("neko.local", &self.ui_dir.join("internal"))?;

        let mut token: i64 = 0;
        let handler = WebMessageReceivedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
                crate::bridge::on_ui_message(&args);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_WebMessageReceived(&handler, &mut token)?;
        }
        let handler = NavigationCompletedEventHandler::create(Box::new(|_, args| {
            if let Some(app) = app() {
                let mut ok = BOOL(0);
                let success = args
                    .as_ref()
                    .map(|a| unsafe { a.IsSuccess(&mut ok) }.is_ok() && ok.as_bool())
                    .unwrap_or(false);
                app.ui_ready.set(false);
                if success {
                    app.ui_ready.set(true);
                    app.send_state();
                } else {
                    eprintln!("[neko] UI failed to load");
                }
            }
            Ok(())
        }));
        unsafe {
            view.core.add_NavigationCompleted(&handler, &mut token)?;
        }
        view.navigate("https://app.local/index.html")?;
        *self.ui.borrow_mut() = Some(view);
        Ok(())
    }

    fn restore_or_home(&self) -> Result<()> {
        let restore = {
            let s = self.store.borrow();
            s.settings.restore_session && !s.session.is_empty()
        };
        if restore {
            let session = self.store.borrow().session.clone();
            for t in session {
                self.open_tab(&t.url, false, true)?;
            }
            if let Some(first) = self.tabs.borrow().first() {
                self.activate_tab(&first.id);
            }
        } else {
            let home = self.store.borrow().settings.homepage.clone();
            self.open_tab(&home, false, true)?;
        }
        Ok(())
    }

    pub fn client_rect(&self) -> RECT {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        rc
    }

    pub fn content_rect(&self) -> RECT {
        let rc = self.client_rect();
        if self.fullscreen.get() {
            return rc;
        }
        let bar = if self.store.borrow().settings.bookmark_bar { BAR_H } else { 0 };
        let top = ((self.inset.get() + bar as i32) as f64 * self.scale.get()).round() as i32;
        RECT { left: 0, top: top.min(rc.bottom), right: rc.right, bottom: rc.bottom }
    }

    pub fn layout(&self) {
        let rc = self.client_rect();
        let content = self.content_rect();
        let active = self.active.borrow().clone();
        let welcome = !self.store.borrow().settings.onboarded;
        let overlay = self.overlay.get() || welcome;
        if let Some(ui) = self.ui.borrow().as_ref() {
            // The chrome UI only needs the strip above the page, except while a
            // popover/overlay is open (then it covers the whole window and the
            // page view is hidden).
            let ui_rect = if overlay || self.fullscreen.get() {
                rc
            } else {
                RECT { left: 0, top: 0, right: rc.right, bottom: content.top }
            };
            let _ = ui.set_bounds(ui_rect);
        }
        for tab in self.tabs.borrow().iter() {
            if let Some(view) = &tab.view {
                let _ = view.set_bounds(content);
                let visible = !overlay && Some(&tab.id) == active.as_ref();
                let _ = view.set_visible(visible);
                if !tab.suspended {
                    // Hidden tabs keep their page but drop to the engine's low
                    // memory target; the active tab gets the normal budget back.
                    let _ = view.set_memory_level(!visible);
                }
                if visible {
                    let _ = view.raise();
                }
            }
        }
    }

    /// Suntik perlindungan sidik jari ke satu webview halaman.
    ///
    /// Skrip berjalan di awal dokumen (sebelum kode situs), jadi berlaku untuk
    /// tab yang dibuat setelah setelan dibaca. UA tidak diubah: header
    /// Sec-CH-UA tetap menyebut Edge/WebView2, dan UA yang berbeda dari header
    /// justru jadi penanda yang lebih jarang.
    fn apply_privacy(&self, view: &WebViewHost) {
        let (on, strict) = {
            let st = self.store.borrow();
            (st.settings.anti_fingerprint, st.settings.strict_privacy)
        };
        if !on {
            return;
        }
        let js = crate::privacy::antifp_js(self.seed.get(), strict);
        let _ = view.add_document_script(&js);
    }

    pub fn open_tab(&self, url: &str, private: bool, activate: bool) -> Result<String> {
        let id = util::new_id();
        let rect = self.content_rect();
        let view = WebViewHost::create(&self.env, self.hwnd, rect, private)?;
        let _ = view
            .set_tracking_prevention(self.store.borrow().settings.block_third_party_cookies);
        view.init_settings(false)?;
        self.apply_privacy(&view);
        let tab = Tab {
            id: id.clone(),
            url: url.to_string(),
            title: String::new(),
            favicon: String::new(),
            loading: true,
            can_back: false,
            can_forward: false,
            pinned: false,
            private,
            muted: false,
            audible: false,
            error: false,
            error_url: None,
            skip_failed_back: false,
            suspended: false,
            last_used: Cell::new(util::now_ms()),
            view: Some(view.clone()),
        };
        self.tabs.borrow_mut().push(tab);
        let _ = self.attach_tab_events(&id, &view);
        let _ = view.map_host("neko.local", &self.ui_dir.join("internal"));
        let target = if let Some(u) = internal_url(&self.ui_dir, url) {
            u
        } else {
            url.to_string()
        };
        if let Err(e) = view.navigate(&target) {
            eprintln!("[neko] tab navigate failed: {e} ({target})");
        }
        let _ = view.set_zoom(self.store.borrow().settings.default_zoom);
        if activate {
            self.activate_tab(&id);
        } else {
            let _ = view.set_visible(false);
        }
        self.send_tabs();
        Ok(id)
    }

    pub fn close_tab(&self, id: &str) {
        let removed = {
            let mut tabs = self.tabs.borrow_mut();
            let pos = tabs.iter().position(|t| t.id == id);
            pos.map(|p| tabs.remove(p))
        };
        let Some(tab) = removed else { return };
        if !tab.private {
            self.closed_tabs.borrow_mut().push(store::SessionTab {
                url: tab.url.clone(),
                title: tab.title.clone(),
                pinned: tab.pinned,
            });
            if self.closed_tabs.borrow().len() > 25 {
                self.closed_tabs.borrow_mut().remove(0);
            }
        }
        if let Some(view) = &tab.view {
            view.close();
        }
        let was_active = self.active.borrow().as_deref() == Some(id);
        if was_active {
            let next = {
                let tabs = self.tabs.borrow();
                tabs.last().map(|t| t.id.clone())
            };
            *self.active.borrow_mut() = None;
            if let Some(next) = next {
                self.activate_tab(&next);
            }
        }
        if self.tabs.borrow().is_empty() {
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        self.send_tabs();
        self.layout();
    }

    pub fn activate_tab(&self, id: &str) {
        {
            let tabs = self.tabs.borrow();
            if let Some(t) = tabs.iter().find(|t| t.id == id) {
                t.last_used.set(util::now_ms());
            }
        }
        *self.active.borrow_mut() = Some(id.to_string());
        self.overlay.set(false);
        self.layout();
        self.send_tabs();
        let sleeping = self.tab_by_id(id).map(|t| t.view.is_none()).unwrap_or(false);
        if sleeping {
            let id2 = id.to_string();
            self.defer(move |a| a.wake_tab(&id2));
        }
        if let Some(tab) = self.tab_by_id(id) {
            if let Some(v) = &tab.view {
                if tab.suspended {
                    let _ = v.resume();
                    self.update_tab(id, |t| t.suspended = false);
                }
                v.focus();
                let _ = v.set_visible(true);
            }
            self.send_nav(&tab);
        }
    }

    pub fn tab_by_id(&self, id: &str) -> Option<Tab> {
        let tabs = self.tabs.borrow();
        tabs.iter().find(|t| t.id == id).map(|t| Tab {
            id: t.id.clone(),
            url: t.url.clone(),
            title: t.title.clone(),
            favicon: t.favicon.clone(),
            loading: t.loading,
            can_back: t.can_back,
            can_forward: t.can_forward,
            pinned: t.pinned,
            private: t.private,
            muted: t.muted,
            audible: t.audible,
            error: t.error,
            error_url: t.error_url.clone(),
            skip_failed_back: t.skip_failed_back,
            suspended: t.suspended,
            last_used: Cell::new(t.last_used.get()),
            view: t.view.clone(),
        })
    }

    pub fn active_tab(&self) -> Option<Tab> {
        let id = self.active.borrow().clone()?;
        self.tab_by_id(&id)
    }

    pub fn update_tab<F: FnOnce(&mut Tab)>(&self, id: &str, f: F) {
        let mut tabs = self.tabs.borrow_mut();
        if let Some(t) = tabs.iter_mut().find(|t| t.id == id) {
            f(t);
        }
    }

    pub fn navigate(&self, url: &str) {
        let Some(tab) = self.active_tab() else { return };
        let target = if let Some(u) = internal_url(&self.ui_dir, url) {
            u
        } else {
            let search = self.store.borrow().settings.search_engine.clone();
            util::normalize_url(url, &search)
        };
        if let Some(v) = &tab.view {
            let _ = v.navigate(&target);
        }
    }

    pub fn navigate_tab(&self, id: &str, url: &str) {
        let target = if let Some(u) = internal_url(&self.ui_dir, url) {
            u
        } else {
            let search = self.store.borrow().settings.search_engine.clone();
            util::normalize_url(url, &search)
        };
        if let Some(tab) = self.tab_by_id(id) {
            if let Some(v) = &tab.view {
                let _ = v.navigate(&target);
            }
        }
    }

    pub fn new_tab(&self, url: Option<&str>, private: bool) {
        let target = url
            .map(|s| s.to_string())
            .unwrap_or_else(|| self.store.borrow().settings.homepage.clone());
        if let Err(e) = self.open_tab(&target, private, true) {
            self.toast(&format!("Gagal membuka tab: {e}"));
        }
    }

    pub fn ui_send(&self, value: &serde_json::Value) {
        if let Some(ui) = self.ui.borrow().as_ref() {
            let _ = ui.post_json(&serde_json::to_string(value).unwrap_or_default());
        }
    }

    /// Memory counters of this process (and therefore its WebView2 hosts).
    pub fn memory_info(&self) -> serde_json::Value {
        let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
        let ok = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut c as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
            .is_ok()
        };
        if !ok {
            return serde_json::json!({"ok": false});
        }
        let tabs = self.tabs.borrow().len();
        let webviews = self.tabs.borrow().iter().filter(|t| t.view.is_some()).count();
        serde_json::json!({
            "ok": true,
            "workingSet": c.WorkingSetSize as u64,
            "peakWorkingSet": c.PeakWorkingSetSize as u64,
            "privateBytes": c.PrivateUsage as u64,
            "pagefile": c.PagefileUsage as u64,
            "pageFaults": c.PageFaultCount as u64,
            "tabs": tabs,
            "liveWebviews": webviews,
        })
    }

    pub fn toast(&self, text: &str) {
        self.ui_send(&serde_json::json!({"type": "toast", "text": text}));
    }

    pub fn tab_json(&self, tab: &Tab) -> serde_json::Value {
        let active = self.active.borrow().as_deref() == Some(tab.id.as_str());
        tab.to_json(active)
    }

    pub fn tabs_json(&self) -> serde_json::Value {
        let active = self.active.borrow().clone();
        let tabs: Vec<serde_json::Value> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| t.to_json(active.as_deref() == Some(t.id.as_str())))
            .collect();
        serde_json::json!({"type": "tabs", "tabs": tabs, "active": active})
    }

    pub fn send_tabs(&self) {
        self.ui_send(&self.tabs_json());
    }

    pub fn send_nav(&self, tab: &Tab) {
        self.ui_send(&serde_json::json!({
            "type": "nav",
            "tab": tab.id,
            "url": tab.url,
            "display": pretty_url(&tab.url),
            "title": if tab.title.is_empty() { tab.url.clone() } else { tab.title.clone() },
            "loading": tab.loading,
            "canBack": tab.can_back,
            "canForward": tab.can_forward,
            "favicon": tab.favicon,
            "error": tab.error,
        }));
    }

    pub fn send_state(&self) {
        let settings = {
            let s = self.store.borrow();
            serde_json::to_value(&s.settings).unwrap_or_default()
        };
        let active = self.active.borrow().clone();
        let tabs: Vec<serde_json::Value> = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .map(|t| t.to_json(active.as_deref() == Some(t.id.as_str())))
                .collect()
        };
        let bookmarks: Vec<serde_json::Value> = {
            let st = self.store.borrow();
            st.bookmarks
                .iter()
                .map(|b| serde_json::json!({"id": b.id, "title": b.title, "url": b.url}))
                .collect()
        };
        self.ui_send(&serde_json::json!({
            "type": "state",
            "settings": settings,
            "tabs": tabs,
            "active": active,
            "maximized": self.is_maximized(),
            "bookmarks": bookmarks,
            "adblocked": self.adblocked.get(),
            "scale": self.scale.get(),
            "version": env!("CARGO_PKG_VERSION"),
            "bookmarked": self
                .active_tab()
                .map(|t| self.store.borrow().is_bookmarked(&t.url))
                .unwrap_or(false),
        }));
        if let Some(tab) = self.active_tab() {
            self.send_nav(&tab);
        }
    }

    pub fn is_maximized(&self) -> bool {
        unsafe { IsZoomed(self.hwnd).as_bool() }
    }

    fn attach_tab_events(&self, tab_id: &str, view: &WebViewHost) -> Result<()> {
        let id = tab_id.to_string();
        let mut token: i64 = 0;

        // Navigation completed: refresh state and record history.
        let h_id = id.clone();
        let handler = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
            if let Some(app) = app() {
                let mut ok = BOOL(0);
                let mut code = 0i32;
                let ok = args
                    .as_ref()
                    .map(|a| unsafe { a.IsSuccess(&mut ok) }.is_ok() && ok.as_bool())
                    .unwrap_or(false);
                if let Some(a) = args.as_ref() {
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    if unsafe { a.WebErrorStatus(&mut status) }.is_ok() {
                        code = status.0;
                    }
                }
                app.on_navigation_completed(&h_id, ok, code);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_NavigationCompleted(&handler, &mut token)?;
        }

        // Audio: remember when a page is making sound so Memory Saver never
        // sleeps it. Same guard Gunwale uses (playing_audio/loading).
        let h_id = id.clone();
        let handler = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _| {
            if let (Some(app), Some(s)) = (app(), sender) {
                if let Ok(s8) = s.cast::<ICoreWebView2_8>() {
                    let mut playing = BOOL(0);
                    if unsafe { s8.IsDocumentPlayingAudio(&mut playing) }.is_ok() {
                        let playing = playing.as_bool();
                        app.update_tab(&h_id, |t| t.audible = playing);
                        app.send_tabs();
                    }
                }
            }
            Ok(())
        }));
        if let Ok(v8) = view.core.cast::<ICoreWebView2_8>() {
            unsafe {
                let _ = v8.add_IsDocumentPlayingAudioChanged(&handler, &mut token);
            }
        }

        // Context menu: replace WebView2's default menu with the browser's own.
        let h_id = id.clone();
        let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
            if let (Some(app), Some(args)) = (app(), args) {
                app.on_context_menu(&h_id, &args);
            }
            Ok(())
        }));
        if let Ok(v11) = view.core.cast::<ICoreWebView2_11>() {
            unsafe {
                let _ = v11.add_ContextMenuRequested(&handler, &mut token);
            }
        }

        // Source changed (SPA navigation, redirects).
        let h_id = id.clone();
        let handler = SourceChangedEventHandler::create(Box::new(move |_, _| {
            if let Some(app) = app() {
                app.on_source_changed(&h_id);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_SourceChanged(&handler, &mut token)?;
        }

        // Title changes.
        let h_id = id.clone();
        let handler = DocumentTitleChangedEventHandler::create(Box::new(move |_, _| {
            if let Some(app) = app() {
                app.on_title_changed(&h_id);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_DocumentTitleChanged(&handler, &mut token)?;
        }

        // Favicon changes (the event lives on ICoreWebView2_15).
        if let Ok(v15) = view.core.cast::<ICoreWebView2_15>() {
            let h_id = id.clone();
            let handler = FaviconChangedEventHandler::create(Box::new(move |_, _| {
                if let Some(app) = app() {
                    app.on_favicon_changed(&h_id);
                }
                Ok(())
            }));
            unsafe {
                let _ = v15.add_FaviconChanged(&handler, &mut token);
            }
        }

        // Messages from pages / content scripts.
        let h_id = id.clone();
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
            if let (Some(app), Some(args)) = (app(), args) {
                crate::bridge::on_tab_message(&app, &h_id, &args);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_WebMessageReceived(&handler, &mut token)?;
        }

        // window.open / target=_blank.
        let handler = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
            if let (Some(app), Some(args)) = (app(), args) {
                let mut uri = PWSTR::null();
                let uri_str = if unsafe { args.Uri(&mut uri) }.is_ok() {
                    take_pwstr(uri)
                } else {
                    String::new()
                };
                let _ = unsafe { args.SetHandled(true) };
                // Creating a webview inside a WebView2 callback can deadlock;
                // run it from our own posted message instead.
                app.defer(move |a| a.new_tab(Some(&uri_str), false));
            }
            Ok(())
        }));
        unsafe {
            view.core.add_NewWindowRequested(&handler, &mut token)?;
        }

        // Resource interception: ad blocking + Do Not Track header.
        unsafe {
            view.core.AddWebResourceRequestedFilter(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        }
        let h_id = id.clone();
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            if let (Some(app), Some(args)) = (app(), args) {
                app.on_web_resource_requested(&h_id, &args);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_WebResourceRequested(&handler, &mut token)?;
        }

        // Permission requests: deny by default (no silent camera/mic/location).
        let handler = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
            }
            Ok(())
        }));
        unsafe {
            view.core.add_PermissionRequested(&handler, &mut token)?;
        }

        // Downloads.
        if let Ok(v4) = view.core.cast::<ICoreWebView2_4>() {
            let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
                if let (Some(app), Some(args)) = (app(), args) {
                    app.on_download_starting(&args);
                }
                Ok(())
            }));
            unsafe {
                let _ = v4.add_DownloadStarting(&handler, &mut token);
            }
        }

        // HTML5 fullscreen (video players).
        let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |_, _| {
            if let Some(app) = app() {
                let full = app
                    .active_tab()
                    .and_then(|t| t.view)
                    .map(|v| unsafe {
                        let mut full = BOOL(0);
                        v.core
                            .ContainsFullScreenElement(&mut full)
                            .is_ok()
                            && full.as_bool()
                    })
                    .unwrap_or(false);
                app.fullscreen.set(full);
                app.layout();
            }
            Ok(())
        }));
        unsafe {
            view.core.add_ContainsFullScreenElementChanged(&handler, &mut token)?;
        }

        // Renderer crash: show a friendly error instead of a blank page.
        let h_id = id.clone();
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            if let (Some(app), Some(args)) = (app(), args) {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
                let _ = unsafe { args.ProcessFailedKind(&mut kind) };
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                    app.update_tab(&h_id, |t| {
                        t.error = true;
                        t.loading = false;
                    });
                    if let Some(tab) = app.tab_by_id(&h_id) {
                        app.send_nav(&tab);
                    }
                }
            }
            Ok(())
        }));
        unsafe {
            view.core.add_ProcessFailed(&handler, &mut token)?;
        }

        // window.close() from a page closes the tab (deferred: we are inside
        // this webview's own event callback).
        let h_id = id.clone();
        let handler = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
            if let Some(app) = app() {
                let id2 = h_id.clone();
                app.defer(move |a| a.close_tab(&id2));
            }
            Ok(())
        }));
        unsafe {
            view.core.add_WindowCloseRequested(&handler, &mut token)?;
        }

        // Back/forward availability.
        let h_id = id.clone();
        let handler = HistoryChangedEventHandler::create(Box::new(move |_, _| {
            if let Some(app) = app() {
                app.on_history_changed(&h_id);
            }
            Ok(())
        }));
        unsafe {
            view.core.add_HistoryChanged(&handler, &mut token)?;
        }

        // Keyboard shortcuts inside page content.
        let h_id = id.clone();
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            if let (Some(app), Some(args)) = (app(), args) {
                app.on_accelerator(&h_id, &args);
            }
            Ok(())
        }));
        unsafe {
            let _ = view.controller.add_AcceleratorKeyPressed(&handler, &mut token);
        }
        Ok(())
    }

    fn on_navigation_completed(&self, tab_id: &str, ok: bool, code: i32) {
        let (url, title) = {
            let Some(tab) = self.tab_by_id(tab_id) else { return };
            let url = tab.view.as_ref().map(|v| v.url()).unwrap_or_default();
            let title = tab.view.as_ref().map(|v| v.title()).unwrap_or_default();
            (url, title)
        };
        let private = self.tab_by_id(tab_id).map(|t| t.private).unwrap_or(false);
        let internal = url.starts_with(crate::bridge::INTERNAL_ORIGIN);
        let error_page = internal && url.contains("/error.html");
        let external_failure = !ok && !internal && (url.starts_with("http://") || url.starts_with("https://"));
        self.update_tab(tab_id, |t| {
            t.loading = false;
            t.error = !ok || error_page;
            if ok && !error_page {
                t.error_url = None;
                t.skip_failed_back = false;
            }
            if error_page {
                // Keep the omnibox on the address that failed, not the page
                // that explains it.
                if let Some(failed) = t.error_url.clone() {
                    t.url = failed;
                }
            } else if !url.is_empty() {
                t.url = url.clone();
            }
            if !title.is_empty() && !error_page {
                t.title = title.clone();
            }
            if let Some(v) = &t.view {
                t.can_back = v.can_go_back();
                t.can_forward = v.can_go_forward();
            }
        });
        if external_failure {
            // Back from the error page: skip the failed address instead of
            // showing the error page for it all over again.
            let skip = self.tab_by_id(tab_id).map(|t| t.skip_failed_back).unwrap_or(false);
            if skip {
                self.update_tab(tab_id, |t| {
                    t.skip_failed_back = false;
                    t.error_url = None;
                });
                if let Some(tab) = self.tab_by_id(tab_id) {
                    if let Some(v) = &tab.view {
                        let _ = v.back();
                    }
                }
                return;
            }
            // Replace the engine's built-in error page with our own: it keeps
            // the failed address, explains it in plain language and can run
            // real network diagnostics on demand.
            self.update_tab(tab_id, |t| t.error_url = Some(url.clone()));
            let target = format!(
                "{}/error.html?u={}&c={code}",
                crate::bridge::INTERNAL_ORIGIN,
                util::url_encode(&url)
            );
            if let Some(tab) = self.tab_by_id(tab_id) {
                if let Some(v) = &tab.view {
                    let _ = v.navigate(&target);
                }
            }
            return;
        }
        if ok && !private && !internal {
            let mut store = self.store.borrow_mut();
            store.add_history(&url, &title);
            let _ = store.save_history();
        }
        if ok {
            let origin = util::origin_of(&url);
            let (zoom, login) = {
                let s = self.store.borrow();
                let z = s.site_zoom.get(&origin).copied().unwrap_or(s.settings.default_zoom);
                let login = if s.settings.password_manager {
                    s.logins
                        .iter()
                        .filter(|l| l.origin == origin)
                        .max_by_key(|l| l.updated)
                        .and_then(|l| crate::crypto::unseal(&l.secret).ok().map(|pw| (l.username.clone(), pw)))
                } else {
                    None
                };
                (z, login)
            };
            if let Some(tab) = self.tab_by_id(tab_id) {
                if let Some(v) = &tab.view {
                    v.set_zoom(zoom);
                    if !private {
                        if let Some((username, password)) = login {
                            let _ = v.execute(&util::autofill_script(&username, &password));
                        }
                        for code in self.userscripts_for(&tab.url) {
                            let _ = v.execute(&code);
                        }
                    }
                }
            }
        }
        if let Some(tab) = self.tab_by_id(tab_id) {
            self.send_nav(&tab);
        }
        self.send_tabs();
        self.maybe_update_bookmark_flag();
    }

    /// Enabled user scripts whose @match patterns cover the URL (the
    /// extension shim - WebView2 cannot load real Chrome extensions).
    fn userscripts_for(&self, url: &str) -> Vec<String> {
        let store = self.store.borrow();
        store
            .extensions
            .iter()
            .filter(|e| e.enabled && e.source == "userscript")
            .filter(|e| {
                let pats: Vec<String> = e
                    .manifest
                    .get("matches")
                    .and_then(|m| m.as_array())
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                pats.is_empty() || pats.iter().any(|p| util::match_pattern(url, p))
            })
            .filter_map(|e| std::fs::read_to_string(&e.path).ok())
            .collect()
    }

    fn maybe_update_bookmark_flag(&self) {
        if let Some(tab) = self.active_tab() {
            let marked = self.store.borrow().is_bookmarked(&tab.url);
            self.ui_send(&serde_json::json!({"type": "bookmark-state", "bookmarked": marked}));
        }
    }

    fn on_context_menu(&self, tab_id: &str, args: &ICoreWebView2ContextMenuRequestedEventArgs) {
        if std::env::var_os("NEKO_DEBUG").is_some() {
            eprintln!("ctx-menu: fired tab={tab_id}");
        }
        let mut link_uri = PWSTR::null();
        let mut has = BOOL(0);
        let link = match unsafe { args.ContextMenuTarget() } {
            Ok(target)
                if unsafe { target.HasLinkUri(&mut has) }.is_ok()
                    && has.as_bool()
                    && unsafe { target.LinkUri(&mut link_uri) }.is_ok() =>
            {
                take_pwstr(link_uri)
            }
            _ => String::new(),
        };
        let has_link = !link.trim().is_empty();
        let mut items: Vec<(&str, u32)> = vec![("Kembali", 1), ("Maju", 2), ("Muat ulang", 3)];
        if has_link {
            items.push(("Buka tautan di tab baru", 4));
            items.push(("Salin alamat tautan", 5));
        }
        items.push(("Lihat sumber halaman", 6));
        items.push(("Cetak", 7));
        items.push(("Periksa elemen", 8));
        match win::context_menu(self.hwnd, &items) {
            1 => {
                if let Some(v) = self.tab_by_id(tab_id).and_then(|t| t.view) {
                    let _ = v.back();
                }
            }
            2 => {
                if let Some(v) = self.tab_by_id(tab_id).and_then(|t| t.view) {
                    let _ = v.forward();
                }
            }
            3 => {
                if let Some(v) = self.tab_by_id(tab_id).and_then(|t| t.view) {
                    let _ = v.reload();
                }
            }
            4 => {
                let _ = self.open_tab(&link, false, true);
            }
            5 => self.ui_send(&serde_json::json!({"type": "copy", "text": link})),
            6 => {
                if let Some(tab) = self.tab_by_id(tab_id) {
                    self.navigate_tab(tab_id, &format!("view-source:{}", tab.url));
                }
            }
            7 => self.print_tab(tab_id),
            8 => {
                if let Some(v) = self.tab_by_id(tab_id).and_then(|t| t.view) {
                    unsafe {
                        let _ = v.core.OpenDevToolsWindow();
                    }
                }
            }
            _ => {}
        }
    }

    /// Open the browser print dialog for one tab.
    pub fn print_tab(&self, tab_id: &str) {
        if let Some(view) = self.tab_by_id(tab_id).and_then(|t| t.view) {
            if let Ok(v16) = view.core.cast::<ICoreWebView2_16>() {
                unsafe {
                    let _ = v16.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER);
                }
            }
        }
    }

    fn on_source_changed(&self, tab_id: &str) {
        let url = self
            .tab_by_id(tab_id)
            .and_then(|t| t.view)
            .map(|v| v.url())
            .unwrap_or_default();
        if url.is_empty() {
            return;
        }
        self.update_tab(tab_id, |t| {
            t.url = url;
            t.loading = true;
        });
        if let Some(tab) = self.tab_by_id(tab_id) {
            self.send_nav(&tab);
        }
        self.send_tabs();
    }

    fn on_title_changed(&self, tab_id: &str) {
        let title = self
            .tab_by_id(tab_id)
            .and_then(|t| t.view)
            .map(|v| v.title())
            .unwrap_or_default();
        if title.is_empty() {
            return;
        }
        self.update_tab(tab_id, |t| t.title = title);
        if let Some(tab) = self.tab_by_id(tab_id) {
            self.send_nav(&tab);
        }
        self.send_tabs();
    }

    fn on_favicon_changed(&self, tab_id: &str) {
        let uri = self
            .tab_by_id(tab_id)
            .and_then(|t| t.view)
            .map(|v| unsafe {
                let mut p = PWSTR::null();
                let ok = v
                    .core
                    .cast::<ICoreWebView2_15>()
                    .map(|v15| v15.FaviconUri(&mut p).is_ok())
                    .unwrap_or(false);
                if ok { take_pwstr(p) } else { String::new() }
            })
            .unwrap_or_default();
        self.update_tab(tab_id, |t| t.favicon = uri);
        if let Some(tab) = self.tab_by_id(tab_id) {
            self.send_nav(&tab);
        }
        self.send_tabs();
    }

    fn on_history_changed(&self, tab_id: &str) {
        let (back, forward) = self
            .tab_by_id(tab_id)
            .and_then(|t| t.view)
            .map(|v| (v.can_go_back(), v.can_go_forward()))
            .unwrap_or((false, false));
        self.update_tab(tab_id, |t| {
            t.can_back = back;
            t.can_forward = forward;
        });
        if let Some(tab) = self.tab_by_id(tab_id) {
            self.send_nav(&tab);
        }
        self.send_tabs();
    }

    fn on_web_resource_requested(&self, tab_id: &str, args: &ICoreWebView2WebResourceRequestedEventArgs) {
        let request = unsafe { args.Request() }.ok();
        let Some(request) = request else { return };
        let mut uri = PWSTR::null();
        let uri_str = if unsafe { request.Uri(&mut uri) }.is_ok() {
            take_pwstr(uri)
        } else {
            String::new()
        };
        let blocked = {
            let s = self.store.borrow();
            s.settings.adblock && self.blocklist.blocked(&uri_str)
        };
        if blocked {
            let response = unsafe {
                self.env.CreateWebResourceResponse(
                    None,
                    403,
                    &HSTRING::from("Forbidden"),
                    &HSTRING::from("Access-Control-Allow-Origin: *"),
                )
            };
            if let Ok(response) = response {
                let _ = unsafe { args.SetResponse(&response) };
            }
            let n = self.adblocked.get() + 1;
            self.adblocked.set(n);
            if n % 10 == 1 {
                self.ui_send(&serde_json::json!({"type": "adblock", "count": n}));
            }
            return;
        }
        if self.store.borrow().settings.do_not_track {
            if let Ok(headers) = unsafe { request.Headers() } {
                let _ = unsafe { headers.SetHeader(&HSTRING::from("DNT"), &HSTRING::from("1")) };
            }
        }
    }

    fn on_download_starting(&self, args: &ICoreWebView2DownloadStartingEventArgs) {
        let Ok(op) = (unsafe { args.DownloadOperation() }) else { return };
        let mut path = PWSTR::null();
        let orig = if unsafe { op.ResultFilePath(&mut path) }.is_ok() {
            take_pwstr(path)
        } else {
            String::new()
        };
        let filename = Path::new(&orig)
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| "download.bin".into());
        let dir = {
            let s = self.store.borrow();
            if s.settings.download_dir.is_empty() {
                store::downloads_dir()
            } else {
                PathBuf::from(&s.settings.download_dir)
            }
        };
        let _ = std::fs::create_dir_all(&dir);
        let target = unique_path(&dir.join(sanitize_filename(&filename)));
        let _ = unsafe { args.SetResultFilePath(&HSTRING::from(target.to_string_lossy().to_string())) };

        let mut uri = PWSTR::null();
        let uri_str = if unsafe { op.Uri(&mut uri) }.is_ok() {
            take_pwstr(uri)
        } else {
            String::new()
        };
        let id = util::new_id();
        {
            let mut s = self.store.borrow_mut();
            s.downloads.push(store::Download {
                id: id.clone(),
                url: uri_str,
                path: target.to_string_lossy().to_string(),
                filename: target
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default(),
                total: 0,
                received: 0,
                state: "running".into(),
                ts: util::now_ms(),
            });
            let _ = s.save_downloads();
        }
        let h_id = id.clone();
        let handler = StateChangedEventHandler::create(Box::new(move |op, _| {
            if let Some(app) = app() {
                let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                let mut received = 0i64;
                let mut total = 0i64;
                if let Some(o) = op.as_ref() {
                    let _ = unsafe { o.State(&mut state) };
                    let _ = unsafe { o.BytesReceived(&mut received) };
                    let _ = unsafe { o.TotalBytesToReceive(&mut total) };
                }
                let received = received.max(0) as u64;
                let total = total.max(0) as u64;
                let cancelled = {
                    let s = app.store.borrow();
                    s.downloads.iter().find(|d| d.id == h_id).map(|d| d.state == "cancelled").unwrap_or(false)
                };
                let paused = {
                    let s = app.store.borrow();
                    s.downloads.iter().find(|d| d.id == h_id).map(|d| d.state == "paused").unwrap_or(false)
                };
                let label = match state {
                    COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED => "done",
                    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED if paused => "paused",
                    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED if cancelled => "cancelled",
                    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED => "failed",
                    _ => "running",
                };
                {
                    let mut s = app.store.borrow_mut();
                    if let Some(d) = s.downloads.iter_mut().find(|d| d.id == h_id) {
                        d.state = label.into();
                        d.received = received;
                        d.total = total;
                    }
                    let _ = s.save_downloads();
                }
                if label != "running" && label != "paused" {
                    app.downloads_active.borrow_mut().retain(|(d, _)| d != &h_id);
                    app.ui_send(&serde_json::json!({
                        "type": "toast",
                        "text": match label {
                            "done" => "Unduhan selesai",
                            "cancelled" => "Unduhan dibatalkan",
                            _ => "Unduhan gagal",
                        },
                    }));
                }
                app.send_downloads();
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        unsafe {
            let _ = op.add_StateChanged(&handler, &mut token);
        }
        self.downloads_active.borrow_mut().push((id.clone(), op));
        self.send_downloads();
    }

    /// Hitung mundur tab Meteor; saat habis, jendela menutup diri.
    pub fn meteor_tick(&self) {
        let deadline = self.meteor_deadline.get();
        if deadline == 0 {
            return;
        }
        let now = util::now_ms();
        if now >= deadline {
            self.meteor_deadline.set(0);
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let left = (deadline - now) / 1000;
        let text = HSTRING::from(format!("NekoBrowse Meteor - {:02}:{:02}", left / 60, left % 60));
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &text);
        }
    }

    /// Jeda, lanjutkan atau batalkan unduhan aktif berdasarkan id.
    pub fn download_action(&self, id: &str, action: &str) {
        let op = self
            .downloads_active
            .borrow()
            .iter()
            .find(|(d, _)| d == id)
            .map(|(_, o)| o.clone());
        if let Some(op) = op {
            unsafe {
                let _ = match action {
                    "pause" => op.Pause(),
                    "resume" => op.Resume(),
                    "cancel" => op.Cancel(),
                    _ => Ok(()),
                };
            }
        }
        {
            let mut s = self.store.borrow_mut();
            let state = match action {
                "pause" => "paused",
                "resume" => "running",
                "cancel" => "cancelled",
                _ => return,
            };
            if let Some(d) = s.downloads.iter_mut().find(|d| d.id == id) {
                d.state = state.into();
            }
            let _ = s.save_downloads();
        }
        self.send_downloads();
    }

    pub fn send_downloads(&self) {
        let items: Vec<serde_json::Value> = {
            let s = self.store.borrow();
            s.downloads
                .iter()
                .rev()
                .take(100)
                .map(|d| {
                    serde_json::json!({
                        "id": d.id, "url": d.url, "path": d.path, "filename": d.filename,
                        "total": d.total, "received": d.received, "state": d.state, "ts": d.ts,
                    })
                })
                .collect()
        };
        self.ui_send(&serde_json::json!({"type": "downloads", "items": items}));
    }

    fn on_accelerator(&self, _tab_id: &str, args: &ICoreWebView2AcceleratorKeyPressedEventArgs) {
        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
        let _ = unsafe { args.KeyEventKind(&mut kind) };
        if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
            && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
        {
            return;
        }
        let mut vk = 0u32;
        let _ = unsafe { args.VirtualKey(&mut vk) };
        let vk = vk as i32;
        let (ctrl, shift, alt) = key_modifiers();
        let handled = self.handle_shortcut(vk, ctrl, shift, alt);
        if handled {
            let _ = unsafe { args.SetHandled(true) };
        }
    }

    fn handle_shortcut(&self, vk: i32, ctrl: bool, shift: bool, alt: bool) -> bool {
        const VK_T: i32 = 0x54;
        const VK_W: i32 = 0x57;
        const VK_L: i32 = 0x4C;
        const VK_F: i32 = 0x46;
        const VK_R: i32 = 0x52;
        const VK_N: i32 = 0x4E;
        const VK_TAB: i32 = 0x09;
        const VK_F5: i32 = 0x74;
        const VK_LEFT: i32 = 0x25;
        const VK_RIGHT: i32 = 0x27;
        const VK_PLUS: i32 = 0xBB;
        const VK_MINUS: i32 = 0xBD;
        const VK_0: i32 = 0x30;
        const VK_F12: i32 = 0x7B;
        if ctrl && !shift && !alt && vk == VK_T {
            self.new_tab(None, false);
            return true;
        }
        if ctrl && shift && !alt && vk == VK_T {
            if let Some(closed) = self.closed_tabs.borrow_mut().pop() {
                let _ = self.open_tab(&closed.url, false, true);
            }
            return true;
        }
        if ctrl && shift && !alt && vk == VK_N {
            self.new_tab(None, true);
            return true;
        }
        if ctrl && !alt && vk == VK_W {
            if let Some(tab) = self.active_tab() {
                self.close_tab(&tab.id);
            }
            return true;
        }
        if ctrl && vk == VK_TAB {
            self.cycle_tab(if shift { -1 } else { 1 });
            return true;
        }
        if ctrl && !alt && vk == VK_L {
            self.focus_omnibox();
            return true;
        }
        if ctrl && !alt && vk == VK_F {
            self.open_find();
            return true;
        }
        if ctrl && !alt && (vk == VK_R || vk == VK_F5) {
            if let Some(tab) = self.active_tab() {
                if let Some(v) = &tab.view {
                    let _ = v.reload();
                }
            }
            return true;
        }
        if alt && vk == VK_LEFT {
            if let Some(tab) = self.active_tab() {
                if let Some(v) = &tab.view {
                    let _ = v.back();
                }
            }
            return true;
        }
        if alt && vk == VK_RIGHT {
            if let Some(tab) = self.active_tab() {
                if let Some(v) = &tab.view {
                    let _ = v.forward();
                }
            }
            return true;
        }
        if ctrl && (vk == VK_PLUS || vk == 0x6B) {
            self.zoom_step(0.1);
            return true;
        }
        if ctrl && (vk == VK_MINUS || vk == 0x6D) {
            self.zoom_step(-0.1);
            return true;
        }
        if ctrl && vk == VK_0 {
            if let Some(tab) = self.active_tab() {
                if let Some(v) = &tab.view {
                    v.set_zoom(1.0);
                }
            }
            return true;
        }
        if vk == VK_F12 && cfg!(debug_assertions) {
            if let Some(tab) = self.active_tab() {
                if let Some(v) = &tab.view {
                    unsafe {
                        let _ = v.core.OpenDevToolsWindow();
                    }
                }
            }
            return true;
        }
        false
    }

    pub fn cycle_tab(&self, delta: i32) {
        let tabs = self.tabs.borrow();
        if tabs.is_empty() {
            return;
        }
        let active = self.active.borrow().clone();
        let idx = tabs.iter().position(|t| Some(&t.id) == active.as_ref()).unwrap_or(0) as i32;
        let n = tabs.len() as i32;
        let next = ((idx + delta) % n + n) % n;
        let id = tabs[next as usize].id.clone();
        drop(tabs);
        self.activate_tab(&id);
    }

    pub fn focus_omnibox(&self) {
        if let Some(ui) = self.ui.borrow().as_ref() {
            ui.focus();
            self.ui_send(&serde_json::json!({"type": "focus-omnibox"}));
        }
    }

    pub fn open_find(&self) {
        self.overlay.set(true);
        self.layout();
        if let Some(ui) = self.ui.borrow().as_ref() {
            ui.focus();
            self.ui_send(&serde_json::json!({"type": "find-open"}));
        }
    }

    pub fn zoom_step(&self, delta: f64) {
        if let Some(tab) = self.active_tab() {
            if let Some(v) = &tab.view {
                let z = (v.zoom() + delta).clamp(0.25, 5.0);
                v.set_zoom(z);
                let origin = util::origin_of(&tab.url);
                if !origin.is_empty() {
                    let mut s = self.store.borrow_mut();
                    s.site_zoom.insert(origin, z);
                    let _ = s.save_zoom();
                }
                self.ui_send(&serde_json::json!({"type": "zoom", "value": z}));
            }
        }
    }

    pub fn set_overlay(&self, open: bool) {
        self.overlay.set(open);
        self.layout();
        if !open {
            if let Some(tab) = self.active_tab() {
                if let Some(v) = &tab.view {
                    v.focus();
                }
            }
        }
    }

    /// Check sleeping tabs; called from the 1-minute timer.
    fn tick(&self) {
        let minutes = self.store.borrow().settings.sleep_minutes as u64;
        if minutes == 0 {
            return;
        }
        let now = util::now_ms();
        let active = self.active.borrow().clone();
        let to_sleep = {
            let tabs = self.tabs.borrow();
            let entries: Vec<(String, u64, bool, bool, bool, bool)> = tabs
                .iter()
                .map(|t| {
                    (
                        t.id.clone(),
                        t.last_used.get(),
                        t.view.is_some(),
                        t.private,
                        t.suspended,
                        t.audible || t.loading,
                    )
                })
                .collect();
            util::sleep_candidates(&entries, active.as_deref(), now, minutes)
        };
        for id in to_sleep {
            self.sleep_tab(&id);
        }
    }

    /// Suspend one tab, keeping its page state. Falls back to closing the
    /// webview when WebView2 refuses to suspend it.
    pub fn sleep_tab(&self, id: &str) {
        let view = {
            let tabs = self.tabs.borrow();
            tabs.iter().find(|t| t.id == id).and_then(|t| t.view.clone())
        };
        let Some(v) = view else { return };
        let _ = v.set_visible(false);
        if v.suspend().is_ok() {
            self.update_tab(id, |t| t.suspended = true);
            crate::win::trim_working_set();
        } else {
            let closed = {
                let mut tabs = self.tabs.borrow_mut();
                tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.view.take())
            };
            if let Some(v) = closed {
                v.close();
            }
            self.update_tab(id, |t| t.suspended = false);
        }
        self.send_tabs();
    }

    /// Manually sleep every background tab that is not private.
    pub fn sleep_other_tabs(&self) {
        let active = self.active.borrow().clone();
        let ids: Vec<String> = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .filter(|t| {
                    Some(&t.id) != active.as_ref()
                        && !t.private
                        && t.view.is_some()
                        && !t.suspended
                        && !t.audible
                        && !t.loading
                })
                .map(|t| t.id.clone())
                .collect()
        };
        for id in ids {
            self.sleep_tab(&id);
        }
    }

    pub fn wake_tab(&self, id: &str) {
        let needs = {
            let tabs = self.tabs.borrow();
            tabs.iter().find(|t| t.id == id).map(|t| t.view.is_none()).unwrap_or(false)
        };
        if !needs {
            return;
        }
        let url = self.tab_by_id(id).map(|t| t.url.clone()).unwrap_or_default();
        let rect = self.content_rect();
        if let Ok(view) = WebViewHost::create(&self.env, self.hwnd, rect, false) {
            let _ = view.init_settings(false);
            let _ = view.map_host("neko.local", &self.ui_dir.join("internal"));
            let _ = self.attach_tab_events(id, &view);
            self.update_tab(id, |t| t.view = Some(view.clone()));
            let target = internal_url(&self.ui_dir, &url).unwrap_or(url);
            if let Err(e) = view.navigate(&target) {
                eprintln!("[neko] wake navigate failed: {e} ({target})");
            }
            self.layout();
            if self.active.borrow().as_deref() == Some(id) {
                let _ = view.set_visible(true);
                view.focus();
            }
            self.send_tabs();
        }
    }

    // ----- window plumbing -------------------------------------------------

    /// Queue work that must not run inside a WebView2 event callback, then wake
    /// the message loop so it runs right after the current event returns.
    pub fn defer<F: FnOnce(&App) + 'static>(&self, job: F) {
        self.deferred.borrow_mut().push(Box::new(job));
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), self.job_msg, WPARAM(0), LPARAM(0));
        }
    }

    pub fn handle_message(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if msg == self.job_msg {
            let pending = std::mem::take(&mut *self.deferred.borrow_mut());
            for job in pending {
                job(self);
            }
            return Some(LRESULT(0));
        }
        match msg {
            WM_NCCALCSIZE => {
                if wparam.0 == 0 {
                    return None;
                }
                if !self.is_maximized() {
                    // Keep the standard invisible sizing frame: native edge
                    // resizing and snapping while the client area stays ours.
                    return None;
                }
                // Maximized: the window is inflated past the screen by the
                // resize frame; give that space back so content is not clipped.
                let dpi = win::dpi_of(self.hwnd);
                let fx = unsafe { GetSystemMetricsForDpi(SM_CXFRAME, dpi) }
                    + unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
                let fy = unsafe { GetSystemMetricsForDpi(SM_CYFRAME, dpi) }
                    + unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
                let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                unsafe {
                    let rc = &mut (*params).rgrc[0];
                    rc.left += fx;
                    rc.top += fy;
                    rc.right -= fx;
                    rc.bottom -= fy;
                }
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => {
                // Let Windows fill every default (max size/position for this
                // monitor, work area, ...) and only clamp the minimum size.
                unsafe {
                    let _ = DefWindowProcW(self.hwnd, msg, wparam, lparam);
                }
                let mmi = lparam.0 as *mut MINMAXINFO;
                let scale = self.scale.get().max(1.0);
                unsafe {
                    (*mmi).ptMinTrackSize = POINT {
                        x: (640.0 * scale) as i32,
                        y: (420.0 * scale) as i32,
                    };
                }
                Some(LRESULT(0))
            }
            WM_SIZE => {
                self.layout();
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                self.scale.set(win::scale(self.hwnd));
                let suggested = lparam.0 as *const RECT;
                if !suggested.is_null() {
                    let r = unsafe { *suggested };
                    unsafe {
                        let _ = SetWindowPos(
                            self.hwnd,
                            None,
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                }
                self.layout();
                Some(LRESULT(0))
            }
            WM_APP_DIAG => {
                let results: Vec<(String, serde_json::Value)> = {
                    let mut guard = self.diag_results.lock().unwrap();
                    std::mem::take(&mut *guard)
                };
                for (tab_id, payload) in results {
                    if let Some(tab) = self.tab_by_id(&tab_id) {
                        if let Some(v) = &tab.view {
                            let _ = v.post_json(&payload.to_string());
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_APP_UPDATE => {
                let results: Vec<serde_json::Value> = {
                    let mut guard = self.update_results.lock().unwrap();
                    std::mem::take(&mut *guard)
                };
                for payload in results {
                    if let Some(msg) = payload.get("message").and_then(|m| m.as_str()) {
                        self.toast(msg);
                    }
                    self.ui_send(&payload);
                    // Halaman internal (mis. Setelan) yang sedang aktif juga menerima statusnya.
                    if let Some(tab) = self.active_tab() {
                        if let Some(v) = &tab.view {
                            let _ = v.post_json(&payload.to_string());
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                if wparam.0 == 1 {
                    self.tick();
                } else if wparam.0 == 2 {
                    self.meteor_tick();
                }
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                self.save_state();
                // Jendela privat/Meteor memakai folder data sementara: hapus
                // setelah proses keluar, karena file WebView2 masih terkunci.
                if self.private_window.get() {
                    if let Some(dir) = std::env::var_os("NEKO_CACHE_DIR") {
                        cleanup_dir_later(Path::new(&dir));
                    }
                }
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), 1);
                    let _ = KillTimer(Some(self.hwnd), 2);
                }
                // Fall through to DefWindowProc so the window is destroyed.
                None
            }
            WM_DESTROY => {
                win::quit();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn save_state(&self) {
        // A private window must never clobber the main window's session.
        if self.private_window.get() {
            return;
        }
        let mut s = self.store.borrow_mut();
        let mut rect = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rect);
        }
        s.window = store::WindowState {
            x: rect.left,
            y: rect.top,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
            maximized: self.is_maximized(),
        };
        s.session = self
            .tabs
            .borrow()
            .iter()
            .filter(|t| !t.private)
            .map(|t| store::SessionTab {
                url: t.url.clone(),
                title: t.title.clone(),
                pinned: t.pinned,
            })
            .collect();
        let _ = s.save_window();
        let _ = s.save_session();
    }

    pub fn drag_window(&self) {
        unsafe {
            let _ = ReleaseCapture();
            SendMessageW(
                self.hwnd,
                WM_NCLBUTTONDOWN,
                Some(WPARAM(HT_CAPTION as usize)),
                Some(LPARAM(0)),
            );
        }
    }

    pub fn toggle_maximize(&self) {
        unsafe {
            if self.is_maximized() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
            }
        }
        self.layout();
        self.ui_send(&serde_json::json!({"type": "window", "maximized": self.is_maximized()}));
    }

    pub fn minimize(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
        }
    }

    /// Keep the window above others, or stop doing so. Ported from ZIVAR.
    pub fn toggle_topmost(&self) {
        self.set_topmost(None);
    }

    /// Pins or unpins the window; `None` flips the current state.
    pub fn set_topmost(&self, want: Option<bool>) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongW, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE,
            SWP_NOSIZE, WS_EX_TOPMOST,
        };
        let ex = unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) } as u32;
        let on = want.unwrap_or(ex & WS_EX_TOPMOST.0 == 0);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn request_close(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Entry point used by the window procedure in `win.rs`.
pub fn handle_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let _ = hwnd;
    app().and_then(|a| a.handle_message(msg, wparam, lparam))
}

fn key_modifiers() -> (bool, bool, bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    unsafe {
        (
            GetKeyState(VK_CONTROL.0 as i32) < 0,
            GetKeyState(VK_SHIFT.0 as i32) < 0,
            GetKeyState(VK_MENU.0 as i32) < 0,
        )
    }
}

pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = path.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let parent = path.parent().unwrap_or(Path::new("."));
    for i in 1..1000 {
        let name = if ext.is_empty() {
            format!("{stem} ({i})")
        } else {
            format!("{stem} ({i}).{ext}")
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ']).to_string();
    if trimmed.is_empty() { "download.bin".into() } else { trimmed.chars().take(180).collect() }
}
