//! Message bridge between the WebView2 hosts (chrome UI, internal pages,
//! content scripts) and the Rust application.
//!
//! Trust model: only the chrome UI origin may issue privileged commands.
//! Internal pages are limited to page-level data commands; arbitrary web
//! content may only send whitelisted `content:` messages.

use serde_json::{json, Value};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::take_pwstr;
use windows::core::{Interface, PWSTR};

use crate::app::{app, App};
use crate::store::{self, Bookmark};
use crate::util;

pub const UI_ORIGIN: &str = "https://app.local";
pub const INTERNAL_ORIGIN: &str = "https://neko.local";

fn read_message(args: &ICoreWebView2WebMessageReceivedEventArgs) -> Option<(String, String)> {
    let mut src = PWSTR::null();
    if unsafe { args.Source(&mut src) }.is_err() {
        return None;
    }
    let source = take_pwstr(src);
    let mut msg = PWSTR::null();
    if unsafe { args.TryGetWebMessageAsString(&mut msg) }.is_err() {
        return None;
    }
    let text = take_pwstr(msg);
    Some((source, text))
}

pub fn on_ui_message(args: &ICoreWebView2WebMessageReceivedEventArgs) {
    let Some((source, text)) = read_message(args) else { return };
    if util::origin_of(&source) != UI_ORIGIN {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
    if let Some(a) = app() {
        dispatch_ui(&a, &v);
    }
}

pub fn on_tab_message(app: &App, tab_id: &str, args: &ICoreWebView2WebMessageReceivedEventArgs) {
    let Some((source, text)) = read_message(args) else { return };
    let origin = util::origin_of(&source);
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
    let ty = v["type"].as_str().unwrap_or("");
    if origin == INTERNAL_ORIGIN {
        dispatch_internal(app, tab_id, &v);
    } else if ty.starts_with("content:") {
        dispatch_content(app, tab_id, &origin, &v);
    }
}

fn dispatch_ui(app: &App, v: &Value) {
    let ty = v["type"].as_str().unwrap_or("");
    match ty {
        "ui:ready" => app.send_state(),
        "inset" => {
            let value = v["value"].as_f64().unwrap_or(112.0);
            app.inset.set(value.round().max(0.0) as i32);
            app.layout();
        }
        "win:minimize" => app.minimize(),
        "win:maximize" => app.toggle_maximize(),
        "win:topmost" => app.set_topmost(v["on"].as_bool()),
        "win:close" => app.request_close(),
        "win:drag" => app.drag_window(),

        "tab:new" => {
            // Deferred: creating a webview inside a WebView2 callback deadlocks.
            let url = v["url"].as_str().map(str::to_string);
            let private = v["private"].as_bool().unwrap_or(false);
            app.defer(move |a| a.new_tab(url.as_deref(), private));
        }
        "tab:close" => {
            if let Some(id) = v["id"].as_str() {
                app.close_tab(id);
            }
        }
        "tab:activate" => {
            if let Some(id) = v["id"].as_str() {
                app.activate_tab(id);
            }
        }
        "tabs:sleep-others" => app.defer(|a| a.sleep_other_tabs()),
        "tab:move" => {
            if let Some(id) = v["id"].as_str() {
                let index = v["index"].as_u64().unwrap_or(0) as usize;
                let mut tabs = app.tabs.borrow_mut();
                if let Some(pos) = tabs.iter().position(|t| t.id == id) {
                    let tab = tabs.remove(pos);
                    let index = index.min(tabs.len());
                    tabs.insert(index, tab);
                }
                drop(tabs);
                app.send_tabs();
            }
        }
        "password:save" => {
            if let Some((origin, username, password)) = app.pending_password.borrow_mut().take() {
                let secret = crate::crypto::seal(&password).unwrap_or_default();
                let now = util::now_ms();
                let mut login = store::Login {
                    id: util::new_id(),
                    origin,
                    username,
                    secret,
                    created: now,
                    updated: now,
                };
                {
                    let mut data = app.store.borrow_mut();
                    // Updating an existing origin+username entry instead of
                    // piling duplicates.
                    if let Some(existing) = data
                        .logins
                        .iter_mut()
                        .find(|l| l.origin == login.origin && l.username == login.username)
                    {
                        login.id = existing.id.clone();
                        login.created = existing.created;
                        *existing = login;
                    } else {
                        data.logins.push(login);
                    }
                    let _ = data.save_logins();
                }
                app.toast("Sandi disimpan");
            }
        }
        "password:dismiss" => {
            app.pending_password.borrow_mut().take();
        }
        "passwords:import" => {
            let entries = util::parse_password_csv(v["csv"].as_str().unwrap_or(""));
            let now = util::now_ms();
            let mut saved = 0usize;
            {
                let mut s = app.store.borrow_mut();
                for e in entries {
                    let secret = crate::crypto::seal(&e.password).unwrap_or_default();
                    if let Some(existing) = s.logins.iter_mut().find(|l| l.origin == e.origin && l.username == e.username) {
                        existing.secret = secret;
                        existing.updated = now;
                    } else {
                        s.logins.push(store::Login {
                            id: util::new_id(),
                            origin: e.origin,
                            username: e.username,
                            secret,
                            created: now,
                            updated: now,
                        });
                    }
                    saved += 1;
                }
                let _ = s.save_logins();
            }
            app.toast(&format!("{saved} sandi diimpor"));
        }
        "userscripts:import" => {
            let code = v["code"].as_str().unwrap_or("");
            if code.trim().is_empty() {
                app.toast("Script kosong");
            } else {
                let (name, matches) = util::userscript_meta(code);
                let name = name
                    .or_else(|| v["name"].as_str().map(|s| s.trim_end_matches(".js").to_string()))
                    .unwrap_or_else(|| "User script".to_string());
                let id = util::new_id();
                let dir = app.data_dir.join("userscripts");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("{id}.js"));
                if std::fs::write(&path, code).is_ok() {
                    {
                        let mut s = app.store.borrow_mut();
                        s.extensions.push(store::ExtensionRec {
                            id,
                            name,
                            version: "1.0".into(),
                            enabled: true,
                            source: "userscript".into(),
                            path: path.to_string_lossy().to_string(),
                            manifest: json!({"matches": matches}),
                            created: util::now_ms(),
                        });
                        let _ = s.save_extensions();
                    }
                    app.toast("User script diimpor");
                    if let Some(id) = app.active.borrow().clone() {
                        send_page_data(app, &id);
                    }
                } else {
                    app.toast("Gagal menyimpan user script");
                }
            }
        }
        "userscripts:toggle" => {
            if let Some(id) = v["id"].as_str() {
                {
                    let mut s = app.store.borrow_mut();
                    if let Some(e) = s.extensions.iter_mut().find(|e| e.id == id) {
                        e.enabled = v["enabled"].as_bool().unwrap_or(false);
                    }
                    let _ = s.save_extensions();
                }
                if let Some(id) = app.active.borrow().clone() {
                        send_page_data(app, &id);
                    }
            }
        }
        "userscripts:remove" => {
            if let Some(id) = v["id"].as_str() {
                let path = {
                    let mut s = app.store.borrow_mut();
                    let path = s.extensions.iter().find(|e| e.id == id).map(|e| e.path.clone());
                    s.extensions.retain(|e| e.id != id);
                    let _ = s.save_extensions();
                    path
                };
                if let Some(path) = path {
                    let _ = std::fs::remove_file(path);
                }
                if let Some(id) = app.active.borrow().clone() {
                        send_page_data(app, &id);
                    }
            }
        }
        "tab:reopen" => {
            if let Some(closed) = app.closed_tabs.borrow_mut().pop() {
                app.defer(move |a| {
                    if let Err(e) = a.open_tab(&closed.url, false, true) {
                        a.toast(&format!("Gagal membuka tab: {e}"));
                    }
                });
            }
        }
        "tab:mute" => {
            if let Some(id) = v["id"].as_str() {
                let muted = v["muted"].as_bool().unwrap_or(false);
                app.update_tab(id, |t| t.muted = muted);
                if let Some(tab) = app.tab_by_id(id) {
                    if let Some(view) = &tab.view {
                        if let Ok(v6) = view.core.cast::<ICoreWebView2_8>() {
                            let _ = unsafe { v6.SetIsMuted(muted) };
                        }
                    }
                }
            }
        }

        "nav:go" => app.navigate(v["url"].as_str().unwrap_or("")),
        "nav:back" => {
            if let Some(tab) = app.active_tab() {
                // Coming back from the error page should skip the address that
                // just failed instead of landing on it and failing again.
                let from_error = tab.error_url.is_some();
                if from_error {
                    let id = tab.id.clone();
                    app.update_tab(&id, |t| t.skip_failed_back = true);
                }
                if let Some(view) = &tab.view {
                    let _ = view.back();
                }
            }
        }
        "nav:forward" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    let _ = view.forward();
                }
            }
        }
        "nav:reload" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    let _ = view.reload();
                }
            }
        }
        "nav:stop" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    let _ = view.stop();
                }
            }
        }
        "nav:home" => {
            let home = app.store.borrow().settings.homepage.clone();
            app.navigate(&home);
        }
        "nav:devtools" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    unsafe {
                        let _ = view.core.OpenDevToolsWindow();
                    }
                }
            }
        }
        "print" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    match view.core.cast::<ICoreWebView2_16>() {
                        Ok(v16) => {
                            let r = unsafe {
                                v16.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER)
                            };
                            app.toast(match r {
                                Ok(()) => "Dialog cetak dibuka",
                                Err(_) => "Gagal membuka dialog cetak",
                            });
                        }
                        Err(_) => app.toast("Cetak tidak didukung runtime ini"),
                    }
                }
            }
        }
        "page:pdf" | "page:capture" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    let dir = {
                        let s = app.store.borrow();
                        if s.settings.download_dir.is_empty() {
                            crate::store::downloads_dir()
                        } else {
                            std::path::PathBuf::from(&s.settings.download_dir)
                        }
                    };
                    let _ = std::fs::create_dir_all(&dir);
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let pdf = ty == "page:pdf";
                    let ext = if pdf { "pdf" } else { "png" };
                    let path = dir.join(format!(
                        "{}-{stamp}.{ext}",
                        crate::util::file_slug(&tab.title)
                    ));
                    let shown = path.display().to_string();
                    let done: Box<dyn Fn(bool) + Send> = Box::new(move |ok| {
                        if let Some(a) = crate::app::app() {
                            let msg = if ok {
                                format!("Halaman tersimpan: {shown}")
                            } else {
                                "Gagal menyimpan halaman".to_string()
                            };
                            a.toast(&msg);
                        }
                    });
                    let target = path.to_string_lossy().to_string();
                    let _ = if pdf {
                        view.print_pdf(&target, done)
                    } else {
                        view.capture_png(&target, done)
                    };
                }
            }
        }
        "taskmanager" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    if let Ok(v6) = view.core.cast::<ICoreWebView2_6>() {
                        unsafe {
                            let _ = v6.OpenTaskManagerWindow();
                        }
                    }
                }
            }
        }
        "defaultapps" => {
            let exe = std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let ok = crate::register::register_browser(&exe);
            app.toast(if ok {
                "NekoBrowse terdaftar; pilih sebagai default di Pengaturan"
            } else {
                "Gagal mendaftarkan NekoBrowse"
            });
            open_path("ms-settings:defaultapps?registeredAppUser=NekoBrowse");
        }
        "page:translate" => {
            if let Some(tab) = app.active_tab() {
                let url = tab.url.clone();
                if url.starts_with("http://") || url.starts_with("https://") {
                    let target = app.store.borrow().settings.translate_target.clone();
                    let go = crate::util::translate_url(&url, &target);
                    app.navigate(&go);
                } else {
                    app.toast("Halaman ini tidak bisa diterjemahkan");
                }
            }
        }
        "privatewindow" | "meteor" => {
            // A separate process = a separate window with its own ephemeral
            // WebView2 folder, sharing only settings/bookmarks with this one.
            // "meteor" menambahkan hitung mundur: jendela menutup diri sendiri.
            if let Ok(exe) = std::env::current_exe() {
                let cache = crate::store::cache_dir()
                    .join("private")
                    .join(format!("{}", crate::util::now_ms()));
                let _ = std::fs::create_dir_all(&cache);
                let mut cmd = std::process::Command::new(exe);
                cmd.arg("--private").env("NEKO_CACHE_DIR", &cache);
                if ty == "meteor" {
                    let minutes = app.store.borrow().settings.meteor_minutes.max(1);
                    cmd.env("NEKO_METEOR_MINUTES", minutes.to_string());
                }
                let _ = cmd.spawn();
            }
        }

        "omnibox:input" => {
            let text = v["text"].as_str().unwrap_or("");
            let items = suggestions(app, text);
            app.ui_send(&json!({"type": "suggest", "items": items, "text": text}));
        }

        "overlay" => app.set_overlay(v["open"].as_bool().unwrap_or(false)),

        "settings:set" => {
            if let (Some(key), Some(value)) = (v["key"].as_str(), v.get("value")) {
                set_setting(app, key, value);
            }
        }
        "settings:get" => app.send_state(),

        "bookmark:toggle" => toggle_bookmark(app),
        "bookmark:add" => {
            if let (Some(url), Some(title)) = (v["url"].as_str(), v["title"].as_str()) {
                add_bookmark(app, url, title);
            }
        }
        "bookmark:remove" => {
            if let Some(url) = v["url"].as_str() {
                let mut s = app.store.borrow_mut();
                s.bookmarks.retain(|b| b.url != url);
                let _ = s.save_bookmarks();
                drop(s);
                app.send_state();
            }
        }
        "bookmarks:list" => send_bookmarks(app),

        "update:check" => check_updates(app),

        "bookmarks:export" => export_bookmarks(app),
        "bookmarks:import" => {
            let html = v["html"].as_str().unwrap_or("");
            import_bookmarks(app, html);
        }
        "bookmarks:import-chrome" => import_chrome_bookmarks(app),

        "history:query" => {
            let text = v["text"].as_str().unwrap_or("");
            let items: Vec<Value> = {
                let s = app.store.borrow();
                s.history
                    .iter()
                    .filter(|h| util::contains_ci(&h.url, text) || util::contains_ci(&h.title, text))
                    .take(60)
                    .map(|h| json!({"id": h.id, "url": h.url, "title": h.title, "ts": h.ts, "visits": h.visits}))
                    .collect()
            };
            app.ui_send(&json!({"type": "history", "items": items}));
        }
        "history:clear" => {
            {
                let mut s = app.store.borrow_mut();
                s.history.clear();
                let _ = s.save_history();
            }
            app.ui_send(&json!({"type": "history", "items": []}));
            app.toast("Riwayat dibersihkan");
        }

        "downloads:list" => app.send_downloads(),
        "downloads:open" => {
            if let Some(path) = v["path"].as_str() {
                if open_path(path) {
                    app.toast("Membuka file unduhan");
                } else {
                    app.toast("File tidak bisa dibuka");
                }
            }
        }
        "downloads:show" => {
            if let Some(path) = v["path"].as_str() {
                let dir = std::path::Path::new(path)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let _ = open_path(&dir);
            }
        }
        "downloads:cancel" => {
            if let Some(id) = v["id"].as_str() {
                let op = app.downloads_active.borrow().iter().find(|(d, _)| d == id).map(|(_, o)| o.clone());
                if let Some(op) = op {
                    unsafe {
                        let _ = op.Cancel();
                    }
                }
                {
                    let mut s = app.store.borrow_mut();
                    if let Some(d) = s.downloads.iter_mut().find(|d| d.id == id) {
                        d.state = "cancelled".into();
                    }
                    let _ = s.save_downloads();
                }
                app.send_downloads();
            }
        }

        "downloads:pause" | "downloads:resume" => {
            if let Some(id) = v["id"].as_str() {
                app.download_action(id, if ty == "downloads:pause" { "pause" } else { "resume" });
            }
        }

        "page:reader" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = tab.view.as_ref() {
                    let _ = view.execute(crate::assets::get("internal/reader.js").unwrap_or(""));
                }
            }
        }

        "find:query" => {
            let text = v["text"].as_str().unwrap_or("");
            let forward = v["forward"].as_bool().unwrap_or(true);
            find_in_page(app, text, forward);
        }

        "zoom:in" => app.zoom_step(0.1),
        "zoom:out" => app.zoom_step(-0.1),
        "zoom:reset" => {
            if let Some(tab) = app.active_tab() {
                if let Some(view) = &tab.view {
                    view.set_zoom(1.0);
                    let origin = crate::util::origin_of(&tab.url);
                    {
                        let mut s = app.store.borrow_mut();
                        if !origin.is_empty() {
                            s.site_zoom.insert(origin, 1.0);
                            let _ = s.save_zoom();
                        }
                    }
                    app.ui_send(&json!({"type": "zoom", "value": 1.0}));
                }
            }
        }

        "data:clear" => {
            let what = v["what"].as_str().unwrap_or("");
            {
                let mut s = app.store.borrow_mut();
                let _ = s.clear(what);
            }
            clear_site_data(app, what);
            app.toast("Data dihapus");
        }

        "external:open" => {
            if let Some(url) = v["url"].as_str() {
                let _ = open_path(url);
            }
        }

        _ => {}
    }
}

