//! Minimal HTTP/1.1 framing shared by the daemon and the clients. Deliberately small: bodies are
//! `Content-Length` only on requests (our clients always send it; nginx forwards it unchanged),
//! responses may also be `chunked` (an nginx error page could be). Strict limits everywhere.

use std::io::{self, BufRead, Read, Write};

/// Largest request/status line + headers.
pub const MAX_HEAD: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;

#[derive(Debug, Clone, Default)]
pub struct Head {
    /// Request: (method, target, version). Response: (version, code, reason).
    pub line: (String, String, String),
    /// Names lower-cased.
    pub headers: Vec<(String, String)>,
}

fn bad(msg: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, msg.to_string()) }

/// Read one head. `Ok(None)` = the peer closed the connection before sending anything (keep-alive end).
pub fn read_head<R: BufRead>(r: &mut R) -> io::Result<Option<Head>> {
    let mut total = 0usize;
    let mut lines: Vec<String> = Vec::new();
    loop {
        let mut buf = Vec::new();
        let n = r.by_ref().take((MAX_HEAD - total + 1) as u64).read_until(b'\n', &mut buf)?;
        if n == 0 {
            if lines.is_empty() && total == 0 { return Ok(None); }
            return Err(bad("connection closed inside the header"));
        }
        total += n;
        if total > MAX_HEAD { return Err(bad("header too large")); }
        if buf.last() != Some(&b'\n') { return Err(bad("header line too long")); }
        while matches!(buf.last(), Some(b'\n' | b'\r')) { buf.pop(); }
        if buf.is_empty() {
            if lines.is_empty() { continue; } // tolerate a stray CRLF between keep-alive requests
            break;
        }
        let s = String::from_utf8(buf).map_err(|_| bad("header is not UTF-8"))?;
        lines.push(s);
        if lines.len() > MAX_HEADERS + 1 { return Err(bad("too many headers")); }
    }
    let mut it = lines.into_iter();
    let first = it.next().ok_or_else(|| bad("empty head"))?;
    let mut parts = first.splitn(3, ' ');
    let line = (
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
    );
    let mut headers = Vec::new();
    for l in it {
        let (k, v) = l.split_once(':').ok_or_else(|| bad("malformed header"))?;
        if k.is_empty() || k.contains(' ') { return Err(bad("malformed header name")); }
        headers.push((k.to_ascii_lowercase(), v.trim().to_string()));
    }
    Ok(Some(Head { line, headers }))
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// `Content-Length` (rejects duplicates that disagree and non-numbers).
    pub fn content_length(&self) -> io::Result<Option<u64>> {
        let mut out = None;
        for (k, v) in &self.headers {
            if k == "content-length" {
                let n: u64 = v.parse().map_err(|_| bad("bad Content-Length"))?;
                if out.is_some_and(|o| o != n) { return Err(bad("conflicting Content-Length")); }
                out = Some(n);
            }
        }
        Ok(out)
    }

    pub fn chunked(&self) -> bool {
        self.header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    }

    /// Client asked to close after this exchange (or spoke HTTP/1.0).
    pub fn wants_close(&self, is_request: bool) -> bool {
        let ver = if is_request { &self.line.2 } else { &self.line.0 };
        let conn = self.header("connection").map(|v| v.to_ascii_lowercase()).unwrap_or_default();
        conn.contains("close") || (ver == "HTTP/1.0" && !conn.contains("keep-alive"))
    }
}

/// Split a request target into (path, query pairs). Only the characters our API uses are decoded.
pub fn split_target(target: &str) -> (String, Vec<(String, String)>) {
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let query = q.split('&').filter(|p| !p.is_empty()).map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        (k.to_string(), v.to_string())
    }).collect();
    (path.to_string(), query)
}

pub fn query<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Parse `Range: bytes=N-` (the only form we use). Anything else = whole body.
pub fn range_start(h: &Head) -> Option<u64> {
    let v = h.header("range")?.trim();
    let rest = v.strip_prefix("bytes=")?;
    let start = rest.strip_suffix('-')?;
    start.parse().ok()
}

