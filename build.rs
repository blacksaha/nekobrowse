
/// Cari rc.exe di PATH, juga saat PATH berbentuk MSYS ("/d/craftools/bin")
/// karena build dirun dari git-bash.
fn find_rc() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    let path = path.to_string_lossy().to_string();
    let sep = if path.contains(';') { ';' } else { ':' };
    for raw in path.split(sep) {
        if raw.is_empty() {
            continue;
        }
        let dir = windows_path(raw);
        for name in ["rc.exe", "rc"] {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// "/d/craftools/bin" -> "D:\\craftools\\bin"; path lain dibiarkan.
fn windows_path(p: &str) -> std::path::PathBuf {
    let b = p.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
        let drive = (b[1] as char).to_ascii_uppercase();
        return std::path::PathBuf::from(format!("{}:\\{}", drive, p[3..].replace('/', "\\")));
    }
    std::path::PathBuf::from(p)
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.rc");
    println!("cargo:rerun-if-changed=assets/favicon.ico");
    let out = std::env::var("OUT_DIR").unwrap();
    let res = std::path::Path::new(&out).join("nekobrowse.res");
    let rc = find_rc();
    let ok = rc
        .as_ref()
        .map(|rc| {
            std::process::Command::new(rc)
                .args(["/nologo", "/fo", &res.display().to_string(), "assets/icon.rc"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg={}", res.display());
    } else {
        println!("cargo:warning=rc.exe tidak tersedia; ikon exe dilewati");
    }
}