/// Also drop the matching WebView2 profile data (cookies, storage, cache),
/// not just the JSON documents we own.
fn clear_site_data(app: &App, what: &str) {
    let parts: Vec<&str> = what.split(',').map(str::trim).collect();
    let mut kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(0);
    if parts.contains(&"cookies") {
        kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES
            | COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_DOM_STORAGE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS
            | COREWEBVIEW2_BROWSING_DATA_KINDS_FILE_SYSTEMS;
    }
    if parts.contains(&"cache") {
        kinds |= COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE;
    }
    if kinds.0 == 0 {
        return;
    }
    let ui = app.ui.borrow().clone();
    if let Some(ui) = ui {
        let _ = ui.clear_browsing_data(kinds, move |res| {
            if let Some(app) = crate::app::app() {
                if res.is_ok() {
                    app.toast("Data situs dibersihkan");
                } else {
                    app.toast("Gagal membersihkan data situs");
                }
            }
        });
    }
}

fn dispatch_internal(app: &App, tab_id: &str, v: &Value) {
    let ty = v["type"].as_str().unwrap_or("");
    match ty {
        "net:diagnose" => {
            let url = v["url"].as_str().unwrap_or("").to_string();
            let results = app.diag_results.clone();
            let hwnd_addr = app.hwnd.0 as usize;
            let tab = tab_id.to_string();
            std::thread::spawn(move || {
                let payload = crate::diag::run(&url);
                if let Ok(mut guard) = results.lock() {
                    guard.push((tab, payload));
                }
                let hwnd = windows::Win32::Foundation::HWND(hwnd_addr as *mut std::ffi::c_void);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(hwnd),
                        crate::app::WM_APP_DIAG,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            });
        }

        "error:retry" => {
            if let Some(url) = app.tab_by_id(tab_id).and_then(|t| t.error_url) {
                app.navigate_tab(tab_id, &url);
            }
        }

        "page:init" => send_page_data(app, tab_id),
        "nav:go" => app.navigate_tab(tab_id, v["url"].as_str().unwrap_or("")),
        "bookmark:add" => {
            if let (Some(url), Some(title)) = (v["url"].as_str(), v["title"].as_str()) {
                add_bookmark(app, url, title);
                send_page_data(app, tab_id);
            }
        }
        "bookmark:remove" => {
            if let Some(url) = v["url"].as_str() {
                {
                    let mut s = app.store.borrow_mut();
                    s.bookmarks.retain(|b| b.url != url);
                    let _ = s.save_bookmarks();
                }
                send_page_data(app, tab_id);
            }
        }
        "history:clear" => {
            {
                let mut s = app.store.borrow_mut();
                s.history.clear();
                let _ = s.save_history();
            }
            send_page_data(app, tab_id);
        }
        "downloads:open" => {
            if let Some(path) = v["path"].as_str() {
                if open_path(path) {
                    app.toast("Membuka file unduhan");
                } else {
                    app.toast("File tidak bisa dibuka");
                }
            }
        }
        "settings:set" => {
            if let (Some(key), Some(value)) = (v["key"].as_str(), v.get("value")) {
                set_setting(app, key, value);
                send_page_data(app, tab_id);
            }
        }
        "data:clear" => {
            let what = v["what"].as_str().unwrap_or("");
            {
                let mut s = app.store.borrow_mut();
                let _ = s.clear(what);
            }
            clear_site_data(app, what);
            app.toast("Data dihapus");
        }
        "defaultapps" => {
            let exe = std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let ok = crate::register::register_browser(&exe);
            app.toast(if ok {
                "NekoBrowse terdaftar; pilih sebagai default di Pengaturan"
            } else {
                "Gagal mendaftarkan NekoBrowse"
            });
            open_path("ms-settings:defaultapps?registeredAppUser=NekoBrowse");
        }
        "update:check" => check_updates(app),
        _ => {}
    }
}

