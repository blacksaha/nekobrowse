//! Embedded UI assets. The HTML/CSS/JS of the chrome and internal pages are
//! compiled into the binary and materialized into the cache dir at startup,
//! so the app is a single self-contained executable.

use std::fs;
use std::path::Path;

const FILES: &[(&str, &str)] = &[
    ("index.html", include_str!("../ui/index.html")),
    ("app.css", include_str!("../ui/app.css")),
    ("app.js", include_str!("../ui/app.js")),
    ("internal/neko.css", include_str!("../ui/internal/neko.css")),
    ("internal/home.html", include_str!("../ui/internal/home.html")),
    ("internal/404.html", include_str!("../ui/internal/404.html")),
    ("internal/error.html", include_str!("../ui/internal/error.html")),
    ("internal/error.js", include_str!("../ui/internal/error.js")),
    ("internal/reader.js", include_str!("../ui/internal/reader.js")),
    ("internal/home.js", include_str!("../ui/internal/home.js")),
    ("internal/err404.js", include_str!("../ui/internal/err404.js")),
    ("internal/memory.html", include_str!("../ui/internal/memory.html")),
    ("internal/memory.js", include_str!("../ui/internal/memory.js")),
    ("internal/extensions.html", include_str!("../ui/internal/extensions.html")),
    ("internal/extensions.js", include_str!("../ui/internal/extensions.js")),
    ("internal/settings.html", include_str!("../ui/internal/settings.html")),
    ("internal/settings.js", include_str!("../ui/internal/settings.js")),
];

/// Ambil isi aset UI yang di-embed berdasarkan nama (mis. "internal/reader.js").
pub fn get(name: &str) -> Option<&'static str> {
    FILES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

pub fn write_ui(dir: &Path) -> std::io::Result<()> {
    for (name, content) in FILES {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let changed = fs::read_to_string(&path)
            .map(|existing| existing != *content)
            .unwrap_or(true);
        if changed {
            fs::write(&path, content)?;
        }
    }
    Ok(())
}
