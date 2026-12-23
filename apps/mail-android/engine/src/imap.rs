//! A compact IMAP4rev1 client: just what Cosmos Mail needs (LOGIN / XOAUTH2, LIST with special-use,
//! SELECT/EXAMINE with CONDSTORE/QRESYNC, UID FETCH/SEARCH/STORE/MOVE/COPY/EXPUNGE, APPEND, IDLE).
//!
//! Responses are read whole (line + literals) and parsed with a small tolerant s-expression parser,
//! so every command shares one code path. Blocking I/O: each account runs its own threads.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::time::Duration;

use super::net::{self, Conn, Security};

// ---------------------------------------------------------------- values

#[derive(Debug, Clone, PartialEq)]
pub enum V { Atom(String), Str(Vec<u8>), Nil, List(Vec<V>) }

impl V {
    pub fn text(&self) -> Option<String> {
        match self { V::Atom(a) => Some(a.clone()), V::Str(s) => Some(String::from_utf8_lossy(s).into_owned()), _ => None }
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        match self { V::Str(s) => Some(s), V::Atom(a) => Some(a.as_bytes()), _ => None }
    }
    pub fn num(&self) -> Option<u64> { match self { V::Atom(a) => a.parse().ok(), _ => None } }
    pub fn list(&self) -> &[V] { match self { V::List(l) => l, _ => &[] } }
}

struct P<'a> { b: &'a [u8], i: usize, depth: usize }

/// Nested lists a response may have (a BODYSTRUCTURE of a real mail stays far below); more could overflow the stack.
const MAX_DEPTH: usize = 100;
/// One response a server may send (a mail with attachments arrives as one literal).
const MAX_RESPONSE: usize = 512 << 20;

impl P<'_> {
    fn ws(&mut self) { while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\r' | b'\n' | b'\t') { self.i += 1; } }

    fn value(&mut self) -> Option<V> {
        self.ws();
        let c = *self.b.get(self.i)?;
        match c {
            b'(' if self.depth >= MAX_DEPTH => { self.i = self.b.len(); None }
            b'(' => {
                self.i += 1;
                self.depth += 1;
                let mut l = Vec::new();
                loop {
                    self.ws();
                    match self.b.get(self.i) {
                        None => break,
                        Some(b')') => { self.i += 1; break; }
                        _ => match self.value() { Some(v) => l.push(v), None => { self.i += 1; } },
                    }
                }
                self.depth -= 1;
                Some(V::List(l))
            }
            b')' => None,
            b'"' => {
                self.i += 1;
                let mut s = Vec::new();
                while let Some(&c) = self.b.get(self.i) {
                    self.i += 1;
                    match c {
                        b'\\' => { if let Some(&n) = self.b.get(self.i) { s.push(n); self.i += 1; } }
                        b'"' => break,
                        _ => s.push(c),
                    }
                }
                Some(V::Str(s))
            }
            b'{' => {
                let close = self.b[self.i..].iter().position(|&c| c == b'}')? + self.i;
                let n: usize = std::str::from_utf8(&self.b[self.i + 1..close]).ok()?.trim_end_matches('+').parse().ok()?;
                let mut j = close + 1;
                if self.b.get(j) == Some(&b'\r') { j += 1; }
                if self.b.get(j) == Some(&b'\n') { j += 1; }
                let j = j.min(self.b.len());
                let end = j + n.min(self.b.len() - j);
                self.i = end;
                Some(V::Str(self.b[j..end].to_vec()))
            }
            _ => {
                let start = self.i;
                let mut depth = 0;
                while let Some(&c) = self.b.get(self.i) {
                    match c {
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        b' ' | b'(' | b')' | b'"' | b'{' | b'\r' | b'\n' if depth <= 0 => break,
                        _ => {}
                    }
                    self.i += 1;
                }
                let a = String::from_utf8_lossy(&self.b[start..self.i]).into_owned();
                if a.eq_ignore_ascii_case("NIL") { Some(V::Nil) } else { Some(V::Atom(a)) }
            }
        }
    }
}

/// Parse all values of a response (after the leading `*`).
pub fn parse_values(b: &[u8]) -> Vec<V> {
    let mut p = P { b, i: 0, depth: 0 };
    let mut out = Vec::new();
    loop {
        p.ws();
        if p.i >= b.len() { break; }
        match p.value() { Some(v) => out.push(v), None => p.i += 1 }
    }
    out
}

/// One untagged response, parsed.
#[derive(Debug, Clone)]
pub enum Untagged {
    /// `* OK/NO/BAD/BYE [CODE args] text`
    Status { kind: String, code: Option<String>, text: String },
    /// `* 12 EXISTS`, `* 3 EXPUNGE`, `* 4 RECENT`
    Num { n: u32, what: String },
    /// `* 12 FETCH (UID 99 FLAGS (\Seen) ...)` (attribute name → value pairs; we always ask for UID)
    Fetch { items: Vec<(String, V)> },
    /// Anything else: keyword + values (`LIST`, `SEARCH`, `CAPABILITY`, `VANISHED`, `ESEARCH`, `STATUS`, `FLAGS`, `ENABLED`).
    Data { name: String, values: Vec<V> },
}

