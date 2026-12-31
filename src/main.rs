#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod app;
mod assets;
mod bookmarks_io;
mod bridge;
mod crypto;
mod diag;
mod privacy;
mod register;
mod store;
mod update;
mod util;
mod webview;
mod win;

use windows::core::Result;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn main() -> Result<()> {
    // Mode pembersih: dipakai jendela privat/Meteor untuk menghapus folder
    // datanya setelah browser keluar (berkas WebView2 masih terkunci selama
    // proses browser hidup). Tidak membuka jendela sama sekali.
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--cleanup-dir") {
        if let Some(dir) = args.get(i + 1) {
            let dir = std::path::PathBuf::from(dir);
            for _ in 0..30 {
                if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            return Ok(());
        }
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    // Daftarkan browser per-user supaya muncul di Pengaturan > Aplikasi default.
    if let Ok(exe) = std::env::current_exe() {
        register::register_browser(&exe.display().to_string());
    }
    app::App::run()
}
