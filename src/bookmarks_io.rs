//! Netscape bookmark file format (HTML) - import/export.
//! Kept free of Win32 so it can be unit-tested anywhere.

/// One bookmark entry: (title, url, folder).
pub type Entry = (String, String, String);

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&#39;", '\''),
            ("&apos;", '\''),
        ]
        .iter()
        .find_map(|(pat, ch)| rest.strip_prefix(pat).map(|r| (*ch, r)));
        match decoded {
            Some((ch, r)) => {
                out.push(ch);
                rest = r;
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let i = line.find(&key)? + key.len();
    let j = line[i..].find('"')? + i;
    Some(&line[i..j])
}

/// Parse a Netscape bookmark export into (title, url, folder) entries.
/// Folder names are tracked from `<H3>` headings; nested folders are
/// joined with `/`.
pub fn parse_netscape(html: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    for raw in html.lines() {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("<dt><h3") || lower.starts_with("<h3") {
            let name = match lower.find("</h3>") {
                Some(k) => {
                    let before = &line[..k];
                    before[before.rfind('>').map(|i| i + 1).unwrap_or(0)..].trim()
                }
                None => "",
            };
            folders.push(decode_entities(name));
            continue;
        }
        if lower.starts_with("</dl>") {
            folders.pop();
            continue;
        }
        if lower.starts_with("<dt><a") || lower.starts_with("<a ") {
            let Some(href) = attr(line, "href").or_else(|| attr(line, "HREF")) else { continue };
            // Text after the tag's own '>' and before the closing </A>.
            let title = match lower.find("</a>") {
                Some(k) => {
                    let before = &line[..k];
                    before[before.rfind('>').map(|i| i + 1).unwrap_or(0)..].trim()
                }
                None => "",
            };
            let url = decode_entities(href).trim().to_string();
            if url.is_empty() {
                continue;
            }
            let title = decode_entities(title.trim());
            out.push((
                if title.is_empty() { url.clone() } else { title },
                url,
                folders.join("/"),
            ));
        }
    }
    out
}

/// Parse the `Bookmarks` JSON file that Chrome and Edge keep inside their
/// profile folders (`User Data/<profil>/Bookmarks`).
///
/// Shape: `{"roots": {"bookmark_bar": node, "other": node, "synced": node}}`,
/// every node is a folder (`children`) or a url (`url`). Unknown fields are
/// ignored; folders are flattened to `Root/Sub` names like the HTML import.
pub fn parse_chrome_json(text: &str) -> Option<Vec<Entry>> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let roots = v.get("roots")?.as_object()?;
    let mut out = Vec::new();
    for (key, root) in roots {
        let folder = match key.as_str() {
            "bookmark_bar" => "Bar bookmark",
            "other" => "Bookmark lain",
            "synced" => "Tersinkron",
            other => other,
        };
        // Nama root ("Bookmarks bar") sudah diwakili label folder di atas,
        // jadi anak-anaknya dijalan langsung agar tidak jadi "Bar/Bookmarks bar".
        match root.get("children").and_then(|c| c.as_array()) {
            Some(children) => {
                for c in children {
                    walk_chrome(c, folder, &mut out);
                }
            }
            None => walk_chrome(root, folder, &mut out),
        }
    }
    Some(out)
}

fn walk_chrome(node: &serde_json::Value, folder: &str, out: &mut Vec<Entry>) {
    let Some(obj) = node.as_object() else { return };
    match obj.get("type").and_then(|t| t.as_str()) {
        Some("url") => {
            let url = obj.get("url").and_then(|u| u.as_str()).unwrap_or("").trim();
            if url.is_empty() {
                return;
            }
            let name = obj
                .get("name")
                .and_then(|n| n.as_str())
                .filter(|n| !n.trim().is_empty())
                .unwrap_or(url);
            out.push((name.to_string(), url.to_string(), folder.to_string()));
        }
        Some("folder") => {
            let name = obj.get("name").and_then(|n| n.as_str()).unwrap_or("").trim();
            let sub = if name.is_empty() {
                folder.to_string()
            } else if folder.is_empty() {
                name.to_string()
            } else {
                format!("{folder}/{name}")
            };
            if let Some(children) = obj.get("children").and_then(|c| c.as_array()) {
                for c in children {
                    walk_chrome(c, &sub, out);
                }
            }
        }
        _ => {}
    }
}

/// Isi berkas impor: JSON profil Chrome/Edge atau HTML Netscape.
pub fn parse_any(text: &str) -> Vec<Entry> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        parse_chrome_json(t).unwrap_or_default()
    } else {
        parse_netscape(t)
    }
}

