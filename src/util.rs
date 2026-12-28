//! Small shared helpers: wide strings, ids, time, JSON escaping.

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Short unique id: time + counter, base36-ish.
pub fn new_id() -> String {
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{:x}{:x}", now_ms(), n)
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Truncate a string to at most `n` chars, appending an ellipsis when cut.
pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Case-insensitive check whether `haystack` contains `needle`.
pub fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// How well a history/bookmark entry matches what was typed. Higher wins:
/// a host that starts with the text beats a URL prefix, which beats a title
/// prefix, which beats a mere substring.
pub fn match_score(url: &str, title: &str, text: &str) -> i32 {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return 0;
    }
    let u = url.to_lowercase();
    let ti = title.to_lowercase();
    let host = u
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&u)
        .trim_start_matches("www.")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_string();
    if host.starts_with(&t) {
        100
    } else if u.starts_with(&t) {
        80
    } else if ti.starts_with(&t) {
        60
    } else if u.contains(&t) {
        40
    } else if ti.contains(&t) {
        20
    } else {
        0
    }
}

/// Normalize what the user typed into a navigable URL.
pub fn normalize_url(input: &str, search_template: &str) -> String {
    let t = input.trim();
    if t.is_empty() {
        return "about:blank".into();
    }
    let lower = t.to_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("about:")
        || lower.starts_with("view-source:")
        || lower.starts_with("neko://")
        || lower.starts_with("data:")
        || lower.starts_with("edge:")
    {
        return t.to_string();
    }
    // Looks like a hostname? (contains a dot and no spaces, or localhost)
    let looks_host = !t.contains(' ')
        && (t.contains('.') || lower.starts_with("localhost") || lower.starts_with("127.0.0.1"));
    if looks_host {
        return format!("https://{t}");
    }
    search_template.replace("{q}", &url_encode(t))
}

/// Google Translate wrapper for a page, same endpoint family as the original.
pub fn translate_url(page_url: &str, target: &str) -> String {
    let target = if target.trim().is_empty() { "id" } else { target.trim() };
    // translate.google.com/translate?u=... was retired; the translate.goog
    // subdomain proxy is still served: en.wikipedia.org -> en-wikipedia-org.translate.goog
    if let Some(rest) = page_url
        .strip_prefix("https://")
        .or_else(|| page_url.strip_prefix("http://"))
    {
        let (host, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        if !host.contains(':') && host.contains('.') {
            let proxy: String = host
                .chars()
                .flat_map(|c| match c {
                    '.' => vec!['-'],
                    '-' => vec!['-', '-'],
                    c => vec![c],
                })
                .collect();
            let sep = if path.contains('?') { '&' } else { '?' };
            return format!(
                "https://{}.translate.goog{}{}_x_tr_sl=auto&_x_tr_tl={}&_x_tr_hl={}",
                proxy.to_lowercase(),
                path,
                sep,
                target,
                target
            );
        }
    }
    format!(
        "https://translate.google.com/translate?sl=auto&tl={}&u={}",
        url_encode(target),
        url_encode(page_url)
    )
}

/// Glob match where '*' matches any run of characters.
fn wildcard(pat: &str, text: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == text;
    }
    let mut pos = 0;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let rest = text.get(pos..).unwrap_or("");
        if i == 0 {
            if !rest.starts_with(part) {
                return false;
            }
            pos += part.len();
        } else if i == parts.len() - 1 {
            if !rest.ends_with(part) {
                return false;
            }
            pos = text.len();
        } else if let Some(idx) = rest.find(part) {
            pos += idx + part.len();
        } else {
            return false;
        }
    }
    true
}