fn dispatch_content(app: &App, tab_id: &str, origin: &str, v: &Value) {
    let ty = v["type"].as_str().unwrap_or("");
    match ty {
        "content:find-result" => {
            let found = v["found"].as_bool().unwrap_or(false);
            app.ui_send(&json!({"type": "find-result", "found": found}));
        }
        "content:password-submitted" => {
            // Only accept it for the page it actually came from.
            let page_origin = app
                .tab_by_id(tab_id)
                .map(|t| util::origin_of(&t.url))
                .unwrap_or_default();
            if page_origin != origin {
                return;
            }
            if !app.store.borrow().settings.password_manager {
                return;
            }
            let username = v["username"].as_str().unwrap_or("");
            let password = v["password"].as_str().unwrap_or("");
            if username.is_empty() || password.is_empty() {
                return;
            }
            app.ui_send(&json!({
                "type": "save-password",
                "origin": origin,
                "username": username,
            }));
            app.pending_password.borrow_mut().replace((origin.to_string(), username.to_string(), password.to_string()));
        }
        "content:link" => {
            if let Some(url) = v["url"].as_str().map(str::to_string) {
                app.defer(move |a| a.new_tab(Some(&url), false));
            }
        }
        _ => {}
    }
}

fn send_page_data(app: &App, tab_id: &str) {
    let Some(tab) = app.tab_by_id(tab_id) else { return };
    let page = tab
        .url
        .strip_prefix(INTERNAL_ORIGIN)
        .unwrap_or("/")
        .trim_start_matches('/')
        .trim_end_matches(".html")
        .to_string();
    let bookmarks: Vec<Value> = {
        let s = app.store.borrow();
        s.bookmarks
            .iter()
            .map(|b| json!({"id": b.id, "title": b.title, "url": b.url, "folder": b.folder}))
            .collect()
    };
    let history: Vec<Value> = {
        let s = app.store.borrow();
        s.history
            .iter()
            .take(300)
            .map(|h| json!({"id": h.id, "url": h.url, "title": h.title, "ts": h.ts, "visits": h.visits}))
            .collect()
    };
    let downloads: Vec<Value> = {
        let s = app.store.borrow();
        s.downloads
            .iter()
            .rev()
            .take(100)
            .map(|d| json!({"id": d.id, "filename": d.filename, "path": d.path, "state": d.state, "received": d.received, "total": d.total, "ts": d.ts}))
            .collect()
    };
    let topsites: Vec<Value> = {
        let s = app.store.borrow();
        let mut items: Vec<(u32, String, String)> = s
            .history
            .iter()
            .filter(|h| !h.url.starts_with(INTERNAL_ORIGIN))
            .map(|h| (h.visits, h.title.clone(), h.url.clone()))
            .collect();
        items.sort_by(|a, b| b.0.cmp(&a.0));
        items.truncate(8);
        items
            .into_iter()
            .map(|(_, title, url)| json!({"title": title, "url": url}))
            .collect()
    };
    let extensions: Vec<Value> = {
        let s = app.store.borrow();
        s.extensions
            .iter()
            .map(|e| {
                json!({
                    "id": e.id,
                    "name": e.name,
                    "version": e.version,
                    "enabled": e.enabled,
                    "source": e.source,
                    "matches": e.manifest.get("matches").cloned().unwrap_or_default(),
                })
            })
            .collect()
    };
    let settings = serde_json::to_value(&app.store.borrow().settings).unwrap_or_default();
    let payload = json!({
        "type": "page-data",
        "page": page,
        "bookmarks": bookmarks,
        "history": history,
        "downloads": downloads,
        "topsites": topsites,
        "settings": settings,
        "extensions": extensions,
        "version": env!("CARGO_PKG_VERSION"),
        "adblocked": app.adblocked.get(),
        "closedTabs": app.closed_tabs.borrow().len(),
        "wallpaper": wallpaper_url(app),
        "memory": app.memory_info(),
    });
    if let Some(view) = &tab.view {
        let _ = view.post_json(&payload.to_string());
    }
}

