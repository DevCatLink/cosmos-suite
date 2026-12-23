//! Browser bookmarks as HTML files every browser can import. Passwords and history are not touched:
//! they come back by signing in to the browser.

use std::path::Path;
use serde_json::Value;
use crate::sys;

const BROWSERS: &[(&str, &str, &str)] = &[("Chrome", "LOCALAPPDATA", r"Google\Chrome\User Data"), ("Edge", "LOCALAPPDATA", r"Microsoft\Edge\User Data"),
    ("Brave", "LOCALAPPDATA", r"BraveSoftware\Brave-Browser\User Data"), ("Vivaldi", "LOCALAPPDATA", r"Vivaldi\User Data"), ("Opera", "APPDATA", r"Opera Software\Opera Stable")];

pub fn collect() -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    for (name, var, dir) in BROWSERS {
        let base = sys::env_dir(var).join(dir);
        let mut profiles = vec![(String::new(), base.clone())];
        profiles.extend(sys::list(&base).unwrap_or_default().iter().filter(|e| e.is_dir()).map(|e| (format!(" ({})", e.name.to_string_lossy()), base.join(&e.name))));
        for (p, d) in profiles { if let Some(h) = html(&d.join("Bookmarks")) { out.push((format!("Browser bookmarks\\{name}{p}.html"), h.into_bytes())); } }
    }
    out
}

fn html(p: &Path) -> Option<String> { convert(&serde_json::from_slice(&std::fs::read(p).ok()?).ok()?) }

fn convert(v: &Value) -> Option<String> {
    let mut s = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n");
    let mut n = 0;
    for r in v.get("roots")?.as_object()?.values() { node(r, &mut s, &mut n, 0); }
    s.push_str("</DL><p>\n");
    (n > 0).then_some(s)
}
fn node(v: &Value, s: &mut String, n: &mut usize, depth: usize) {
    let esc = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    match v.get("type").and_then(Value::as_str) {
        Some("url") => { *n += 1; s.push_str(&format!("<DT><A HREF=\"{}\">{}</A>\n", esc("url"), esc("name"))); }
        Some("folder") if depth < 60 => if let Some(c) = v.get("children").and_then(Value::as_array).filter(|c| !c.is_empty()) {
            s.push_str(&format!("<DT><H3>{}</H3>\n<DL><p>\n", esc("name")));
            for x in c { node(x, s, n, depth + 1); }
            s.push_str("</DL><p>\n");
        },
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bookmarks_become_html() {
        let v = serde_json::json!({"roots":{"bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"A & B","url":"https://x.y/?a=1&b=2"}]},"other":{"type":"folder","name":"O","children":[]}}});
        let h = super::convert(&v).unwrap();
        assert!(h.contains("<A HREF=\"https://x.y/?a=1&amp;b=2\">A &amp; B</A>") && !h.contains(">O<"));
    }
}
