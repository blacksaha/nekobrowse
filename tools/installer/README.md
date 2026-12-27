# Pemasang NekoBrowse (Rust)

Installer resmi NekoBrowse: satu exe kecil berbasis Rust dengan UI WebView2
(HTML/CSS), bukan skrip Inno Setup.

## Cara pakai installer

- Klik dua kali `NekoBrowse-Setup-1.0.0-rust.exe`.
- Memasang per pengguna (tanpa admin) ke `%LOCALAPPDATA%\Programs\NekoBrowse`.
- Membuat shortcut Start menu + desktop (opsional), entri "Aplikasi & fitur",
  dan langsung membuka NekoBrowse bila dicentang.
- Menjalankan `uninstall.exe --uninstall` (atau lewat Aplikasi & fitur) untuk
  menghapus; opsi "hapus data profil" membersihkan bookmark, setelan, cache.

## Mode senyap (untuk uji otomatis)

```
nekobrowse-setup.exe --silent [--desktop] [--launch]
nekobrowse-setup.exe --silent --uninstall [--wipe]
```

## Variabel lingkungan khusus pengujian

| Variabel | Fungsi |
| --- | --- |
| `NEKO_SETUP_DIR` | Folder pemasangan pengganti |
| `NEKO_SETUP_LNK` | Folder shortcut pengganti |
| `NEKO_SETUP_REG` | Kunci registri uninstall pengganti |

## Build

```
tools\installer\build.bat build --release
```

Hasil: `target\release\nekobrowse-setup.exe` (ikon NekoBrowse ditanam via
`build.rs` + `assets/icon.rc`). Installer menyertakan `target\release\nekobrowse.exe`
hasil build aplikasi utama, jadi build aplikasi dulu.