/// Home wallpaper as a data: URL (local file) or the raw http(s) URL.
fn wallpaper_url(app: &App) -> String {
    let (path, dir) = {
        let s = app.store.borrow();
        (s.settings.wallpaper.clone(), s.dir.clone())
    };
    if path.is_empty() {
        return String::new();
    }
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:image/") {
        return path;
    }
    let p = std::path::PathBuf::from(&path);
    let p = if p.is_absolute() { p } else { dir.join(p) };
    let Ok(bytes) = std::fs::read(&p) else { return String::new() };
    if bytes.len() > 8 * 1024 * 1024 {
        return String::new();
    }
    let mime = if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "image/png"
    };
    format!("data:{mime};base64,{}", crate::util::base64(&bytes))
}

fn suggestions(app: &App, text: &str) -> Vec<Value> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let mut items: Vec<Value> = Vec::new();
    let s = app.store.borrow();
    let mut hist: Vec<(i32, u32, &store::HistoryEntry)> = s
        .history
        .iter()
        .filter_map(|h| {
            let score = util::match_score(&h.url, &h.title, text);
            (score > 0).then_some((score, h.visits, h))
        })
        .collect();
    hist.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    for (_, _, h) in hist.into_iter().take(6) {
        items.push(json!({"title": h.title, "url": h.url, "kind": "history"}));
    }
    let mut marks: Vec<(i32, &store::Bookmark)> = s
        .bookmarks
        .iter()
        .filter_map(|b| {
            let score = util::match_score(&b.url, &b.title, text);
            (score > 0).then_some((score, b))
        })
        .collect();
    marks.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, b) in marks.into_iter().take(4) {
        items.push(json!({"title": b.title, "url": b.url, "kind": "bookmark"}));
    }
    // Dedupe by URL.
    let mut seen = std::collections::HashSet::new();
    items.retain(|i| {
        let u = i["url"].as_str().unwrap_or("").to_string();
        seen.insert(u)
    });
    if items.len() < 8 {
        let search = s.settings.search_engine.replace("{q}", &util::url_encode(text));
        items.push(json!({"title": format!("Cari \"{}\"", text), "url": search, "kind": "search"}));
    }
    items.truncate(8);
    items
}

