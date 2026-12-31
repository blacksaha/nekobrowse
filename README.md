# NekoBrowse

Peramban ringan untuk Windows, dibangun dengan Rust + WebView2. Ringan di memori,
tab bisa "tidur" saat tidak dipakai, dan dilengkapi fitur privasi bawaan.

## Unduh dan pasang

Unduh installer terbaru dari halaman rilis:
**https://github.com/blacksaha/nekobrowse/releases/latest**

Jalankan `NekoBrowse-Setup-1.2.0-x64.exe`. Pemasangan per pengguna (tanpa admin) ke
`%LOCALAPPDATA%\Programs\NekoBrowse`, lengkap dengan shortcut dan entri
"Aplikasi & fitur". Butuh WebView2 Runtime (sudah tersedia di Windows 10/11 modern).

## Pembaruan

Installer mendeteksi versi lama (lewat entri "Aplikasi & fitur") dan menawarkan
pembaruan, bukan pemasangan kedua: satu instalasi ditimpa, data di
`%LOCALAPPDATA%\NekoBrowse` tetap aman. Di dalam peramban, menu **Cek pembaruan**
membaca manifest `update.json` (repo ini): bila ada versi lebih baru, berkas diunduh,
hash SHA-256 diverifikasi, lalu ditukar otomatis saat NekoBrowse dibuka ulang.

## Fitur

- Tab tidur otomatis (hemat memori) dengan pemulihan mulus
- Tab Meteor: jendela privat yang menutup sendiri (5-60 menit) dan menghapus riwayat, cookie, serta folder datanya
- Mode baca (reader view) untuk artikel, dengan pengatur ukuran teks
- Unduhan bisa dijeda dan dilanjutkan
- Anti-fingerprinting (canvas/GPU/hardware) dengan mode ketat opsional
- Blokir cookie pihak ketiga
- Bookmark (HTML/JSON, impor dari profil Chrome/Edge)
- Ekspor halaman ke PDF dan tangkapan PNG
- Pengelola kata sandi lokal (DPAPI)
- Halaman setelan internal, tema, dan pendaftaran browser default
- Installer Rust dengan UI WebView2 (pasang/hapus, shortcut, entri Aplikasi & fitur)
- Cek pembaruan dari menu: manifest JSON + verifikasi SHA-256, dipasang saat dibuka ulang

## Build

```bat
tools\build.bat build --release
tools\build.bat test --release
```

Installer:

```bat
tools\installer\build.bat build --release
```

Hasil: `target\release\nekobrowse.exe` dan `target\release\nekobrowse-setup.exe`.

## Struktur

| Path | Isi |
| --- | --- |
| `src/` | Inti peramban (Rust): jendela, webview, tab, jembatan UI, privasi |
| `ui/` | Antarmuka (HTML/CSS/JS) |
| `tools/installer/` | Pemasang Rust dengan UI WebView2 |
| `replica/` | Catatan rekayasa ulang dan matriks paritas fitur |
| `assets/` | Ikon aplikasi |

## Persyaratan

Windows 10/11, WebView2 Runtime, Rust (MSVC toolchain) untuk build.
