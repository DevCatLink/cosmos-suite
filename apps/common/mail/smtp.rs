//! Minimal SMTP submission client (RFC 6409): implicit TLS or STARTTLS, AUTH PLAIN / LOGIN / XOAUTH2,
//! then MAIL FROM / RCPT TO / DATA. Never authenticates over an unencrypted connection.

use std::io::{Read, Write};
use std::time::Duration;

use super::net::{self, Conn, Security};
use super::util::b64;

pub enum Auth<'a> { Password(&'a str), Bearer(&'a str) }

#[derive(Debug)]
pub struct SmtpError {
    /// 5xx: retrying won't help (bad address, rejected content, wrong password).
    pub permanent: bool,
    pub auth: bool,
    pub msg: String,
}

impl std::fmt::Display for SmtpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}", self.msg) }
}

fn io_err(e: std::io::Error) -> SmtpError { SmtpError { permanent: false, auth: false, msg: e.to_string() } }

struct Session { conn: Conn, buf: Vec<u8>, ext: Vec<String> }

impl Session {
    fn reply(&mut self) -> Result<(u16, String), SmtpError> {
        let mut text = String::new();
        loop {
            let line = loop {
                if let Some(p) = self.buf.windows(2).position(|w| w == b"\r\n") {
                    let l: Vec<u8> = self.buf.drain(..p + 2).collect();
                    break String::from_utf8_lossy(&l[..p]).into_owned();
                }
                let mut tmp = [0u8; 4096];
                let n = self.conn.read(&mut tmp).map_err(io_err)?;
                if n == 0 { return Err(io_err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the mail server closed the connection"))); }
                self.buf.extend_from_slice(&tmp[..n]);
            };
            let code: u16 = line.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
            if !text.is_empty() { text.push('\n'); }
            text.push_str(line.get(4..).unwrap_or(""));
            if line.as_bytes().get(3) != Some(&b'-') { return Ok((code, text)); }
        }
    }

    fn cmd(&mut self, line: &str) -> Result<(u16, String), SmtpError> {
        self.conn.write_all(line.as_bytes()).and_then(|_| self.conn.write_all(b"\r\n")).and_then(|_| self.conn.flush()).map_err(io_err)?;
        self.reply()
    }

    fn expect(&mut self, line: &str, ok: &[u16], what: &str) -> Result<String, SmtpError> {
        let (code, text) = self.cmd(line)?;
        if ok.contains(&code) { return Ok(text); }
        Err(SmtpError { permanent: code >= 500, auth: false, msg: format!("{what}: {code} {}", text.trim()) })
    }

    fn ehlo(&mut self, name: &str) -> Result<(), SmtpError> {
        let text = self.expect(&format!("EHLO {name}"), &[250], "The mail server didn't greet us")?;
        self.ext = text.lines().skip(1).map(|l| l.trim().to_ascii_uppercase()).collect();
        Ok(())
    }

    fn auth_mechs(&self) -> Vec<String> {
        self.ext.iter().find_map(|l| l.strip_prefix("AUTH ").or_else(|| l.strip_prefix("AUTH=")).map(|m| m.split_whitespace().map(String::from).collect())).unwrap_or_default()
    }
}

/// Connect, secure and authenticate. Used for sending and for "Test connection" in the account form.
fn open(host: &str, port: u16, sec: Security, user: &str, auth: &Auth) -> Result<Session, SmtpError> {
    let conn = net::connect(host, port, sec).map_err(io_err)?;
    conn.set_timeout(Some(Duration::from_secs(60)));
    let local = conn.tcp().local_addr().map(|a| match a.ip() { std::net::IpAddr::V4(ip) => format!("[{ip}]"), std::net::IpAddr::V6(ip) => format!("[IPv6:{ip}]") }).unwrap_or_else(|_| "[127.0.0.1]".into());
    let mut s = Session { conn, buf: Vec::new(), ext: Vec::new() };
    let (code, text) = s.reply()?;
    if code != 220 { return Err(SmtpError { permanent: false, auth: false, msg: format!("Mail server: {code} {text}") }); }
    s.ehlo(&local)?;
    if !s.conn.is_tls() {
        if !s.ext.iter().any(|e| e == "STARTTLS") {
            return Err(SmtpError { permanent: true, auth: false, msg: "The mail server doesn't offer STARTTLS; refusing to send the password unencrypted.".into() });
        }
        s.expect("STARTTLS", &[220], "STARTTLS")?;
        let Session { conn, .. } = s;
        let conn = conn.upgrade(host).map_err(io_err)?;
        s = Session { conn, buf: Vec::new(), ext: Vec::new() };
        s.ehlo(&local)?;
    }
    let mechs = s.auth_mechs();
    // 4xx = "not now" (server busy): keep the message waiting instead of asking for a new password
    let fail = |code: u16, text: String| SmtpError { permanent: code >= 500, auth: code >= 500, msg: format!("Sign-in to the mail server failed: {code} {}", text.trim()) };
    match auth {
        Auth::Bearer(tok) => {
            let ir = b64(format!("user={user}\x01auth=Bearer {tok}\x01\x01").as_bytes());
            let (mut code, mut text) = s.cmd(&format!("AUTH XOAUTH2 {ir}"))?;
            if code == 334 { (code, text) = s.cmd("")?; } // error details came as a challenge
            if code != 235 { return Err(fail(code, text)); }
        }
        Auth::Password(pw) => {
            if mechs.iter().any(|m| m == "PLAIN") || mechs.is_empty() {
                let (code, text) = s.cmd(&format!("AUTH PLAIN {}", b64(format!("\0{user}\0{pw}").as_bytes())))?;
                if code != 235 { return Err(fail(code, text)); }
            } else if mechs.iter().any(|m| m == "LOGIN") {
                s.expect("AUTH LOGIN", &[334], "AUTH LOGIN")?;
                s.expect(&b64(user.as_bytes()), &[334], "AUTH LOGIN")?;
                let (code, text) = s.cmd(&b64(pw.as_bytes()))?;
                if code != 235 { return Err(fail(code, text)); }
            } else {
                return Err(SmtpError { permanent: true, auth: true, msg: format!("The mail server offers no password sign-in we support ({}).", mechs.join(" ")) });
            }
        }
    }
    Ok(s)
}

/// Check that sign-in works without sending anything.
pub fn test(host: &str, port: u16, sec: Security, user: &str, auth: &Auth) -> Result<(), SmtpError> {
    let mut s = open(host, port, sec, user, auth)?;
    let _ = s.cmd("QUIT");
    Ok(())
}

/// Send `raw` (CRLF line endings) to `rcpts`. Ok carries recipients the server refused (the
/// message still went to the others, so it must not be sent again).
pub fn send(host: &str, port: u16, sec: Security, user: &str, auth: &Auth, from: &str, rcpts: &[String], raw: &[u8]) -> Result<Vec<String>, SmtpError> {
    let mut s = open(host, port, sec, user, auth)?;
    let size = if s.ext.iter().any(|e| e.starts_with("SIZE")) { format!(" SIZE={}", raw.len()) } else { String::new() };
    let utf8 = if !from.is_ascii() || rcpts.iter().any(|r| !r.is_ascii()) { " SMTPUTF8" } else { "" };
    s.expect(&format!("MAIL FROM:<{from}>{size}{utf8}"), &[250], "The server refused the sender")?;
    let mut accepted = 0;
    let mut later = false;
    let mut rejected = Vec::new();
    for r in rcpts {
        let (code, text) = s.cmd(&format!("RCPT TO:<{r}>"))?;
        if code == 250 || code == 251 { accepted += 1; } else { later |= code < 500; rejected.push(format!("{r}: {code} {}", text.trim())); }
    }
    if accepted == 0 {
        // 4xx (greylisting, mailbox busy) usually works a few minutes later
        return Err(SmtpError { permanent: !later, auth: false, msg: format!("No recipient was accepted.\n{}", rejected.join("\n")) });
    }
    s.expect("DATA", &[354], "DATA")?;
    let mut body = Vec::with_capacity(raw.len() + 1024);
    // dot-stuffing: lines that start with "." get another "."
    let mut at_line_start = true;
    for &b in raw {
        if at_line_start && b == b'.' { body.push(b'.'); }
        body.push(b);
        at_line_start = b == b'\n';
    }
    if !body.ends_with(b"\r\n") { body.extend_from_slice(b"\r\n"); }
    body.extend_from_slice(b".\r\n");
    s.conn.write_all(&body).and_then(|_| s.conn.flush()).map_err(io_err)?;
    // the server may check the message for minutes (RFC 5321: wait 10); giving up earlier would send it twice
    s.conn.set_timeout(Some(Duration::from_secs(600)));
    let (code, text) = s.reply()?;
    if code != 250 { return Err(SmtpError { permanent: code >= 500, auth: false, msg: format!("The server didn't accept the message: {code} {}", text.trim()) }); }
    let _ = s.cmd("QUIT");
    Ok(rejected)
}