fn set_setting(app: &App, key: &str, value: &Value) {
    let current = app.store.borrow().settings.clone();
    let mut as_value = serde_json::to_value(&current).unwrap_or_default();
    if let Some(obj) = as_value.as_object_mut() {
        obj.insert(key.to_string(), value.clone());
    }
    let Ok(mut updated) = serde_json::from_value::<store::Settings>(as_value) else { return };
    updated.sanitize();
    let dns_changed = key == "dns_over_https" && current.dns_over_https != updated.dns_over_https;
    {
        let mut s = app.store.borrow_mut();
        s.settings = updated;
        let _ = s.save_settings();
    }
    app.send_state();
    app.layout();
    if key == "anti_fingerprint" || key == "strict_privacy" {
        app.toast("Perlindungan sidik jari berlaku untuk tab baru dan setelah NekoBrowse dibuka ulang");
    }
    if key == "block_third_party_cookies" {
        let on = app.store.borrow().settings.block_third_party_cookies;
        for tab in app.tabs.borrow().iter() {
            if let Some(view) = tab.view.as_ref() {
                let _ = view.set_tracking_prevention(on);
            }
        }
        app.toast("Blokir cookie pihak ketiga berlaku setelah NekoBrowse dibuka ulang");
    }
    if dns_changed {
        app.toast("Pengaturan DNS berlaku setelah NekoBrowse dibuka ulang");
    }
}

