//! The GameStream HTTP API answers with tiny flat XML documents
//! (`<root status_code="200"><hostname>PC</hostname>…</root>`). This is just enough XML for them.

/// First `<name>…</name>` value (unescaped), None when absent.
pub fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)? + s;
    Some(unescape(xml[s..e].trim()))
}

/// Every `<name>…</name>` block (raw inner text), e.g. each `<App>` of the app list.
pub fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let mut out = vec![];
    let mut rest = xml;
    while let Some(s) = rest.find(&open) {
        let body = &rest[s + open.len()..];
        let Some(e) = body.find(&close) else { break };
        out.push(&body[..e]);
        rest = &body[e + close.len()..];
    }
    out
}

/// Value of an attribute on the `<root …>` element.
fn root_attr(xml: &str, attr: &str) -> Option<String> {
    let s = xml.find("<root")?;
    let end = xml[s..].find('>')? + s;
    let head = &xml[s..end];
    let key = format!("{attr}=\"");
    let a = head.find(&key)? + key.len();
    let b = head[a..].find('"')? + a;
    Some(unescape(&head[a..b]))
}

/// The host's verdict: Ok, or the status message (e.g. 401 "The client is not authorized").
pub fn check(xml: &str) -> Result<(), String> {
    match root_attr(xml, "status_code").and_then(|c| c.parse::<i64>().ok()) {
        Some(200) | None if xml.contains("<root") => Ok(()),
        Some(code) => Err(format!("{} ({code})", root_attr(xml, "status_message").unwrap_or_else(|| "Host refused the request".into()))),
        _ => Err("The host sent an unexpected answer".into()),
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') { return s.to_string(); }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Lowercase hex.
pub fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b { s.push(H[(x >> 4) as usize] as char); s.push(H[(x & 15) as usize] as char); }
    s
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim().as_bytes(); // bytes: a host may send anything, also half a character
    if !s.len().is_multiple_of(2) { return None; }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    s.chunks_exact(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect()
}

/// Percent-encoding for query values (device names, etc.).
pub fn url_encode(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_from_the_network() {
        assert_eq!(unhex(" 00aFfF "), Some(vec![0, 0xAF, 0xFF]));
        for bad in ["a", "+1", "zz", "a\u{e9}b", "\u{20ac}0"] { assert_eq!(unhex(bad), None, "{bad}"); }
    }

    #[test]
    fn answers() {
        let x = "<?xml version=\"1.0\"?><root status_code=\"200\"><App><AppTitle>A &amp; B</AppTitle><ID>1</ID></App><App><ID>2</ID></App></root>";
        assert!(check(x).is_ok());
        assert_eq!(blocks(x, "App").len(), 2);
        assert_eq!(tag(x, "AppTitle").as_deref(), Some("A & B"));
        assert!(check("<root status_code=\"401\" status_message=\"no\"/>").unwrap_err().contains("401"));
    }
}