pub fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK", 201 => "Created", 204 => "No Content", 206 => "Partial Content",
        400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found",
        405 => "Method Not Allowed", 409 => "Conflict", 411 => "Length Required", 413 => "Payload Too Large",
        416 => "Range Not Satisfiable", 429 => "Too Many Requests", 500 => "Internal Server Error",
        501 => "Not Implemented", 503 => "Service Unavailable", 507 => "Insufficient Storage",
        _ => "Status",
    }
}

/// Write a response head. `len` = body length that follows.
pub fn write_response_head<W: Write + ?Sized>(w: &mut W, code: u16, ctype: &str, len: u64, extra: &[(&str, String)], close: bool) -> io::Result<()> {
    let mut s = format!("HTTP/1.1 {code} {}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n", reason(code));
    if !ctype.is_empty() { s.push_str(&format!("Content-Type: {ctype}\r\n")); }
    for (k, v) in extra { s.push_str(&format!("{k}: {v}\r\n")); }
    s.push_str(if close { "Connection: close\r\n\r\n" } else { "Connection: keep-alive\r\n\r\n" });
    w.write_all(s.as_bytes())
}

/// Reader for a chunked body (responses only).
pub struct Chunked<R> { inner: R, left: u64, done: bool }

impl<R: BufRead> Chunked<R> {
    pub fn new(inner: R) -> Self { Chunked { inner, left: 0, done: false } }
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() { return Ok(0); }
        if self.left == 0 {
            let mut line = String::new();
            self.inner.by_ref().take(1024).read_line(&mut line)?;
            let size = line.trim().split(';').next().unwrap_or("");
            self.left = u64::from_str_radix(size, 16).map_err(|_| bad("bad chunk size"))?;
            if self.left == 0 {
                // trailers until the empty line
                loop {
                    let mut t = String::new();
                    if self.inner.by_ref().take(1024).read_line(&mut t)? == 0 || t.trim().is_empty() { break; }
                }
                self.done = true;
                return Ok(0);
            }
        }
        let n = (buf.len() as u64).min(self.left) as usize;
        let got = self.inner.read(&mut buf[..n])?;
        if got == 0 { return Err(bad("connection closed inside a chunk")); }
        self.left -= got as u64;
        if self.left == 0 {
            let mut crlf = [0u8; 2];
            self.inner.read_exact(&mut crlf)?;
        }
        Ok(got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_requests_and_limits() {
        let raw = b"PUT /v1/items/abc?offset=12 HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\nRange: bytes=7-\r\n\r\nhello";
        let mut c = Cursor::new(&raw[..]);
        let h = read_head(&mut c).unwrap().unwrap();
        assert_eq!(h.line.0, "PUT");
        let (p, q) = split_target(&h.line.1);
        assert_eq!(p, "/v1/items/abc");
        assert_eq!(query(&q, "offset"), Some("12"));
        assert_eq!(h.content_length().unwrap(), Some(5));
        assert_eq!(range_start(&h), Some(7));
        assert!(!h.wants_close(true));
        let mut body = String::new();
        c.read_to_string(&mut body).unwrap();
        assert_eq!(body, "hello");
        assert!(read_head(&mut Cursor::new(&b""[..])).unwrap().is_none());
        let huge = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD));
        assert!(read_head(&mut Cursor::new(huge.as_bytes())).is_err());
        let dup = b"POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n";
        assert!(read_head(&mut Cursor::new(&dup[..])).unwrap().unwrap().content_length().is_err());
    }

    #[test]
    fn chunked_bodies() {
        let raw = b"5\r\nhello\r\n6;x=y\r\n world\r\n0\r\n\r\n";
        let mut s = String::new();
        Chunked::new(Cursor::new(&raw[..])).read_to_string(&mut s).unwrap();
        assert_eq!(s, "hello world");
    }
}