/// Cek pembaruan di latar belakang lalu laporkan hasilnya ke UI lewat WM_APP_UPDATE.
fn check_updates(app: &App) {
    let url = app.store.borrow().settings.update_url.trim().to_string();
    if url.is_empty() {
        app.toast("URL manifest update belum diisi di pengaturan");
        return;
    }
    let results = app.update_results.clone();
    let hwnd_addr = app.hwnd.0 as usize;
    app.toast("Memeriksa pembaruan...");
    std::thread::spawn(move || {
        let dir = crate::store::data_dir().join("update");
        let payload = match crate::update::check_and_stage(&url, &dir) {
            Ok(Some(version)) => serde_json::json!({
                "type": "update:status",
                "state": "ready",
                "version": version,
                "message": format!("NekoBrowse {version} siap: dipasang otomatis saat aplikasi dibuka ulang"),
            }),
            Ok(None) => serde_json::json!({
                "type": "update:status",
                "state": "latest",
                "version": crate::update::CURRENT_VERSION,
                "message": format!("NekoBrowse sudah versi terbaru ({})", crate::update::CURRENT_VERSION),
            }),
            Err(e) => serde_json::json!({
                "type": "update:status",
                "state": "error",
                "message": format!("Cek pembaruan gagal: {e}"),
            }),
        };
        if let Ok(mut guard) = results.lock() {
            guard.push(payload);
        }
        let hwnd = windows::Win32::Foundation::HWND(hwnd_addr as *mut std::ffi::c_void);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(hwnd),
                crate::app::WM_APP_UPDATE,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    });
}