/// Chrome-style match pattern test ("*://*.example.com/*"), used by the
/// user-script extension shim.
pub fn match_pattern(url: &str, pattern: &str) -> bool {
    let Some((p_scheme, rest)) = pattern.split_once("://") else {
        return false;
    };
    let (p_host, p_path) = match rest.split_once('/') {
        Some((h, p)) => (h, p),
        None => (rest, ""),
    };
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    let host = host_port.split(':').next().unwrap_or(host_port);
    // Patterns may carry a port too - compare hosts only.
    let p_host = p_host.split(':').next().unwrap_or(p_host);
    let scheme_ok = p_scheme == "*" || p_scheme.eq_ignore_ascii_case(scheme);
    let host_ok = if p_host == "*" {
        true
    } else if let Some(suffix) = p_host.strip_prefix("*.") {
        host.eq_ignore_ascii_case(suffix)
            || host.to_ascii_lowercase().ends_with(&format!(".{}", suffix.to_ascii_lowercase()))
    } else {
        host.eq_ignore_ascii_case(p_host)
    };
    let path_ok = p_path.is_empty() || p_path == "*" || wildcard(p_path, path);
    scheme_ok && host_ok && path_ok
}

/// (name, @match patterns) from a userscript header.
pub fn userscript_meta(code: &str) -> (Option<String>, Vec<String>) {
    let mut name = None;
    let mut matches = Vec::new();
    for line in code.lines().take(40) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with("//") {
            break;
        }
        let body = line.trim_start_matches('/').trim();
        if let Some(v) = body.strip_prefix("@name") {
            name = Some(v.trim().to_string());
        } else if let Some(v) = body.strip_prefix("@match") {
            let v = v.trim();
            if !v.is_empty() {
                matches.push(v.to_string());
            }
        }
    }
    (name, matches)
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Extract the origin (scheme://host[:port]) of a URL, roughly.
pub fn origin_of(url: &str) -> String {
    if let Some(pos) = url.find("://") {
        let rest = &url[pos + 3..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        return format!("{}{}", &url[..pos + 3], &rest[..end]).to_lowercase();
    }
    String::new()
}

pub fn host_of(url: &str) -> String {
    let o = origin_of(url);
    o.split("://").nth(1).unwrap_or("").split(':').next().unwrap_or("").to_string()
}

/// Standard base64 with padding, for data: URLs.
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// One credential row parsed out of an exported password CSV.
#[derive(Debug, PartialEq)]
pub struct PasswordEntry {
    pub origin: String,
    pub username: String,
    pub password: String,
}

/// Split CSV text into records following RFC 4180 (quotes, doubled quotes,
/// embedded commas and newlines).
fn csv_records(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => in_quotes = true,
            ',' => record.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records.retain(|r| r.iter().any(|f| !f.trim().is_empty()));
    records
}

/// Parse a password export (Chrome/Edge `name,url,username,password`,
/// Firefox `url,username,password`, or headerless variants). Only rows with a
/// usable origin, username and password are kept.
pub fn parse_password_csv(text: &str) -> Vec<PasswordEntry> {
    let mut records = csv_records(text).into_iter();
    let Some(first) = records.next() else { return Vec::new() };
    let lower: Vec<String> = first.iter().map(|f| f.trim().to_ascii_lowercase()).collect();
    let find = |names: &[&str]| lower.iter().position(|f| names.contains(&f.as_str()));
    let header = find(&["password", "login_password"]).is_some();
    let indexes = if header {
        match (
            find(&["url", "origin", "login_uri", "website"]),
            find(&["username", "login_username", "user", "login"]),
            find(&["password", "login_password"]),
        ) {
            (Some(url), Some(user), Some(pass)) => (url, user, pass),
            _ => return Vec::new(),
        }
    } else {
        match first.len() {
            4 => (1, 2, 3),
            3 => (0, 1, 2),
            _ => return Vec::new(),
        }
    };
    let mut entries = Vec::new();
    let mut push = |fields: &[String]| {
        let get = |i: usize| fields.get(i).map(|s| s.trim()).unwrap_or("");
        let origin = origin_of(get(indexes.0));
        let username = get(indexes.1);
        let password = get(indexes.2);
        if origin.is_empty() || username.is_empty() || password.is_empty() {
            return;
        }
        entries.push(PasswordEntry {
            origin,
            username: username.to_string(),
            password: password.to_string(),
        });
    };
    if !header {
        push(&first);
    }
    for record in records {
        push(&record);
    }
    entries
}

/// JavaScript that fills the first empty password form on the page with a
/// saved credential (only fields the user has not typed into yet).
pub fn autofill_script(username: &str, password: &str) -> String {
    let u = serde_json::to_string(username).unwrap_or_else(|_| "\"\"".into());
    let p = serde_json::to_string(password).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const u = {u}, p = {p};
  const pw = document.querySelector('input[type="password"]');
  if (!pw || pw.value) return;
  const form = pw.form || document;
  const user = form.querySelector('input[type="email"], input[type="text"], input:not([type])');
  if (user && !user.value) {{
    user.value = u;
    user.dispatchEvent(new Event('input', {{ bubbles: true }}));
  }}
  pw.value = p;
  pw.dispatchEvent(new Event('input', {{ bubbles: true }}));
}})();"#
    )
}

