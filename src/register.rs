//! Pendaftaran NekoBrowse sebagai browser di HKCU (tanpa admin) agar muncul
//! di Pengaturan > Aplikasi > Aplikasi default Windows.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};

fn set(root: HKEY, path: &str, name: &str, value: &str) -> bool {
    let path = HSTRING::from(path);
    let mut h = HKEY::default();
    let mut disp = windows::Win32::System::Registry::REG_CREATE_KEY_DISPOSITION(0);
    let err = unsafe {
        RegCreateKeyExW(
            root,
            &path,
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut h,
            Some(&mut disp),
        )
    };
    if err.0 != 0 {
        return false;
    }
    let name = HSTRING::from(name);
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes =
        unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    let ok = unsafe { RegSetValueExW(h, &name, Some(0), REG_SZ, Some(bytes)) }.0 == 0;
    let _ = unsafe { RegCloseKey(h) };
    ok
}

/// Tulis kunci registri browser per-user. Windows tetap meminta pengguna
/// memilih NekoBrowse di Pengaturan, tapi tanpa ini browser tidak muncul
/// sama sekali di daftar pilihan.
pub fn register_browser(exe: &str) -> bool {
    let icon = format!("{exe},0");
    let app = "Software\\Clients\\StartMenuInternet\\NekoBrowse";
    let caps = format!("{app}\\Capabilities");
    let prog = "Software\\Classes\\NekoBrowseHTML";
    let mut ok = true;
    ok &= set(HKEY_CURRENT_USER, app, "", "NekoBrowse");
    ok &= set(HKEY_CURRENT_USER, &caps, "ApplicationName", "NekoBrowse");
    ok &= set(HKEY_CURRENT_USER, &caps, "ApplicationDescription", "Browser ringan dan privat");
    ok &= set(HKEY_CURRENT_USER, &caps, "ApplicationIcon", &icon);
    ok &= set(HKEY_CURRENT_USER, &format!("{caps}\\URLAssociations"), "http", "NekoBrowseHTML");
    ok &= set(HKEY_CURRENT_USER, &format!("{caps}\\URLAssociations"), "https", "NekoBrowseHTML");
    ok &= set(HKEY_CURRENT_USER, &format!("{caps}\\FileAssociations"), ".html", "NekoBrowseHTML");
    ok &= set(HKEY_CURRENT_USER, &format!("{caps}\\FileAssociations"), ".htm", "NekoBrowseHTML");
    ok &= set(HKEY_CURRENT_USER, &format!("{app}\\shell\\open\\command"), "", &format!("\"{exe}\""));
    ok &= set(HKEY_CURRENT_USER, &format!("{app}\\DefaultIcon"), "", &icon);
    ok &= set(HKEY_CURRENT_USER, prog, "", "NekoBrowse HTML Document");
    ok &= set(HKEY_CURRENT_USER, &format!("{prog}\\shell\\open\\command"), "", &format!("\"{exe}\" \"%1\""));
    ok &= set(HKEY_CURRENT_USER, &format!("{prog}\\DefaultIcon"), "", &icon);
    ok &= set(
        HKEY_CURRENT_USER,
        "Software\\RegisteredApplications",
        "NekoBrowse",
        &caps,
    );
    ok
}
