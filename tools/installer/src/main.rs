//! Pemasang NekoBrowse: satu exe, per-user (tanpa admin), UI WebView2.
//!
//! Menyalin aplikasi ke %LOCALAPPDATA%\Programs\NekoBrowse, membuat shortcut,
//! menulis entri "Tambah/hapus program", dan menyediakan mode --uninstall.
//! Semua UI ada di `ui/index.html` dan berkomunikasi lewat postMessage.

#![windows_subsystem = "windows"]

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, WebMessageReceivedEventHandler, wait_with_pump,
};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetSystemMetrics, ICON_BIG, LoadCursorW, LoadIconW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SendMessageW,
    ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_SETICON, WM_SIZE, WNDCLASSW, WS_CAPTION,
    WS_SYSMENU, WS_OVERLAPPED, IDC_ARROW,
};
use windows::core::{ComObjectInner, Error, HSTRING, Interface, PCWSTR, Result, w};

// ---------------------------------------------------------------- payload ---

/// Aplikasi yang dipasang, ditempel saat build (jalankan build aplikasi dulu).
const APP_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../target/release/nekobrowse.exe"
));
const APP_VERSION: &str = "1.2.0";
const APP_NAME: &str = "NekoBrowse";

const UI_HTML: &str = include_str!("../ui/index.html");
const LOGO_PNG: &[u8] = include_bytes!("../assets/android-chrome-192x192.png");

// ------------------------------------------------------------------ state ---

struct SetupView {
    controller: ICoreWebView2Controller,
}