/// Tabs that may be put to sleep: idle long enough, still owning a webview,
/// not private, not already suspended, and not the active one.
pub fn sleep_candidates(
    tabs: &[(String, u64, bool, bool, bool, bool)],
    active: Option<&str>,
    now: u64,
    minutes: u64,
) -> Vec<String> {
    if minutes == 0 {
        return Vec::new();
    }
    let idle_ms = minutes * 60_000;
    tabs.iter()
        .filter(|(id, last_used, has_view, private, suspended, busy)| {
            *has_view
                && !*private
                && !*suspended
                && !*busy
                && Some(id.as_str()) != active
                && now.saturating_sub(*last_used) > idle_ms
        })
        .map(|(id, ..)| id.clone())
        .collect()
}

/// Nama file yang aman dari judul halaman: huruf/angka dipertahankan, spasi
/// dan pemisah umum jadi tanda hubung, karakter lain dibuang, maks 60 karakter.
pub fn file_slug(title: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    for c in title.chars() {
        if n >= 60 {
            break;
        }
        if c.is_alphanumeric() {
            out.push(c);
            n += 1;
        } else if matches!(c, ' ' | '-' | '_' | '.' | '/' | '\\') && !out.ends_with('-') {
            out.push('-');
            n += 1;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "halaman".into() } else { out }
}

#[cfg(test)]
mod tests {
    #[test]
    fn match_score_prefers_host_prefix() {
        assert_eq!(match_score("https://github.com/a/b", "Repo", "git"), 100);
        assert_eq!(match_score("https://www.google.com/", "Google", "goo"), 100);
        assert!(match_score("https://news.ycombinator.com/", "Hacker News", "hacker") >= 60);
        assert!(match_score("https://a.com/x", "Some title", "some") >= 20);
        assert_eq!(match_score("https://a.com/x", "T", "zzz"), 0);
        assert_eq!(match_score("https://a.com/x", "T", "  "), 0);
        // A host prefix beats a title prefix.
        assert!(match_score("https://rust-lang.org/", "Rust", "rust") > match_score("https://x.com/", "Rust docs", "rust"));
    }

    #[test]
    fn file_slug_makes_safe_names() {
        assert_eq!(file_slug("Hello, World!"), "Hello-World");
        assert_eq!(file_slug(""), "halaman");
        assert_eq!(file_slug("a/b:c?d"), "a-bcd");
        assert_eq!(file_slug("--x--"), "x");
        assert!(file_slug(&"x".repeat(200)).chars().count() <= 60);
    }

    #[test]
    fn match_pattern_handles_wildcards() {
        assert!(match_pattern("https://example.com/a", "*://*/*"));
        assert!(match_pattern("https://sub.example.com/a", "*://*.example.com/*"));
        assert!(!match_pattern("https://sub.example.com/a", "https://example.com/*"));
        assert!(match_pattern("https://example.com/x/y", "https://example.com/x/*"));
        assert!(!match_pattern("http://example.com/a", "https://example.com/*"));
        assert!(match_pattern("http://127.0.0.1:8765/us.html", "http://127.0.0.1:8765/*"));
    }

    #[test]
    fn userscript_meta_reads_header() {
        let (name, matches) = userscript_meta(
            "// ==UserScript==\n// @name Test\n// @match *://*/*\n// ==/UserScript==\nconsole.log(1)",
        );
        assert_eq!(name.as_deref(), Some("Test"));
        assert_eq!(matches, vec!["*://*/*".to_string()]);
    }

    #[test]
    fn translate_url_uses_translate_goog_proxy() {
        assert_eq!(
            translate_url("https://en.wikipedia.org/wiki/Web_browser?x=1", "id"),
            "https://en-wikipedia-org.translate.goog/wiki/Web_browser?x=1&_x_tr_sl=auto&_x_tr_tl=id&_x_tr_hl=id"
        );
        assert_eq!(
            translate_url("https://my-site.example.com/a", "es"),
            "https://my--site-example-com.translate.goog/a?_x_tr_sl=auto&_x_tr_tl=es&_x_tr_hl=es"
        );
        assert!(translate_url("https://x.test", "").contains("tl=id"));
        assert!(translate_url("file:///C:/a.html", "id").contains("translate.google.com"));
    }

    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0, 0, 0]), "AAAA");
    }

    #[test]
    fn html_escape_handles_quotes_and_amp() {
        assert_eq!(html_escape("<a href=\"x\">&</a>"), "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;");
    }

    #[test]
    fn password_csv_parses_chrome_export_with_quoted_fields() {
        let csv = "name,url,username,password\n\
                   \"GitHub, Inc.\",https://github.com/login,jane@example.com,\"s3cr3t,\"\"quoted\"\"\"\n\
                   Edge,https://login.microsoftonline.com/oauth2,jane@example.com,hunter2\n\
                   broken,not a url,,pw\n";
        let got = parse_password_csv(csv);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].origin, "https://github.com");
        assert_eq!(got[0].username, "jane@example.com");
        assert_eq!(got[0].password, "s3cr3t,\"quoted\"");
        assert_eq!(got[1].origin, "https://login.microsoftonline.com");
    }

    #[test]
    fn password_csv_parses_headerless_firefox_style() {
        let got = parse_password_csv("https://mail.example.org/inbox,me@example.org,pw1\nhttp://local.test:8080,x,y\n");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].origin, "https://mail.example.org");
        assert_eq!(got[1].origin, "http://local.test:8080");
        assert_eq!(got[1].username, "x");
    }

    #[test]
    fn password_csv_rejects_junk() {
        assert!(parse_password_csv("").is_empty());
        assert!(parse_password_csv("username,password\njane,pw\n").is_empty());
        assert!(parse_password_csv("a,b\n1,2\n").is_empty());
    }

    #[test]
    fn autofill_script_escapes_values_and_braces() {
        let js = autofill_script("ja\"ne", "p\\w\n1");
        assert!(js.contains(r#"const u = "ja\"ne", p = "p\\w\n1";"#), "{js}");
        assert!(js.contains("{ bubbles: true }"), "{js}");
        assert!(js.starts_with("(() => {") && js.ends_with("})();"), "{js}");
    }
}

#[cfg(test)]
mod sleep_tests {
    use super::sleep_candidates;

    fn entry(id: &str, last: u64, view: bool, private: bool, suspended: bool) -> (String, u64, bool, bool, bool, bool) {
        (id.to_string(), last, view, private, suspended, false)
    }

    #[test]
    fn sleep_candidates_skip_active_private_viewless_suspended_and_fresh() {
        let now = 10_000_000;
        let tabs = vec![
            entry("idle", now - 120_000, true, false, false),
            entry("active", now - 120_000, true, false, false),
            entry("private", now - 120_000, true, true, false),
            entry("viewless", now - 120_000, false, false, false),
            entry("sleeping", now - 120_000, true, false, true),
            entry("fresh", now - 1_000, true, false, false),
            ("busy".to_string(), now - 120_000, true, false, false, true),
        ];
        assert_eq!(sleep_candidates(&tabs, Some("active"), now, 1), vec!["idle".to_string()]);
    }

    #[test]
    fn sleep_candidates_respect_the_idle_window_and_disabled_setting() {
        let now = 10_000_000;
        let tabs = vec![entry("a", now - 59_000, true, false, false)];
        assert!(sleep_candidates(&tabs, None, now, 1).is_empty());
        assert!(sleep_candidates(&tabs, None, now, 0).is_empty());
        assert_eq!(sleep_candidates(&tabs, None, now + 2_000, 1), vec!["a".to_string()]);
    }
}
