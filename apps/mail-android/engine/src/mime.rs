//! MIME in and out: header summaries for the list, body/attachment extraction for the reader,
//! building outgoing messages (text/plain + text/html + attachments) and mailto: URLs.

use mail_parser::{Address, HeaderValue, MessageParser, MimeHeaders, PartType};

use super::store::NewMsg;

/// Addresses as "Name <a@b>, c@d" plus the first (name, address).
fn addr_list(a: Option<&Address>) -> (String, Option<(String, String)>) {
    let Some(a) = a else { return (String::new(), None) };
    let mut out = Vec::new();
    let mut first = None;
    for x in a.iter() {
        let addr = x.address().unwrap_or("").to_string();
        let name = x.name().unwrap_or("").trim().trim_matches('"').to_string();
        if first.is_none() { first = Some((name.clone(), addr.clone())); }
        out.push(if name.is_empty() { addr } else { format!("{name} <{addr}>") });
    }
    (out.join(", "), first)
}

fn ids(h: &HeaderValue) -> Vec<String> {
    match h {
        HeaderValue::Text(t) => vec![t.to_string()],
        HeaderValue::TextList(l) => l.iter().map(|t| t.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// Conversation key: the root of the References chain (all replies share it), else In-Reply-To,
/// else the message's own Message-ID. Gmail's X-GM-THRID wins when present.
pub fn thread_key(msgid: &str, in_reply_to: &[String], refs: &[String], gm_thrid: Option<u64>) -> String {
    if let Some(t) = gm_thrid { return format!("gm:{t}"); }
    refs.first().or(in_reply_to.first()).map(|s| s.to_string()).unwrap_or_else(|| msgid.to_string())
}

/// Parse the header block fetched during sync into a list row.
pub fn summarize(uid: u32, header: &[u8], flags: Vec<String>, size: u32, internal_date: i64, gm_thrid: Option<u64>) -> NewMsg {
    let m = MessageParser::default().parse_headers(header).unwrap_or_default();
    let (to, _) = addr_list(m.to());
    let (cc, _) = addr_list(m.cc());
    let (_, first) = addr_list(m.from());
    let (from_name, from_addr) = first.unwrap_or_default();
    let msgid = m.message_id().unwrap_or("").to_string();
    let irt = ids(m.in_reply_to());
    let refs = ids(m.references());
    let date = m.date().map(|d| d.to_timestamp()).filter(|&t| t > 0).unwrap_or(internal_date);
    // multipart/mixed (or related with a non-inline part) usually means attachments
    let attach = m.content_type().is_some_and(|ct| ct.ctype().eq_ignore_ascii_case("multipart") && ct.subtype().is_some_and(|s| s.eq_ignore_ascii_case("mixed")));
    let msgid_or_uid = if msgid.is_empty() { format!("uid:{uid}:{date}") } else { msgid.clone() };
    NewMsg {
        uid,
        thread: thread_key(&msgid_or_uid, &irt, &refs, gm_thrid),
        msgid,
        subject: m.subject().unwrap_or("").trim().to_string(),
        from_name, from_addr, to, cc,
        date: if date > 0 { date } else { internal_date },
        flags, attach, size,
        in_reply_to: irt.first().cloned().unwrap_or_default(),
        refs: refs.join(" "),
    }
}

pub struct Attachment {
    pub name: String,
    pub ctype: String,
    pub size: usize,
    pub cid: Option<String>,
    /// Inline images referenced by the HTML aren't listed as attachments.
    pub inline: bool,
    pub data: Vec<u8>,
}

impl Attachment {
    pub fn is_image(&self) -> bool { self.ctype.starts_with("image/") }
    pub fn is_video(&self) -> bool { self.ctype.starts_with("video/") }
}

pub struct Body {
    pub html: Option<String>,
    pub text: Option<String>,
    pub attachments: Vec<Attachment>,
    pub reply_to: Vec<(String, String)>,
    pub to: Vec<(String, String)>,
    pub cc: Vec<(String, String)>,
    /// Only in our own drafts (see `Outgoing::bcc`).
    pub bcc: Vec<(String, String)>,
    pub subject: String,
    pub refs: Vec<String>,
    pub list_unsubscribe: Option<String>,
}

fn pairs(a: Option<&Address>) -> Vec<(String, String)> {
    a.map(|a| a.iter().map(|x| (x.name().unwrap_or("").trim().trim_matches('"').to_string(), x.address().unwrap_or("").to_string())).filter(|p| !p.1.is_empty()).collect()).unwrap_or_default()
}

/// Everything the reader needs from a raw message.
pub fn parse_body(raw: &[u8]) -> Body {
    let Some(m) = MessageParser::default().parse(raw) else {
        return Body { html: None, text: Some(String::from_utf8_lossy(raw).into_owned()), attachments: Vec::new(),
            reply_to: Vec::new(), to: Vec::new(), cc: Vec::new(), bcc: Vec::new(), subject: String::new(), refs: Vec::new(), list_unsubscribe: None };
    };
    let html = if m.html_body_count() > 0 && m.html_part(0).is_some_and(|p| p.is_text_html()) { m.body_html(0).map(|s| s.into_owned()) } else { None };
    let text = m.body_text(0).map(|s| s.into_owned());
    let mut attachments = Vec::new();
    for p in m.attachments() {
        let ctype = p.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")).to_ascii_lowercase()).unwrap_or_else(|| "application/octet-stream".into());
        let cid = p.content_id().map(|c| c.trim_matches(['<', '>']).to_string());
        let inline = cid.is_some() && p.content_disposition().is_none_or(|d| d.ctype().eq_ignore_ascii_case("inline")) && ctype.starts_with("image/")
            && html.as_ref().is_some_and(|h| cid.as_ref().is_some_and(|c| h.contains(c.as_str())));
        let data = match &p.body {
            PartType::Message(inner) => inner.raw_message().to_vec(),
            _ => p.contents().to_vec(),
        };
        let name = p.attachment_name().map(String::from).unwrap_or_else(|| {
            let ext = ctype.split('/').nth(1).unwrap_or("bin").split(['+', ';']).next().unwrap_or("bin");
            if matches!(p.body, PartType::Message(_)) { "message.eml".into() } else { format!("attachment.{ext}") }
        });
        attachments.push(Attachment { name: sanitize_filename(&name), ctype, size: data.len(), cid, inline, data });
    }
    let unsub = match m.list_unsubscribe() {
        HeaderValue::Address(a) => a.iter().filter_map(|x| x.address()).find(|u| u.starts_with("http")).map(String::from),
        HeaderValue::Text(t) => Some(t.to_string()),
        _ => None,
    };
    Body {
        html, text, attachments,
        reply_to: pairs(m.reply_to()),
        to: pairs(m.to()), cc: pairs(m.cc()), bcc: pairs(m.bcc()),
        subject: m.subject().unwrap_or("").to_string(),
        refs: ids(m.references()),
        list_unsubscribe: unsub,
    }
}

/// Plain text of a body for the snippet and the search index.
pub fn plain_text(b: &Body) -> String {
    if let Some(t) = &b.text { if !t.trim().is_empty() { return t.clone(); } }
    b.html.as_deref().map(super::html::to_text).unwrap_or_default()
}

/// One-line preview: first ~180 visible characters, skipping quoted lines and signatures.
pub fn snippet(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('>') { continue; }
        if l == "--" || l == "-- " { break; }
        if l.is_empty() { continue; }
        if !out.is_empty() { out.push(' '); }
        out.push_str(l);
        if out.chars().count() > 180 { break; }
    }
    let s: String = out.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{034f}' | '\u{00ad}' | '\u{feff}')).take(180).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn sanitize_filename(n: &str) -> String {
    let s: String = n.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').trim_end();
    if s.is_empty() { return "attachment".into(); }
    // shorten the name, never the extension
    let (stem, ext) = match s.rsplit_once('.') { Some((a, b)) if !a.is_empty() && b.chars().count() <= 12 => (a, format!(".{b}")), _ => (s, String::new()) };
    let mut stem: String = stem.chars().take(140).collect();
    // names Windows keeps for devices ("con.pdf" can't be written)
    let dev = stem.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    if matches!(dev.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (dev.len() == 4 && (dev.starts_with("COM") || dev.starts_with("LPT")) && dev.as_bytes()[3].is_ascii_digit()) { stem.insert(0, '_'); }
    stem + &ext
}

// ---------------------------------------------------------------- compose side

/// Parse what the user typed in To/Cc: "Anna <a@x.de>, b@y.com; c@z" → [(name, addr)].
pub fn parse_addresses(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut in_angle = false;
    for c in s.chars() {
        match c {
            '"' => { in_q = !in_q; cur.push(c); }
            '<' if !in_q => { in_angle = true; cur.push(c); }
            '>' if !in_q => { in_angle = false; cur.push(c); }
            ',' | ';' | '\n' if !in_q && !in_angle => { push_addr(&cur, &mut out); cur.clear(); }
            _ => cur.push(c),
        }
    }
    push_addr(&cur, &mut out);
    out
}

/// Line breaks (from a mailto: link, say) would start a new header.
fn one_line(s: &str) -> String { s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect() }

fn push_addr(s: &str, out: &mut Vec<(String, String)>) {
    let s = one_line(s);
    let s = s.trim();
    if s.is_empty() { return; }
    if let (Some(a), Some(b)) = (s.rfind('<'), s.rfind('>')) {
        if a < b {
            let name = s[..a].trim().trim_matches('"').trim().to_string();
            out.push((name, s[a + 1..b].trim().to_string()));
            return;
        }
    }
    // several bare addresses separated by spaces
    for w in s.split_whitespace() { out.push((String::new(), w.trim_matches(['<', '>']).to_string())); }
}

pub fn valid_address(a: &str) -> bool {
    let Some((l, d)) = a.rsplit_once('@') else { return false };
    !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && !a.contains(char::is_whitespace)
}

pub fn format_addresses(v: &[(String, String)]) -> String {
    v.iter().map(|(n, a)| if n.is_empty() { a.clone() } else { format!("{n} <{a}>") }).collect::<Vec<_>>().join(", ")
}

pub struct Outgoing<'a> {
    pub from: (&'a str, &'a str),
    pub to: Vec<(String, String)>,
    pub cc: Vec<(String, String)>,
    /// Drafts only, so reopening one still knows its Bcc. Must be empty for a message that is sent.
    pub bcc: Vec<(String, String)>,
    pub subject: &'a str,
    pub text: String,
    pub html: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub attachments: Vec<(String, String, Vec<u8>)>,
    pub msgid: String,
}

/// RFC 5322 message (CRLF). For sending, callers leave `bcc` empty and add those addresses to the SMTP recipients only.
pub fn build(o: Outgoing) -> Vec<u8> {
    use mail_builder::MessageBuilder;
    use mail_builder::headers::address::Address as A;
    let list = |v: &[(String, String)]| -> A<'static> {
        A::new_list(v.iter().map(|(n, a)| if n.is_empty() { A::new_address(None::<String>, a.clone()) } else { A::new_address(Some(n.clone()), a.clone()) }).collect())
    };
    let mut b = MessageBuilder::new()
        .from(A::new_address(if o.from.0.is_empty() { None } else { Some(one_line(o.from.0)) }, o.from.1.to_string()))
        .subject(one_line(o.subject))
        .message_id(o.msgid.clone())
        .date(super::util::now())
        .header("User-Agent", mail_builder::headers::text::Text::new("Cosmos Mail"));
    if !o.to.is_empty() { b = b.to(list(&o.to)); }
    if !o.cc.is_empty() { b = b.cc(list(&o.cc)); }
    if !o.bcc.is_empty() { b = b.bcc(list(&o.bcc)); }
    if let Some(irt) = o.in_reply_to { b = b.in_reply_to(irt); }
    if !o.references.is_empty() { b = b.references(o.references.clone()); }
    b = b.text_body(o.text).html_body(o.html);
    for (name, ct, data) in o.attachments { b = b.attachment(ct, name, data); }
    b.write_to_vec().unwrap_or_default()
}

/// Envelope recipients that the headers don't show: the Bcc of a message waiting in the outbox.
pub fn hidden_rcpts(rcpts: &[String], to: &[(String, String)], cc: &[(String, String)]) -> Vec<(String, String)> {
    rcpts.iter().filter(|r| !to.iter().chain(cc).any(|(_, a)| a.eq_ignore_ascii_case(r))).map(|r| (String::new(), r.clone())).collect()
}

/// New Message-ID on the sender's domain.
pub fn new_msgid(from: &str) -> String {
    let dom = from.rsplit('@').next().filter(|d| d.contains('.')).unwrap_or("galaxy-mail.local");
    format!("{}.{}@{dom}", super::util::rand_id(10), super::util::now())
}

/// MIME type by file extension (attachments).
pub fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg", "png" => "image/png", "gif" => "image/gif", "webp" => "image/webp", "heic" => "image/heic",
        "bmp" => "image/bmp", "tif" | "tiff" => "image/tiff", "svg" => "image/svg+xml",
        "mp4" => "video/mp4", "mov" => "video/quicktime", "mkv" => "video/x-matroska", "webm" => "video/webm",
        "mp3" => "audio/mpeg", "m4a" => "audio/mp4", "wav" => "audio/wav", "ogg" => "audio/ogg",
        "pdf" => "application/pdf", "zip" => "application/zip", "7z" => "application/x-7z-compressed",
        "txt" | "log" => "text/plain", "csv" => "text/csv", "html" | "htm" => "text/html", "json" => "application/json",
        "doc" => "application/msword", "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel", "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint", "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "eml" => "message/rfc822", "ics" => "text/calendar",
        _ => "application/octet-stream",
    }
}