/// Serialize entries to the Netscape bookmark file format.
pub fn to_netscape(entries: &[Entry]) -> String {
    let mut s = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <!-- This is an automatically generated file.\n\
         \x20    It will be read and overwritten.\n\
         \x20    DO NOT EDIT! -->\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n\
         <H1>Bookmarks</H1>\n\
         <DL><p>\n",
    );
    for (title, url, folder) in entries {
        if !folder.is_empty() {
            s.push_str(&format!("    <DT><H3>{}</H3>\n", escape(folder)));
        }
        s.push_str(&format!(
            "    <DT><A HREF=\"{}\">{}</A>\n",
            escape(url),
            escape(title)
        ));
    }
    s.push_str("</DL><p>\n");
    s
}

/// Merge imported entries into existing bookmarks (dedupe by url).
/// Returns (added, skipped).
pub fn merge_urls(existing: &[String], incoming: &[String]) -> (usize, usize) {
    let mut seen: Vec<&str> = existing.iter().map(|s| s.as_str()).collect();
    let mut added = 0;
    let mut skipped = 0;
    for url in incoming {
        if seen.iter().any(|u| *u == url.as_str()) {
            skipped += 1;
        } else {
            seen.push(url.as_str());
            added += 1;
        }
    }
    (added, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1700" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><A HREF="https://duckduckgo.com/" ADD_DATE="1701">DuckDuckGo</A>
        <DT><H3 ADD_DATE="1702">Dev</H3>
        <DL><p>
            <DT><A HREF="https://developer.mozilla.org/?a=1&amp;b=2">MDN &amp; Docs</A>
            <DT><A HREF="https://regex101.com/">Regex101</A>
        </DL><p>
        <DT><A HREF="https://example.com/">Example &lt;Site&gt;</A>
    </DL><p>
</DL><p>
"#;

    #[test]
    fn parses_folders_urls_and_entities() {
        let items = parse_netscape(SAMPLE);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].0, "DuckDuckGo");
        assert_eq!(items[0].1, "https://duckduckgo.com/");
        assert_eq!(items[0].2, "Bookmarks bar");
        assert_eq!(items[1].2, "Bookmarks bar/Dev");
        assert_eq!(items[1].1, "https://developer.mozilla.org/?a=1&b=2");
        assert_eq!(items[1].0, "MDN & Docs");
        assert_eq!(items[3].0, "Example <Site>");
        assert_eq!(items[3].2, "Bookmarks bar");
    }

    #[test]
    fn round_trips() {
        let items = parse_netscape(SAMPLE);
        let html = to_netscape(&items);
        let again = parse_netscape(&html);
        assert_eq!(items.len(), again.len());
        for (a, b) in items.iter().zip(again.iter()) {
            assert_eq!(a.0, b.0);
            assert_eq!(a.1, b.1);
        }
    }

    #[test]
    fn ignores_garbage_and_empty_hrefs() {
        let html = "<DL><p>\n<DT><A HREF=\"\">empty</A>\nnot a bookmark\n</DL><p>";
        assert!(parse_netscape(html).is_empty());
    }

    #[test]
    fn parses_chrome_profile_json() {
        let json = r#"{"checksum":"x","roots":{"bookmark_bar":{"type":"folder","name":"Bookmarks bar","children":[
            {"type":"url","name":"Chrome Bookmark","url":"https://chrome.test/"},
            {"type":"folder","name":"Dev","children":[{"type":"url","name":"Rust","url":"https://rust-lang.org/"}]}]},
            "other":{"type":"folder","name":"Other bookmarks","children":[{"type":"url","name":"","url":"https://noname.test/"}]},
            "synced":{"type":"folder","name":"Mobile bookmarks","children":[]}}}"#;
        let items = parse_chrome_json(json).unwrap();
        assert_eq!(items.len(), 3);
        assert!(items.iter().any(|i| i.0 == "Chrome Bookmark" && i.1 == "https://chrome.test/" && i.2 == "Bar bookmark"));
        assert!(items.iter().any(|i| i.0 == "Rust" && i.2 == "Bar bookmark/Dev"));
        // Nama kosong memakai URL sebagai judul.
        assert!(items.iter().any(|i| i.0 == "https://noname.test/"));
    }

    #[test]
    fn parse_any_detects_json_and_html() {
        let chrome = r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"A","url":"https://a.test/"}]}}}"#;
        assert_eq!(parse_any(chrome).len(), 1);
        let html = "<DL><p>\n<DT><A HREF=\"https://h.test/\">H</A>\n</DL><p>";
        assert_eq!(parse_any(html).len(), 1);
        assert!(parse_any("bukan keduanya").is_empty());
    }

    #[test]
    fn merge_dedupes_by_url() {
        let existing = vec!["https://a/".to_string(), "https://b/".to_string()];
        let incoming = vec!["https://b/".to_string(), "https://c/".to_string(), "https://c/".to_string()];
        assert_eq!(merge_urls(&existing, &incoming), (1, 2));
    }
}