pub fn parse_untagged(line: &[u8]) -> Untagged {
    let rest = line.strip_prefix(b"* ").unwrap_or(line);
    let word_end = rest.iter().position(|&c| c == b' ' || c == b'\r').unwrap_or(rest.len());
    let word = String::from_utf8_lossy(&rest[..word_end]).to_ascii_uppercase();
    let after = rest.get(word_end + 1..).unwrap_or(&[]);
    if matches!(word.as_str(), "OK" | "NO" | "BAD" | "BYE" | "PREAUTH") {
        let (code, text) = status_code(after);
        return Untagged::Status { kind: word, code, text };
    }
    if let Ok(n) = word.parse::<u32>() {
        let w2_end = after.iter().position(|&c| c == b' ' || c == b'\r').unwrap_or(after.len());
        let what = String::from_utf8_lossy(&after[..w2_end]).to_ascii_uppercase();
        if what == "FETCH" {
            let vals = parse_values(&after[w2_end..]);
            let mut items = Vec::new();
            if let Some(V::List(l)) = vals.into_iter().next() {
                let mut it = l.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    if let Some(k) = k.text() { items.push((k.to_ascii_uppercase(), v)); }
                }
            }
            return Untagged::Fetch { items };
        }
        return Untagged::Num { n, what };
    }
    Untagged::Data { name: word, values: parse_values(after) }
}

/// Split `[CODE args] text` of a status response.
fn status_code(b: &[u8]) -> (Option<String>, String) {
    let s = String::from_utf8_lossy(b);
    let s = s.trim_end_matches(['\r', '\n']);
    if let Some(r) = s.strip_prefix('[') {
        if let Some(end) = r.find(']') {
            return (Some(r[..end].to_string()), r[end + 1..].trim().to_string());
        }
    }
    (None, s.trim().to_string())
}

// ---------------------------------------------------------------- modified UTF-7 (mailbox names)

pub fn decode_mutf7(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.split('&');
    out.push_str(it.next().unwrap_or(""));
    for part in it {
        let Some(end) = part.find('-') else { out.push('&'); out.push_str(part); continue };
        let (enc, rest) = (&part[..end], &part[end + 1..]);
        if enc.is_empty() { out.push('&'); } else {
            let bytes = super::util::b64_decode(&enc.replace(',', "/")).unwrap_or_default();
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            out.push_str(&String::from_utf16_lossy(&units));
        }
        out.push_str(rest);
    }
    out
}

pub fn encode_mutf7(s: &str) -> String {
    let mut out = String::new();
    let mut pending: Vec<u16> = Vec::new();
    let flush = |pending: &mut Vec<u16>, out: &mut String| {
        if pending.is_empty() { return; }
        let bytes: Vec<u8> = pending.iter().flat_map(|u| u.to_be_bytes()).collect();
        out.push('&');
        out.push_str(&super::util::b64(&bytes).trim_end_matches('=').replace('/', ","));
        out.push('-');
        pending.clear();
    };
    for c in s.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut pending, &mut out);
            if c == '&' { out.push_str("&-"); } else { out.push(c); }
        } else {
            let mut buf = [0u16; 2];
            pending.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut pending, &mut out);
    out
}

/// IMAP quoted string (or literal when needed — callers use `Part::Lit` for those).
pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn needs_literal(s: &str) -> bool { s.bytes().any(|b| b < 0x20 || b >= 0x7f) }

/// Mailbox name argument: modified UTF-7, quoted.
pub fn mailbox_arg(name: &str) -> String { quote(&encode_mutf7(name)) }

// ---------------------------------------------------------------- client

pub enum Part { Text(String), Lit(Vec<u8>) }

#[derive(Debug, Clone)]
pub struct Folder { pub name: String, pub delim: String, pub attrs: Vec<String> }

#[derive(Debug, Default, Clone)]
pub struct Selected {
    pub exists: u32,
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub highestmodseq: u64,
    pub vanished: Vec<u32>,
    pub changed: Vec<(u32, Vec<String>, u64)>,
}

/// One message's FETCH attributes, by name (`UID`, `FLAGS`, `BODY[]`, …).
#[derive(Debug, Default)]
pub struct Fetched { pub items: Vec<(String, V)> }

impl Fetched {
    pub fn get(&self, name: &str) -> Option<&V> {
        self.items.iter().find(|(k, _)| k == name || (name.ends_with(']') && k.starts_with(name.trim_end_matches(']')))).map(|(_, v)| v)
    }
    /// The first BODY[...] section value.
    pub fn section(&self) -> Option<&[u8]> {
        self.items.iter().find(|(k, _)| k.starts_with("BODY[")).and_then(|(_, v)| v.bytes())
    }
    pub fn uid(&self) -> Option<u32> { self.get("UID").and_then(|v| v.num()).map(|n| n as u32) }
    pub fn flags(&self) -> Vec<String> { self.get("FLAGS").map(|v| v.list().iter().filter_map(|f| f.text()).collect()).unwrap_or_default() }
    pub fn modseq(&self) -> u64 { self.get("MODSEQ").and_then(|v| v.list().first().and_then(|n| n.num())).unwrap_or(0) }
}