fn send_bookmarks(app: &App) {
    let items: Vec<Value> = app
        .store
        .borrow()
        .bookmarks
        .iter()
        .map(|b| json!({"id": b.id, "title": b.title, "url": b.url, "folder": b.folder}))
        .collect();
    app.ui_send(&json!({"type": "bookmarks", "items": items}));
}

fn export_bookmarks(app: &App) {
    let entries: Vec<crate::bookmarks_io::Entry> = app
        .store
        .borrow()
        .bookmarks
        .iter()
        .map(|b| (b.title.clone(), b.url.clone(), b.folder.clone()))
        .collect();
    let dir = {
        let s = app.store.borrow();
        if s.settings.download_dir.is_empty() {
            crate::store::downloads_dir()
        } else {
            std::path::PathBuf::from(&s.settings.download_dir)
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("nekobrowse-bookmarks.html");
    match std::fs::write(&path, crate::bookmarks_io::to_netscape(&entries)) {
        Ok(_) => app.toast(&format!("Bookmark diekspor ({}): {}", entries.len(), path.display())),
        Err(e) => app.toast(&format!("Ekspor bookmark gagal: {e}")),
    }
}

/// Gabungkan entri impor ke bookmark yang ada (dedupe per URL).
fn merge_bookmarks(app: &App, items: &[crate::bookmarks_io::Entry]) -> (usize, usize) {
    let mut s = app.store.borrow_mut();
    let existing: Vec<String> = s.bookmarks.iter().map(|b| b.url.clone()).collect();
    let incoming: Vec<String> = items.iter().map(|i| i.1.clone()).collect();
    let (added, skipped) = crate::bookmarks_io::merge_urls(&existing, &incoming);
    let mut seen: Vec<String> = existing;
    for (title, url, folder) in items {
        if seen.iter().any(|u| u == url) {
            continue;
        }
        seen.push(url.clone());
        s.bookmarks.push(Bookmark {
            id: util::new_id(),
            title: title.clone(),
            url: url.clone(),
            folder: folder.clone(),
            created: util::now_ms(),
        });
    }
    let _ = s.save_bookmarks();
    (added, skipped)
}

fn import_bookmarks(app: &App, text: &str) {
    // Berkas bisa berupa ekspor HTML Netscape atau berkas `Bookmarks` JSON
    // milik profil Chrome/Edge - keduanya diterima.
    let items = crate::bookmarks_io::parse_any(text);
    if items.is_empty() {
        app.toast("Tidak ada bookmark yang bisa diimpor");
        return;
    }
    let (added, skipped) = merge_bookmarks(app, &items);
    app.send_state();
    app.toast(&format!("Impor bookmark: {added} ditambahkan, {skipped} sudah ada"));
}

/// Berkas `Bookmarks` dari setiap profil Chrome yang terpasang.
fn chrome_bookmark_files() -> Vec<std::path::PathBuf> {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return Vec::new() };
    let base = std::path::PathBuf::from(local).join("Google").join("Chrome").join("User Data");
    let Ok(entries) = std::fs::read_dir(&base) else { return Vec::new() };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name != "Default" && !name.starts_with("Profile ") {
            continue;
        }
        let f = dir.join("Bookmarks");
        if f.is_file() {
            out.push(f);
        }
    }
    out.sort();
    out
}