thread_local! {
    static VIEW: RefCell<Option<SetupView>> = const { RefCell::new(None) };
    static MAIN_HWND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static UNINSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let args: Vec<String> = std::env::args().collect();
    let uninstall_mode = args.iter().any(|a| a == "--uninstall");
    if args.iter().any(|a| a == "--silent") {
        // Mode tanpa UI, untuk uji otomatis & pemasangan senyap.
        let desktop = args.iter().any(|a| a == "--desktop");
        let launch = args.iter().any(|a| a == "--launch");
        let wipe = args.iter().any(|a| a == "--wipe");
        let result = if uninstall_mode {
            uninstall(wipe, None).map(|_| schedule_cleanup(&install_dir()))
        } else {
            install(desktop, launch, None).map(|_| ())
        };
        match result {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("gagal: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Err(e) = run(uninstall_mode) {
        // Jangan diam saat gagal: tampilkan kotak pesan Windows.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
            let text = HSTRING::from(format!("Pemasang NekoBrowse gagal: {e}"));
            MessageBoxW(
                None,
                &text,
                w!("NekoBrowse"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

fn run(uninstall: bool) -> Result<()> {
    let instance = unsafe { GetModuleHandleW(None)? }.into();
    let class = w!("NekoBrowseSetup");
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 560,
            bottom: 430,
        };
        let _ = AdjustWindowRect(&mut rect, style, false);
        let (cw, ch) = (rect.right - rect.left, rect.bottom - rect.top);
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let title = if uninstall {
            "Hapus NekoBrowse"
        } else {
            "Pemasang NekoBrowse"
        };
        let hwnd = CreateWindowExW(
            Default::default(),
            class,
            &HSTRING::from(title),
            style,
            (sw - cw) / 2,
            (sh - ch) / 2,
            cw,
            ch,
            None,
            None,
            Some(instance),
            None,
        )?;
        MAIN_HWND.with(|h| h.set(hwnd));

        if let Ok(icon) = LoadIconW(Some(instance), PCWSTR(1 as *const u16)) {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }

        let view = create_view(hwnd, uninstall)?;
        let _ = view.controller.SetBounds(client_rect(hwnd));
        let _ = view.controller.SetIsVisible(true);
        VIEW.with(|v| *v.borrow_mut() = Some(view));

        let _ = ShowWindow(hwnd, SW_SHOW);
        message_loop()?;
    }
    Ok(())
}

fn client_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    r
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            let r = client_rect(hwnd);
            VIEW.with(|v| {
                if let Some(v) = v.borrow().as_ref() {
                    unsafe {
                        let _ = v.controller.SetBounds(r);
                    }
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            if UNINSTALLED.with(|u| u.get()) {
                // Baru sekarang aman: proses ini akan keluar, jadi folder
                // (termasuk uninstall.exe sendiri) bisa dihapus.
                schedule_cleanup(&install_dir());
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            VIEW.with(|v| *v.borrow_mut() = None);
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn message_loop() -> Result<()> {
    unsafe {
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 == 0 || r.0 == -1 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- webview ---

fn webview_data_dir() -> PathBuf {
    let temp = std::env::var_os("TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    temp.join("nekobrowse-setup-webview")
}

fn create_view(hwnd: HWND, uninstall: bool) -> Result<SetupView> {
    let data_dir = webview_data_dir();
    let _ = fs::create_dir_all(&data_dir);
    let old = if uninstall { None } else { installed_version() };
    let html = UI_HTML
        .replace("__LOGO__", &logo_data_uri())
        .replace("__MODE__", if uninstall { "uninstall" } else { "install" })
        .replace("__OLDVER__", old.as_deref().unwrap_or(""))
        .replace("__NEWVER__", APP_VERSION);

    unsafe {
        // 1. environment
        let options = CoreWebView2EnvironmentOptions::default();
        let options = options
            .into_object()
            .into_interface::<ICoreWebView2EnvironmentOptions>();
        let dir = HSTRING::from(data_dir.to_string_lossy().to_string());
        let (tx, rx) = std::sync::mpsc::channel();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, env| {
                let _ = tx.send((result, env));
                Ok(())
            },
        ));
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &dir, &options, &handler)?;
        let (result, env) = wait_with_pump(rx).map_err(|e| Error::new(E_FAIL, format!("{e:?}")))?;
        result?;
        let env =
            env.ok_or_else(|| Error::new(E_FAIL, "lingkungan WebView2 tidak terbentuk"))?;

        // 2. controller
        let (tx, rx) = std::sync::mpsc::channel();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                let _ = tx.send((result, controller));
                Ok(())
            },
        ));
        env.CreateCoreWebView2Controller(hwnd, &handler)?;
        let (result, controller) =
            wait_with_pump(rx).map_err(|e| Error::new(E_FAIL, format!("{e:?}")))?;
        result?;
        let controller = controller
            .ok_or_else(|| Error::new(E_FAIL, "controller WebView2 tidak terbentuk"))?;
        let core = controller.CoreWebView2()?;

        // 3. setelan ringkas
        let settings = core.Settings()?;
        let _ = settings.SetAreDefaultContextMenusEnabled(false);
        let _ = settings.SetAreDevToolsEnabled(false);
        let _ = settings.SetIsZoomControlEnabled(false);
        let _ = settings.SetIsStatusBarEnabled(false);

        // 4. jembatan pesan
        let handler = WebMessageReceivedEventHandler::create(Box::new(
            |sender, args| {
                if let (Some(core), Some(args)) = (sender, args) {
                    on_message(&core, &args);
                }
                Ok(())
            },
        ));
        let mut token = 0i64;
        core.add_WebMessageReceived(&handler, &mut token)?;

        // 5. muat halaman
        core.NavigateToString(&HSTRING::from(html))?;
        Ok(SetupView { controller })
    }
}

fn logo_data_uri() -> String {
    format!("data:image/png;base64,{}", base64(LOGO_PNG))
}

/// base64 standar tanpa padding ketergantungan luar.
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

// ------------------------------------------------------------- messaging ----

fn post(core: &ICoreWebView2, value: Value) {
    let text = HSTRING::from(value.to_string());
    unsafe {
        let _ = core.PostWebMessageAsString(&text);
    }
}

fn progress(core: Option<&ICoreWebView2>, pct: u32, label: &str) {
    if let Some(core) = core {
        post(core, json!({ "event": "progress", "pct": pct, "label": label }));
    }
}

fn on_message(core: &ICoreWebView2, args: &ICoreWebView2WebMessageReceivedEventArgs) {
    let mut raw = windows::core::PWSTR::null();
    if unsafe { args.WebMessageAsJson(&mut raw) }.is_err() {
        return;
    }
    let text = webview2_com::take_pwstr(raw);
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    match v["cmd"].as_str().unwrap_or("") {
        "close" => {
            let hwnd = MAIN_HWND.with(|h| h.get());
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        "install" => {
            let desktop = v["desktop"].as_bool().unwrap_or(true);
            let launch = v["launch"].as_bool().unwrap_or(true);
            match install(desktop, launch, Some(core)) {
                Ok(dir) => post(
                    core,
                    json!({ "event": "done", "dir": dir.to_string_lossy(), "launched": launch }),
                ),
                Err(e) => post(core, json!({ "event": "error", "msg": e })),
            }
        }
        "uninstall" => {
            let wipe = v["wipe"].as_bool().unwrap_or(false);
            match uninstall(wipe, Some(core)) {
                Ok(()) => {
                    UNINSTALLED.with(|u| u.set(true));
                    post(core, json!({ "event": "done" }));
                }
                Err(e) => post(core, json!({ "event": "error", "msg": e })),
            }
        }
        "open-app" => {
            let _ = Command::new(install_dir().join("nekobrowse.exe")).spawn();
        }
        _ => {}
    }
}

// ------------------------------------------------------------- pemasangan ---

fn install_dir() -> PathBuf {
    // Env override hanya untuk pengujian otomatis pemasang.
    if let Some(dir) = std::env::var_os("NEKO_SETUP_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    base.join("Programs").join(APP_NAME)
}

fn start_menu_lnk() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from)?;
    Some(
        shortcut_root()
            .unwrap_or_else(|| base.join("Microsoft\\Windows\\Start Menu\\Programs"))
            .join(format!("{APP_NAME}.lnk")),
    )
}

fn desktop_lnk() -> Option<PathBuf> {
    let base = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    Some(
        shortcut_root()
            .unwrap_or_else(|| base.join("Desktop"))
            .join(format!("{APP_NAME}.lnk")),
    )
}

/// Hanya untuk pengujian: arahkan shortcut ke satu folder.
fn shortcut_root() -> Option<PathBuf> {
    std::env::var_os("NEKO_SETUP_LNK").map(PathBuf::from)
}

fn uninstall_key() -> String {
    std::env::var("NEKO_SETUP_REG")
        .unwrap_or_else(|_| format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{APP_NAME}"))
}

fn install(
    desktop: bool,
    launch: bool,
    core: Option<&ICoreWebView2>,
) -> std::result::Result<PathBuf, String> {
    let dir = install_dir();
    progress(core, 10, "Menyiapkan folder pemasangan...");
    fs::create_dir_all(&dir).map_err(|e| format!("folder {}: {e}", dir.display()))?;

    progress(core, 30, "Menyalin NekoBrowse...");
    let exe = dir.join("nekobrowse.exe");
    fs::write(&exe, APP_BYTES).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!(
                "NekoBrowse sedang berjalan dan mengunci berkasnya. Tutup NekoBrowse lalu coba lagi ({e})"
            )
        } else {
            format!("nekobrowse.exe: {e}")
        }
    })?;

    progress(core, 45, "Menyiapkan penghapus...");
    let me = std::env::current_exe().map_err(|e| format!("lokasi pemasang: {e}"))?;
    let uninstaller = dir.join("uninstall.exe");
    if me != uninstaller {
        fs::copy(&me, &uninstaller).map_err(|e| format!("uninstall.exe: {e}"))?;
    }

    progress(core, 60, "Membuat shortcut...");
    let mut warnings = Vec::new();
    if let Some(lnk) = start_menu_lnk() {
        if let Err(e) = make_shortcut(&lnk, &exe, &dir) {
            warnings.push(format!("Start Menu: {e}"));
        }
    }
    if desktop {
        if let Some(lnk) = desktop_lnk() {
            if let Err(e) = make_shortcut(&lnk, &exe, &dir) {
                warnings.push(format!("Desktop: {e}"));
            }
        }
    }

    progress(core, 80, "Mendaftarkan aplikasi...");
    if !write_registry(&dir, &exe, &uninstaller) {
        warnings.push("registri: gagal menulis entri hapus-program".into());
    }

    progress(core, 92, "Merapikan...");
    if launch {
        let _ = Command::new(&exe).spawn();
    }
    progress(core, 100, "Selesai.");
    if !warnings.is_empty() {
        // Pemasangan inti tetap berhasil; peringatan ditampilkan sebagai error
        // ringan supaya tidak menyesatkan.
        return Err(warnings.join("\n"));
    }
    Ok(dir)
}

fn make_shortcut(lnk: &Path, exe: &Path, workdir: &Path) -> std::result::Result<(), String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        link.SetPath(&HSTRING::from(exe.to_string_lossy().to_string()))
            .map_err(|e| e.to_string())?;
        link.SetWorkingDirectory(&HSTRING::from(workdir.to_string_lossy().to_string()))
            .map_err(|e| e.to_string())?;
        link.SetDescription(&HSTRING::from("Peramban NekoBrowse"))
            .map_err(|e| e.to_string())?;
        let persist: IPersistFile = link.cast().map_err(|e: Error| e.to_string())?;
        if let Some(parent) = lnk.parent() {
            let _ = fs::create_dir_all(parent);
        }
        persist
            .Save(&HSTRING::from(lnk.to_string_lossy().to_string()), true)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn write_registry(dir: &Path, exe: &Path, uninstaller: &Path) -> bool {
    let key = uninstall_key();
    let mut ok = true;
    ok &= reg_string(&key, "DisplayName", APP_NAME);
    ok &= reg_string(&key, "DisplayVersion", APP_VERSION);
    ok &= reg_string(&key, "Publisher", APP_NAME);
    ok &= reg_string(&key, "InstallLocation", &dir.to_string_lossy());
    ok &= reg_string(&key, "DisplayIcon", &exe.to_string_lossy());
    ok &= reg_string(&key, "UninstallString", &format!("\"{}\"", uninstaller.display()));
    ok &= reg_dword(&key, "EstimatedSize", (APP_BYTES.len() / 1024 + 300) as u32);
    ok &= reg_dword(&key, "NoModify", 1);
    ok &= reg_dword(&key, "NoRepair", 1);
    ok
}

/// Versi NekoBrowse yang sudah terpasang (dibaca dari entri hapus-program).
/// Hanya dianggap ada bila exe-nya benar-benar ada di folder pemasangan.
fn installed_version() -> Option<String> {
    if !install_dir().join("nekobrowse.exe").exists() {
        return None;
    }
    unsafe {
        let path = HSTRING::from(uninstall_key());
        let mut h = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &path, Some(0), KEY_READ, &mut h).0 != 0 {
            return None;
        }
        let name = HSTRING::from("DisplayVersion");
        let mut kind = REG_VALUE_TYPE::default();
        let mut len: u32 = 0;
        let mut out = None;
        if RegQueryValueExW(h, &name, None, Some(&mut kind), None, Some(&mut len)).0 == 0
            && len > 0
        {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(h, &name, None, Some(&mut kind), Some(buf.as_mut_ptr()), Some(&mut len)).0 == 0
            {
                let u16s: Vec<u16> = buf
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                let s = String::from_utf16_lossy(&u16s);
                let s = s.trim_end_matches('\0').trim().to_string();
                if !s.is_empty() {
                    out = Some(s);
                }
            }
        }
        let _ = RegCloseKey(h);
        out
    }
}

fn reg_open(path: &str) -> Option<HKEY> {
    unsafe {
        let path = HSTRING::from(path);
        let mut h = HKEY::default();
        let mut disp = windows::Win32::System::Registry::REG_CREATE_KEY_DISPOSITION(0);
        let err = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &path,
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut h,
            Some(&mut disp),
        );
        (err.0 == 0).then_some(h)
    }
}

fn reg_string(path: &str, name: &str, value: &str) -> bool {
    let Some(h) = reg_open(path) else { return false };
    let name = HSTRING::from(name);
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    let ok = unsafe { RegSetValueExW(h, &name, Some(0), REG_SZ, Some(bytes)) }.0 == 0;
    let _ = unsafe { RegCloseKey(h) };
    ok
}

fn reg_dword(path: &str, name: &str, value: u32) -> bool {
    let Some(h) = reg_open(path) else { return false };
    let name = HSTRING::from(name);
    let bytes = value.to_le_bytes();
    let ok = unsafe { RegSetValueExW(h, &name, Some(0), REG_DWORD, Some(&bytes)) }.0 == 0;
    let _ = unsafe { RegCloseKey(h) };
    ok
}

// --------------------------------------------------------------- penghapusan -

fn uninstall(wipe: bool, core: Option<&ICoreWebView2>) -> std::result::Result<(), String> {
    let dir = install_dir();
    progress(core, 15, "Menghapus shortcut...");
    for lnk in [start_menu_lnk(), desktop_lnk()].into_iter().flatten() {
        let _ = fs::remove_file(lnk);
    }

    progress(core, 35, "Menghapus pendaftaran...");
    unsafe {
        let key = HSTRING::from(uninstall_key());
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &key);
    }

    if wipe {
        progress(core, 50, "Menghapus data dan setelan...");
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let _ = fs::remove_dir_all(PathBuf::from(appdata).join(APP_NAME));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let _ = fs::remove_dir_all(PathBuf::from(local).join(APP_NAME));
        }
    }

    progress(core, 70, "Menghapus berkas...");
    if let Ok(entries) = fs::read_dir(&dir) {
        let me = std::env::current_exe().unwrap_or_default();
        for entry in entries.flatten() {
            let p = entry.path();
            if p == me {
                continue; // diri sendiri: dihapus setelah keluar
            }
            let _ = fs::remove_file(&p);
        }
    }
    progress(core, 100, "Selesai.");
    Ok(())
}

/// Hapus sisa folder setelah proses ini keluar (uninstall.exe terkunci saat berjalan).
/// Memakai PowerShell karena cmd tidak bisa menerima path ber-spasi dengan aman
/// lewat argumen Command Rust (kutip ganda ter-escape jadi literal).
fn schedule_cleanup(dir: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let path = dir.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Start-Sleep -Seconds 2; if (Test-Path -LiteralPath '{}') {{ Remove-Item -LiteralPath '{}' -Recurse -Force }}",
        path, path
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