/// A mailto: URL (RFC 6068) → (to, cc, bcc, subject, body).
#[derive(Default, Debug, PartialEq)]
pub struct Mailto { pub to: String, pub cc: String, pub bcc: String, pub subject: String, pub body: String }

pub fn parse_mailto(url: &str) -> Option<Mailto> {
    let rest = url.trim().strip_prefix("mailto:").or_else(|| url.trim().strip_prefix("MAILTO:"))?;
    let (to, q) = rest.split_once('?').unwrap_or((rest, ""));
    let mut m = Mailto { to: super::util::pct_decode(to, false), ..Default::default() };
    for (k, v) in q.split('&').filter_map(|p| p.split_once('=')) {
        let v = super::util::pct_decode(v, false);
        match k.to_ascii_lowercase().as_str() {
            "to" => { if !m.to.is_empty() { m.to.push_str(", "); } m.to.push_str(&v); }
            "cc" => m.cc = v,
            "bcc" => m.bcc = v,
            "subject" => m.subject = v,
            "body" => m.body = v.replace("\r\n", "\n"),
            _ => {}
        }
    }
    Some(m)
}

/// "Re: " / "Fwd: " without stacking ("Re: Re: AW: x" → "Re: x").
pub fn prefixed_subject(prefix: &str, subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        let cut = ["re:", "aw:", "fwd:", "fw:", "wg:", "sv:", "antw:"].iter().find(|p| lower.starts_with(*p)).map(|p| p.len());
        match cut { Some(n) => s = s[n..].trim_start(), None => break }
    }
    format!("{prefix} {s}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_extra_headers() {
        let m = parse_mailto("mailto:a@example.com?subject=Hi%0D%0ABcc:%20evil@example.com&cc=b@example.com%0D%0AX-Evil:1").unwrap();
        let raw = build(Outgoing { from: ("Max\r\nX-Evil: 1", "max@example.com"), to: parse_addresses(&m.to), cc: parse_addresses(&m.cc), bcc: vec![], subject: &m.subject,
            text: String::new(), html: String::new(), in_reply_to: None, references: vec![], attachments: vec![], msgid: "1@example.com".into() });
        let raw = String::from_utf8(raw).unwrap();
        assert!(!raw.lines().any(|l| l.starts_with("Bcc:") || l.starts_with("X-Evil")), "{raw}");
    }

    #[test]
    fn file_names() {
        assert_eq!(sanitize_filename("a/b:c.pdf"), "a_b_c.pdf");
        assert_eq!(sanitize_filename("con.pdf"), "_con.pdf");
        assert_eq!(sanitize_filename("Company.pdf"), "Company.pdf");
        assert!(sanitize_filename(&format!("{}.docx", "x".repeat(400))).ends_with("x.docx"));
        assert_eq!(sanitize_filename(" .. "), "attachment");
    }

    #[test]
    fn addresses() {
        let v = parse_addresses("Anna Müller <anna@x.de>, b@y.com; \"Doe, John\" <j@z.org>");
        assert_eq!(v, vec![("Anna Müller".into(), "anna@x.de".into()), ("".into(), "b@y.com".into()), ("Doe, John".into(), "j@z.org".into())]);
        assert!(valid_address("a@b.de"));
        assert!(!valid_address("a@b"));
    }
    #[test]
    fn mailto() {
        let m = parse_mailto("mailto:a@b.de,c@d.de?subject=Hi%20there&body=Line1%0D%0ALine2&cc=e@f.de").unwrap();
        assert_eq!(m.to, "a@b.de,c@d.de");
        assert_eq!(m.subject, "Hi there");
        assert_eq!(m.body, "Line1\nLine2");
        assert_eq!(m.cc, "e@f.de");
        assert_eq!(prefixed_subject("Re:", "AW: Re: Treffen"), "Re: Treffen");
    }
    #[test]
    fn summary_and_build() {
        let hdr = b"From: \"Anna\" <anna@x.de>\r\nTo: max@y.de\r\nSubject: =?UTF-8?Q?Gr=C3=BC=C3=9Fe?=\r\nMessage-ID: <m2@x.de>\r\nReferences: <m0@x.de> <m1@x.de>\r\nIn-Reply-To: <m1@x.de>\r\nDate: Mon, 21 Dec 2026 10:00:00 +0100\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n";
        let n = summarize(7, hdr, vec!["\\Seen".into()], 100, 0, None);
        assert_eq!(n.subject, "Grüße");
        assert_eq!(n.from_name, "Anna");
        assert_eq!(n.thread, "m0@x.de");
        assert!(n.attach);
        let raw = build(Outgoing { from: ("Max", "max@y.de"), to: vec![("".into(), "anna@x.de".into())], cc: vec![], bcc: vec![],
            subject: "Re: Grüße", text: "Hallo".into(), html: "<p>Hallo</p>".into(), in_reply_to: Some("m2@x.de".into()),
            references: vec!["m0@x.de".into(), "m2@x.de".into()], attachments: vec![("a.txt".into(), "text/plain".into(), b"x".to_vec())], msgid: "id1@y.de".into() });
        let b = parse_body(&raw);
        assert_eq!(b.subject, "Re: Grüße");
        assert_eq!(b.attachments.len(), 1);
        assert!(b.html.unwrap().contains("Hallo"));
        assert_eq!(b.refs.len(), 2);
        assert!(b.bcc.is_empty());
        assert!(!String::from_utf8_lossy(&raw).to_ascii_lowercase().contains("bcc:"));
    }
    #[test]
    fn draft_keeps_bcc_and_markup() {
        let body = "Hi **Anna**, see [site](https://x.de)\r\n\r\n-- \r\nMax";
        let p = |n: &str, a: &str| (n.to_string(), a.to_string());
        let raw = build(Outgoing { from: ("Max", "max@y.de"), to: vec![p("", "anna@x.de")], cc: vec![], bcc: vec![p("Tom", "tom@z.de")],
            subject: "Draft", text: body.into(), html: "<p>Hi</p>".into(), in_reply_to: None, references: vec![],
            attachments: vec![("image.png".into(), "image/png".into(), b"one".to_vec()), ("image.png".into(), "image/png".into(), b"two".to_vec())], msgid: "d1@y.de".into() });
        let b = parse_body(&raw);
        assert_eq!(b.bcc, vec![p("Tom", "tom@z.de")]);
        assert_eq!(b.text.unwrap().trim_end(), body);
        assert_eq!(b.attachments.iter().map(|a| a.data.clone()).collect::<Vec<_>>(), vec![b"one".to_vec(), b"two".to_vec()]);
    }
    #[test]
    fn outbox_bcc() {
        let p = |a: &str| (String::new(), a.to_string());
        let r = ["Anna@x.de".to_string(), "c@x.de".into(), "tom@z.de".into()];
        assert_eq!(hidden_rcpts(&r, &[p("anna@x.de")], &[p("c@x.de")]), vec![p("tom@z.de")]);
    }
}