pub struct Imap {
    conn: Conn,
    buf: Vec<u8>,
    tag: u32,
    pub caps: HashSet<String>,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// Server answered NO/BAD: (code, text).
    No(Option<String>, String),
    Proto(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock => write!(f, "the server didn't answer in time"),
            Error::Io(e) => write!(f, "{e}"),
            Error::No(_, t) => write!(f, "{t}"),
            Error::Proto(t) => write!(f, "{t}"),
        }
    }
}

impl From<io::Error> for Error { fn from(e: io::Error) -> Self { Error::Io(e) } }

impl Error {
    /// The server is only busy or has a problem of its own: the same command can work later.
    pub fn is_temporary(&self) -> bool {
        let Error::No(code, text) = self else { return false };
        let code = code.as_deref().unwrap_or("").to_ascii_uppercase();
        if ["AUTHENTICATIONFAILED", "AUTHORIZATIONFAILED", "EXPIRED"].iter().any(|c| code.starts_with(c)) { return false; }
        if ["UNAVAILABLE", "INUSE", "LIMIT", "SERVERBUG", "CONTACTADMIN", "THROTTLED"].iter().any(|c| code.starts_with(c)) { return true; }
        let t = text.to_ascii_lowercase();
        if ["credential", "password", "authenticationfailed"].iter().any(|w| t.contains(w)) { return false; }
        ["too many", "temporar", "try again", "try later", "unavailable", "throttl", "internal error", "rate limit"].iter().any(|w| t.contains(w))
    }

    /// As the answer to a sign-in: the credentials were rejected (don't retry until the user fixes them).
    pub fn login_refused(&self) -> bool { matches!(self, Error::No(..)) && !self.is_temporary() }
}

impl Imap {
    pub fn connect(host: &str, port: u16, sec: Security) -> Result<Imap> {
        let conn = net::connect(host, port, sec)?;
        let mut c = Imap { conn, buf: Vec::with_capacity(65536), tag: 0, caps: HashSet::new() };
        let greet = c.read_response()?;
        if greet.starts_with(b"* BYE") { return Err(Error::Proto(String::from_utf8_lossy(&greet).trim().to_string())); }
        c.parse_caps_from(&greet);
        if sec == Security::StartTls {
            c.capability()?;
            if !c.caps.contains("STARTTLS") { return Err(Error::Proto("the server doesn't offer STARTTLS (refusing to send the password unencrypted)".into())); }
            c.run("STARTTLS")?;
            let Imap { conn, tag, .. } = c;
            c = Imap { conn: conn.upgrade(host)?, buf: Vec::with_capacity(65536), tag, caps: HashSet::new() };
        }
        if c.caps.is_empty() { c.capability()?; }
        Ok(c)
    }

    /// A session over plain TCP with a scripted server (tests only: the app always encrypts).
    #[cfg(test)]
    pub fn plain(tcp: std::net::TcpStream) -> Result<Imap> {
        let mut c = Imap { conn: Conn::Plain(tcp), buf: Vec::new(), tag: 0, caps: HashSet::new() };
        let greet = c.read_response()?;
        c.parse_caps_from(&greet);
        Ok(c)
    }

    fn parse_caps_from(&mut self, line: &[u8]) {
        let s = String::from_utf8_lossy(line);
        if let Some(i) = s.find("[CAPABILITY ") {
            let rest = &s[i + 12..];
            let end = rest.find(']').unwrap_or(rest.len());
            self.caps = rest[..end].split_whitespace().map(|c| c.to_ascii_uppercase()).collect();
        }
    }

    pub fn has(&self, cap: &str) -> bool { self.caps.contains(cap) }

    /// A second handle on the socket, so another thread can cut a blocking IDLE short.
    pub fn socket(&self) -> Option<std::net::TcpStream> { self.conn.tcp().try_clone().ok() }

    // ---- low-level I/O

    fn fill(&mut self) -> io::Result<()> {
        let mut tmp = [0u8; 32768];
        let n = self.conn.read(&mut tmp)?;
        if n == 0 { return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the server closed the connection")); }
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(())
    }

    fn read_line(&mut self) -> io::Result<Vec<u8>> {
        let mut from = 0;
        loop {
            if let Some(p) = self.buf[from..].windows(2).position(|w| w == b"\r\n") {
                let end = from + p + 2;
                return Ok(self.buf.drain(..end).collect());
            }
            if self.buf.len() > MAX_RESPONSE { return Err(too_long()); }
            from = self.buf.len().saturating_sub(1);
            self.fill()?;
        }
    }

    fn read_exact_n(&mut self, n: usize) -> io::Result<Vec<u8>> {
        while self.buf.len() < n { self.fill()?; }
        Ok(self.buf.drain(..n).collect())
    }

    /// One complete response: a line plus any literals it announces.
    pub fn read_response(&mut self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let line = self.read_line()?;
            let lit = literal_len(&line);
            out.extend_from_slice(&line);
            match lit {
                Some(n) if n > MAX_RESPONSE - out.len().min(MAX_RESPONSE) => return Err(too_long()),
                Some(n) => { let data = self.read_exact_n(n)?; out.extend_from_slice(&data); }
                None => return Ok(out),
            }
        }
    }