fn import_chrome_bookmarks(app: &App) {
    let files = chrome_bookmark_files();
    if files.is_empty() {
        app.toast("Profil Chrome tidak ditemukan di komputer ini");
        return;
    }
    let mut items = Vec::new();
    for f in &files {
        match std::fs::read_to_string(f) {
            Ok(text) => items.extend(crate::bookmarks_io::parse_any(&text)),
            Err(_) => continue,
        }
    }
    if items.is_empty() {
        app.toast("Tidak ada bookmark di profil Chrome");
        return;
    }
    let (added, skipped) = merge_bookmarks(app, &items);
    app.send_state();
    app.toast(&format!(
        "Dari Chrome ({} profil): {added} ditambahkan, {skipped} sudah ada",
        files.len()
    ));
}

fn add_bookmark(app: &App, url: &str, title: &str) {
    {
        let mut s = app.store.borrow_mut();
        if s.bookmarks.iter().any(|b| b.url == url) {
            return;
        }
        s.bookmarks.push(Bookmark {
            id: util::new_id(),
            title: if title.is_empty() { url.to_string() } else { title.to_string() },
            url: url.to_string(),
            folder: String::new(),
            created: util::now_ms(),
        });
        let _ = s.save_bookmarks();
    }
    app.send_state();
}

fn toggle_bookmark(app: &App) {
    let Some(tab) = app.active_tab() else { return };
    let url = tab.url.clone();
    if url.is_empty() {
        return;
    }
    {
        let mut s = app.store.borrow_mut();
        if s.bookmarks.iter().any(|b| b.url == url) {
            s.bookmarks.retain(|b| b.url != url);
        } else {
            s.bookmarks.push(Bookmark {
                id: util::new_id(),
                title: if tab.title.is_empty() { url.clone() } else { tab.title.clone() },
                url: url.clone(),
                folder: String::new(),
                created: util::now_ms(),
            });
        }
        let _ = s.save_bookmarks();
    }
    let marked = app.store.borrow().is_bookmarked(&url);
    app.ui_send(&json!({"type": "bookmark-state", "bookmarked": marked}));
    app.send_state();
}

fn find_in_page(app: &App, text: &str, forward: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(tab) = app.active_tab() {
        if let Some(view) = &tab.view {
            let escaped = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
            let js = format!(
                "(() => {{ try {{ const found = window.find({escaped}, false, {}, true, false, false, false); window.chrome.webview.postMessage({{__neko:1,type:'content:find-result',found}}); }} catch (e) {{}} }})();",
                if forward { "false" } else { "true" }
            );
            let _ = view.execute(&js);
        }
    }
}

fn open_path(path: &str) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if path.is_empty() {
        return false;
    }
    let p = windows::core::HSTRING::from(path);
    let r = unsafe {
        ShellExecuteW(
            None,
            &windows::core::HSTRING::from("open"),
            &p,
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}