    fn next_tag(&mut self) -> String { self.tag += 1; format!("G{:04}", self.tag) }

    /// Send a command made of parts (literals wait for the server's `+`, or use LITERAL+).
    fn send(&mut self, tag: &str, parts: &[Part]) -> Result<()> {
        let plus = self.has("LITERAL+");
        let mut line = format!("{tag} ").into_bytes();
        for p in parts {
            match p {
                Part::Text(t) => line.extend_from_slice(t.as_bytes()),
                Part::Lit(b) => {
                    line.extend_from_slice(format!("{{{}{}}}\r\n", b.len(), if plus { "+" } else { "" }).as_bytes());
                    self.conn.write_all(&line)?;
                    line.clear();
                    if !plus {
                        loop {
                            let r = self.read_response()?;
                            if r.starts_with(b"+") { break; }
                            if r.starts_with(tag.as_bytes()) { return Err(tagged_error(&r)); }
                        }
                    }
                    self.conn.write_all(b)?;
                }
            }
        }
        line.extend_from_slice(b"\r\n");
        self.conn.write_all(&line)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Run a command; returns its untagged responses (raw) and the OK text.
    pub fn run_parts(&mut self, parts: &[Part]) -> Result<(Vec<Vec<u8>>, String)> {
        let tag = self.next_tag();
        self.send(&tag, parts)?;
        let mut untagged = Vec::new();
        loop {
            let r = self.read_response()?;
            if r.starts_with(tag.as_bytes()) {
                let rest = &r[tag.len() + 1..];
                if rest.len() >= 2 && rest[..2].eq_ignore_ascii_case(b"OK") {
                    self.parse_caps_from(&r);
                    return Ok((untagged, String::from_utf8_lossy(&rest[2..]).trim().to_string()));
                }
                return Err(tagged_error(&r));
            }
            if r.starts_with(b"+") { continue; }
            untagged.push(r);
        }
    }

    pub fn run(&mut self, cmd: &str) -> Result<(Vec<Vec<u8>>, String)> { self.run_parts(&[Part::Text(cmd.to_string())]) }

    pub fn capability(&mut self) -> Result<()> {
        let (u, _) = self.run("CAPABILITY")?;
        for r in u {
            if let Untagged::Data { name, values } = parse_untagged(&r) {
                if name == "CAPABILITY" { self.caps = values.iter().filter_map(|v| v.text()).map(|c| c.to_ascii_uppercase()).collect(); }
            }
        }
        Ok(())
    }

    // ---- authentication

    pub fn login(&mut self, user: &str, pass: &str) -> Result<()> {
        if self.has("LOGINDISABLED") { return Err(Error::Proto("the server has disabled password login on this connection".into())); }
        let arg = |s: &str| if needs_literal(s) { Part::Lit(s.as_bytes().to_vec()) } else { Part::Text(quote(s)) };
        self.run_parts(&[Part::Text("LOGIN ".into()), arg(user), Part::Text(" ".into()), arg(pass)])?;
        self.after_auth()
    }

    /// SASL XOAUTH2 (Gmail, Outlook) with the access token.
    pub fn xoauth2(&mut self, user: &str, token: &str) -> Result<()> {
        let sasl = super::util::b64(format!("user={user}\x01auth=Bearer {token}\x01\x01").as_bytes());
        let tag = self.next_tag();
        let line = if self.has("SASL-IR") { format!("{tag} AUTHENTICATE XOAUTH2 {sasl}\r\n") } else { format!("{tag} AUTHENTICATE XOAUTH2\r\n") };
        self.conn.write_all(line.as_bytes())?;
        self.conn.flush()?;
        let mut sent_ir = self.has("SASL-IR");
        loop {
            let r = self.read_response()?;
            if r.starts_with(b"+") {
                // first `+` without SASL-IR asks for the token; a later one carries an error JSON → answer empty
                if !sent_ir { self.conn.write_all(format!("{sasl}\r\n").as_bytes())?; sent_ir = true; }
                else { self.conn.write_all(b"\r\n")?; }
                self.conn.flush()?;
                continue;
            }
            if r.starts_with(tag.as_bytes()) {
                let rest = &r[tag.len() + 1..];
                if rest.get(..2).is_some_and(|w| w.eq_ignore_ascii_case(b"OK")) { self.parse_caps_from(&r); break; }
                return Err(tagged_error(&r));
            }
        }
        self.after_auth()
    }

    fn after_auth(&mut self) -> Result<()> {
        // capabilities often change after login (Gmail adds X-GM-EXT-1, servers add CONDSTORE)
        self.capability()?;
        if self.has("ID") { let _ = self.run("ID (\"name\" \"Cosmos Mail\" \"vendor\" \"Galaxy Studio\")"); }
        if self.has("QRESYNC") { let _ = self.run("ENABLE QRESYNC"); }
        else if self.has("CONDSTORE") { let _ = self.run("ENABLE CONDSTORE"); }
        Ok(())
    }

    pub fn qresync(&self) -> bool { self.has("QRESYNC") }
    pub fn condstore(&self) -> bool { self.has("CONDSTORE") || self.has("QRESYNC") }

    // ---- mailboxes

    pub fn list(&mut self) -> Result<Vec<Folder>> {
        let cmd = if self.has("SPECIAL-USE") { "LIST \"\" \"*\" RETURN (SPECIAL-USE)" } else if self.has("XLIST") { "XLIST \"\" \"*\"" } else { "LIST \"\" \"*\"" };
        let (u, _) = self.run(cmd)?;
        let mut out = Vec::new();
        for r in u {
            if let Untagged::Data { name, values } = parse_untagged(&r) {
                if name != "LIST" && name != "XLIST" { continue; }
                let attrs: Vec<String> = values.first().map(|v| v.list().iter().filter_map(|a| a.text()).collect()).unwrap_or_default();
                let delim = values.get(1).and_then(|v| v.text()).unwrap_or_else(|| "/".into());
                let Some(raw) = values.get(2).and_then(|v| v.text()) else { continue };
                out.push(Folder { name: decode_mutf7(&raw), delim, attrs });
            }
        }
        Ok(out)
    }

    /// SELECT (or EXAMINE when `read_only`). With QRESYNC and a known (uidvalidity, modseq), the server
    /// reports what vanished and changed since then right in this response.
    pub fn select(&mut self, name: &str, read_only: bool, known: Option<(u32, u64)>) -> Result<Selected> {
        let verb = if read_only { "EXAMINE" } else { "SELECT" };
        let mut cmd = format!("{verb} {}", mailbox_arg(name));
        match known {
            Some((uv, ms)) if self.qresync() && uv != 0 && ms != 0 => cmd += &format!(" (QRESYNC ({uv} {ms}))"),
            _ if self.condstore() => cmd += " (CONDSTORE)",
            _ => {}
        }
        let (u, _) = self.run(&cmd)?;
        let mut s = Selected::default();
        for r in u {
            match parse_untagged(&r) {
                Untagged::Num { n, what } if what == "EXISTS" => s.exists = n,
                Untagged::Status { code: Some(c), .. } => {
                    let mut it = c.split_whitespace();
                    let k = it.next().unwrap_or("").to_ascii_uppercase();
                    let v = it.next().unwrap_or("");
                    match k.as_str() {
                        "UIDVALIDITY" => s.uidvalidity = v.parse().unwrap_or(0),
                        "UIDNEXT" => s.uidnext = v.parse().unwrap_or(0),
                        "HIGHESTMODSEQ" => s.highestmodseq = v.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                Untagged::Data { name, values } if name == "VANISHED" => {
                    if let Some(set) = values.iter().rev().find_map(|v| match v { V::Atom(a) if !a.starts_with('(') => Some(a.clone()), _ => None }) {
                        s.vanished.extend(expand_set(&set));
                    }
                }
                Untagged::Fetch { items } => {
                    let f = Fetched { items };
                    if let Some(uid) = f.uid() { s.changed.push((uid, f.flags(), f.modseq())); }
                }
                _ => {}
            }
        }
        Ok(s)
    }

    pub fn create(&mut self, name: &str) -> Result<()> { self.run(&format!("CREATE {}", mailbox_arg(name))).map(|_| ()) }

    // ---- messages

    /// `UID FETCH <set> <items>` → one entry per message (unsolicited FETCHes without UID are skipped).
    pub fn uid_fetch(&mut self, set: &str, items: &str) -> Result<Vec<Fetched>> {
        let (u, _) = self.run(&format!("UID FETCH {set} {items}"))?;
        Ok(collect_fetches(&u))
    }

    /// Sequence-number FETCH (initial sync of the newest N messages).
    pub fn fetch(&mut self, set: &str, items: &str) -> Result<Vec<Fetched>> {
        let (u, _) = self.run(&format!("FETCH {set} {items}"))?;
        Ok(collect_fetches(&u))
    }

    /// `UID SEARCH <criteria>` (ASCII criteria only; see `uid_search_text`).
    pub fn uid_search(&mut self, criteria: &str) -> Result<Vec<u32>> {
        self.search_parts(&[Part::Text(format!("UID SEARCH {criteria}"))])
    }

    /// Full-text search: `key` is e.g. `TEXT` (or Gmail's `X-GM-RAW`). Non-ASCII text is sent as a
    /// UTF-8 literal with CHARSET UTF-8.
    pub fn uid_search_text(&mut self, key: &str, text: &str) -> Result<Vec<u32>> {
        if needs_literal(text) {
            self.search_parts(&[Part::Text(format!("UID SEARCH CHARSET UTF-8 {key} ")), Part::Lit(text.as_bytes().to_vec())])
        } else {
            self.search_parts(&[Part::Text(format!("UID SEARCH {key} {}", quote(text)))])
        }
    }

    fn search_parts(&mut self, parts: &[Part]) -> Result<Vec<u32>> {
        let (u, _) = self.run_parts(parts)?;
        let mut out = Vec::new();
        for r in u {
            if let Untagged::Data { name, values } = parse_untagged(&r) {
                if name == "SEARCH" { out.extend(values.iter().filter_map(|v| v.num()).map(|n| n as u32)); }
            }
        }
        Ok(out)
    }

    pub fn uid_store(&mut self, set: &str, op: &str, flags: &str) -> Result<()> {
        self.run(&format!("UID STORE {set} {op}.SILENT ({flags})")).map(|_| ())
    }

    /// Move messages; falls back to COPY + \Deleted + (UID) EXPUNGE on servers without MOVE.
    pub fn uid_move(&mut self, set: &str, dest: &str) -> Result<()> {
        if self.has("MOVE") { return self.run(&format!("UID MOVE {set} {}", mailbox_arg(dest))).map(|_| ()); }
        self.run(&format!("UID COPY {set} {}", mailbox_arg(dest)))?;
        self.uid_store(set, "+FLAGS", "\\Deleted")?;
        self.expunge(set)
    }

    /// Permanently remove messages already flagged \Deleted (only `set` when UIDPLUS is available).
    pub fn expunge(&mut self, set: &str) -> Result<()> {
        if self.has("UIDPLUS") { self.run(&format!("UID EXPUNGE {set}")).map(|_| ()) } else { self.run("EXPUNGE").map(|_| ()) }
    }

    /// APPEND a message; returns the new UID when the server reports it (UIDPLUS).
    pub fn append(&mut self, folder: &str, flags: &str, raw: &[u8]) -> Result<Option<u32>> {
        let (_, ok) = self.run_parts(&[Part::Text(format!("APPEND {} ({flags}) ", mailbox_arg(folder))), Part::Lit(raw.to_vec())])?;
        // "[APPENDUID <uidvalidity> <uid>] ..."
        Ok(ok.find("APPENDUID ").and_then(|i| ok[i + 10..].split_whitespace().nth(1)).and_then(|u| u.trim_end_matches(']').parse().ok()))
    }

    pub fn logout(&mut self) { let _ = self.run("LOGOUT"); }

    /// IDLE until the mailbox changes or `max` passes. Ok(true) = something changed.
    /// Reads with a short socket timeout loop are avoided: one blocking read with the full timeout,
    /// so an idle account costs no CPU. Another thread can end it early by shutting down `socket()`.
    pub fn idle(&mut self, max: Duration) -> Result<bool> {
        let tag = self.next_tag();
        self.conn.write_all(format!("{tag} IDLE\r\n").as_bytes())?;
        self.conn.flush()?;
        // wait for the continuation (new mail can be announced before it and after our DONE, too)
        let mut changed = false;
        loop {
            let r = self.read_response()?;
            if r.starts_with(b"+") { break; }
            if r.starts_with(tag.as_bytes()) { return Err(tagged_error(&r)); }
            changed |= is_change(&parse_untagged(&r));
        }
        let deadline = std::time::Instant::now() + max;
        while !changed {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() { break; }
            self.conn.set_timeout(Some(left));
            match self.read_response() {
                Ok(r) => {
                    match parse_untagged(&r) {
                        Untagged::Status { kind, text, .. } if kind == "BYE" => return Err(Error::Proto(text)),
                        u => changed = is_change(&u), // else "* OK Still here"
                    }
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => break,
                Err(e) => return Err(e.into()),
            }
        }
        self.conn.set_timeout(Some(Duration::from_secs(60)));
        self.conn.write_all(b"DONE\r\n")?;
        self.conn.flush()?;
        loop {
            let r = self.read_response()?;
            if r.starts_with(tag.as_bytes()) { break; }
            changed |= is_change(&parse_untagged(&r));
        }
        Ok(changed)
    }
}

fn too_long() -> io::Error { io::Error::new(io::ErrorKind::InvalidData, "the server sent more than fits in one message") }

/// An untagged response that says the selected mailbox changed.
fn is_change(u: &Untagged) -> bool {
    match u {
        Untagged::Num { what, .. } => what == "EXISTS" || what == "EXPUNGE",
        Untagged::Fetch { .. } => true,
        Untagged::Data { name, .. } => name == "VANISHED",
        _ => false,
    }
}

fn collect_fetches(u: &[Vec<u8>]) -> Vec<Fetched> {
    u.iter().filter_map(|r| match parse_untagged(r) { Untagged::Fetch { items } => Some(Fetched { items }), _ => None }).collect()
}

fn tagged_error(r: &[u8]) -> Error {
    let s = String::from_utf8_lossy(r);
    let rest = s.split_once(' ').map(|x| x.1).unwrap_or("");
    let rest = rest.split_once(' ').map(|x| x.1).unwrap_or(rest);
    let (code, text) = status_code(rest.as_bytes());
    Error::No(code, if text.is_empty() { "the server refused the request".into() } else { text })
}

/// `{123}` or `{123+}` at the end of a line → literal length.
fn literal_len(line: &[u8]) -> Option<usize> {
    let l = line.strip_suffix(b"\r\n")?;
    let l = l.strip_suffix(b"}")?;
    let open = l.iter().rposition(|&c| c == b'{')?;
    std::str::from_utf8(&l[open + 1..]).ok()?.trim_end_matches('+').parse().ok()
}

/// "1:3,7,9:10" → [1,2,3,7,9,10] (bounded to keep a hostile server from exhausting memory).
pub fn expand_set(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in s.split(',') {
        match part.split_once(':') {
            Some((a, b)) => {
                let (a, b): (u32, u32) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
                let (lo, hi) = (a.min(b), a.max(b));
                if lo == 0 || hi - lo > 1_000_000 { continue; }
                out.extend(lo..=hi);
            }
            None => if let Ok(n) = part.parse() { out.push(n); },
        }
    }
    out
}

/// Compact a list of UIDs into an IMAP set ("1:3,7").
pub fn to_set(uids: &[u32]) -> String {
    let mut v = uids.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut out = String::new();
    let mut i = 0;
    while i < v.len() {
        let start = v[i];
        while i + 1 < v.len() && v[i + 1] - v[i] == 1 { i += 1; }
        if !out.is_empty() { out.push(','); }
        if v[i] == start { out += &start.to_string(); } else { out += &format!("{start}:{}", v[i]); }
        i += 1;
    }
    out
}

/// Special-use role of a folder from its attributes or (fallback) its well-known name.
pub fn role_of(f: &Folder) -> &'static str {
    let has = |a: &str| f.attrs.iter().any(|x| x.eq_ignore_ascii_case(a));
    if f.name.eq_ignore_ascii_case("INBOX") || has("\\Inbox") { return "inbox"; }
    if has("\\Sent") { return "sent"; }
    if has("\\Drafts") { return "drafts"; }
    if has("\\Trash") { return "trash"; }
    if has("\\Junk") || has("\\Spam") { return "junk"; }
    if has("\\Archive") { return "archive"; }
    if has("\\All") || has("\\AllMail") { return "all"; }
    if has("\\Flagged") || has("\\Starred") { return "starred"; }
    if has("\\Important") { return "important"; }
    let leaf = f.name.rsplit(f.delim.as_str()).next().unwrap_or(&f.name).to_ascii_lowercase();
    match leaf.as_str() {
        "sent" | "sent items" | "sent mail" | "sent messages" | "gesendet" | "gesendete elemente" | "gesendete objekte" => "sent",
        "drafts" | "draft" | "entwürfe" | "entwurf" => "drafts",
        "trash" | "deleted" | "deleted items" | "deleted messages" | "bin" | "papierkorb" | "gelöschte elemente" => "trash",
        "junk" | "spam" | "junk e-mail" | "junk email" | "bulk mail" | "spamverdacht" | "junk-e-mail" => "junk",
        "archive" | "archives" | "archiv" => "archive",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_parse() {
        let r = b"* 12 FETCH (UID 4827 FLAGS (\\Seen $Forwarded) RFC822.SIZE 4422 INTERNALDATE \"17-Jul-1996 02:44:25 -0700\" BODY[HEADER.FIELDS (FROM SUBJECT)] {36}\r\nFrom: a@b.c\r\nSubject: Hi (there)\r\n\r\n MODSEQ (12345))\r\n";
        match parse_untagged(r) {
            Untagged::Fetch { items } => {
                let f = Fetched { items };
                assert_eq!(f.uid(), Some(4827));
                assert_eq!(f.flags(), vec!["\\Seen", "$Forwarded"]);
                assert_eq!(f.section().unwrap(), b"From: a@b.c\r\nSubject: Hi (there)\r\n\r\n");
                assert_eq!(f.modseq(), 12345);
                assert_eq!(f.get("RFC822.SIZE").and_then(|v| v.num()), Some(4422));
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn list_and_status() {
        match parse_untagged(b"* LIST (\\HasNoChildren \\Sent) \"/\" \"[Gmail]/Gesendet\"\r\n") {
            Untagged::Data { name, values } => {
                assert_eq!(name, "LIST");
                assert_eq!(values[2].text().unwrap(), "[Gmail]/Gesendet");
            }
            o => panic!("{o:?}"),
        }
        match parse_untagged(b"* OK [UIDVALIDITY 3857529045] UIDs valid\r\n") {
            Untagged::Status { code, .. } => assert_eq!(code.as_deref(), Some("UIDVALIDITY 3857529045")),
            o => panic!("{o:?}"),
        }
        assert_eq!(literal_len(b"* 1 FETCH (BODY[] {120}\r\n"), Some(120));
        assert_eq!(literal_len(b"* 1 FETCH (BODY[] {120+}\r\n"), Some(120));
    }

    /// A scripted plain-TCP server drives a whole session: greeting, login, select, a fetch with a
    /// literal, a search, and IDLE woken by EXISTS.
    #[test]
    fn session() {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            w.write_all(b"* OK [CAPABILITY IMAP4rev1 IDLE UIDPLUS MOVE CONDSTORE] ready\r\n").unwrap();
            let mut line = String::new();
            loop {
                line.clear();
                if r.read_line(&mut line).unwrap() == 0 { break; }
                let (tag, cmd) = line.trim_end().split_once(' ').unwrap_or(("", line.trim_end()));
                let tag = tag.to_string();
                let reply = match cmd.split_whitespace().next().unwrap_or("") {
                    "LOGIN" => format!("{tag} OK [CAPABILITY IMAP4rev1 IDLE UIDPLUS MOVE CONDSTORE] logged in\r\n"),
                    "CAPABILITY" => format!("* CAPABILITY IMAP4rev1 IDLE UIDPLUS MOVE CONDSTORE\r\n{tag} OK done\r\n"),
                    "ENABLE" => format!("* ENABLED CONDSTORE\r\n{tag} OK\r\n"),
                    "SELECT" => format!("* 3 EXISTS\r\n* OK [UIDVALIDITY 77] x\r\n* OK [UIDNEXT 12] x\r\n* OK [HIGHESTMODSEQ 900] x\r\n{tag} OK [READ-WRITE] done\r\n"),
                    "UID" if cmd.contains("FETCH") => format!("* 3 FETCH (UID 11 FLAGS (\\Seen) BODY[] {{12}}\r\nHello\r\nWorld)\r\n{tag} OK done\r\n"),
                    "UID" if cmd.contains("SEARCH") => format!("* SEARCH 9 10 11\r\n{tag} OK done\r\n"),
                    "IDLE" => {
                        w.write_all(b"+ idling\r\n").unwrap();
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        w.write_all(b"* 4 EXISTS\r\n").unwrap();
                        line.clear();
                        r.read_line(&mut line).unwrap(); // DONE
                        format!("{tag} OK idle done\r\n")
                    }
                    "LOGOUT" => { w.write_all(format!("* BYE\r\n{tag} OK bye\r\n").as_bytes()).unwrap(); break; }
                    _ => format!("{tag} BAD unknown\r\n"),
                };
                w.write_all(reply.as_bytes()).unwrap();
            }
        });
        let tcp = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut c = Imap::plain(tcp).unwrap();
        assert!(c.has("IDLE"));
        c.login("max@example.com", "pa\"ss").unwrap();
        let sel = c.select("INBOX", false, None).unwrap();
        assert_eq!((sel.exists, sel.uidvalidity, sel.uidnext, sel.highestmodseq), (3, 77, 12, 900));
        let f = c.uid_fetch("11", "(UID FLAGS BODY.PEEK[])").unwrap();
        assert_eq!(f[0].uid(), Some(11));
        assert_eq!(f[0].section().unwrap(), b"Hello\r\nWorld");
        assert_eq!(c.uid_search("UID 1:*").unwrap(), vec![9, 10, 11]);
        assert!(c.idle(Duration::from_secs(5)).unwrap());
        c.logout();
        server.join().unwrap();
    }

    #[test]
    fn hostile_answers() {
        parse_untagged(&[b"* 1 FETCH ".as_slice(), &b"(".repeat(200_000)].concat());
        parse_untagged(b"* 1 FETCH (UID 1 BODY[] {18446744073709551615}\r\nabc)\r\n");
        let no = |c: Option<&str>, t: &str| Error::No(c.map(String::from), t.into());
        assert!(no(Some("AUTHENTICATIONFAILED"), "Invalid credentials (Failure)").login_refused());
        assert!(no(None, "LOGIN failed. Wrong password, please try again").login_refused());
        assert!(!no(Some("UNAVAILABLE"), "Temporary authentication failure.").login_refused());
        assert!(!no(Some("ALERT"), "Too many simultaneous connections. (Failure)").login_refused());
        assert!(!Error::Proto("x".into()).login_refused());
    }

    #[test]
    fn utf7_and_sets() {
        assert_eq!(decode_mutf7("Entw&APw-rfe"), "Entwürfe");
        assert_eq!(encode_mutf7("Entwürfe"), "Entw&APw-rfe");
        assert_eq!(encode_mutf7("A&B"), "A&-B");
        assert_eq!(decode_mutf7("&ZeVnLIqe-"), "日本語");
        assert_eq!(to_set(&[1, 2, 3, 7, 9, 10]), "1:3,7,9:10");
        assert_eq!(expand_set("1:3,7"), vec![1, 2, 3, 7]);
    }
}
