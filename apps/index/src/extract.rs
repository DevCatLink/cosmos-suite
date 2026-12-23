//! Document text: PDFs (Rust extractor; scanned pages rendered at 150 dpi with Windows.Data.Pdf and
//! read with Windows OCR), .docx (zip + XML), .txt/.md.
//!
//! PDFs are parsed in a child process (`GalaxyIndex.exe --extract <file>`): a malformed PDF can make
//! a parser panic, loop or eat memory, and with the child it only costs that one file.

use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Longest text kept per document (enough for summaries and search; bounds RAM and index size).
pub const MAX_CHARS: usize = 200_000;
/// Scanned pages read with OCR per PDF (OCR costs ~0.5-1 s per page on the oldest laptop).
pub const MAX_OCR_PAGES: u32 = 20;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Extracted {
    pub pages: u32,
    pub text: String,
    /// Pages whose text came from OCR.
    pub ocr_pages: u32,
    pub ms: f64,
}

pub fn is_doc(path: &Path, with_text_files: bool) -> bool {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("pdf") => true,
        Some("docx" | "txt" | "md") => with_text_files,
        _ => false,
    }
}

pub fn kind_of(path: &Path) -> &'static str {
    if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf")) { "pdf" } else { "file" }
}

/// Most memory the child may use for one PDF.
const MAX_MEMORY: usize = 2 << 30;

/// Extract via a child process with a time and memory limit (PDF) or directly (other types).
/// `stop` is asked often; when it says so, the child is ended and the result is an error.
pub fn extract(path: &Path, ocr: bool, timeout: Duration, stop: &dyn Fn() -> bool) -> Result<Extracted, String> {
    if kind_of(path) != "pdf" { return extract_here(path, false); }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--extract").arg(path).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    if ocr { cmd.arg("--ocr"); }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || { let mut s = Vec::new(); let _ = out.read_to_end(&mut s); s });
    let until = Instant::now() + timeout;
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            let s = reader.join().unwrap_or_default();
            if !st.success() && s.is_empty() { return Err("Couldn't read this PDF (damaged or unsupported).".into()); }
            let v: Result<Extracted, String> = serde_json::from_slice::<serde_json::Value>(&s).map_err(|_| "Couldn't read this PDF.".to_string())
                .and_then(|v| match v.get("error").and_then(|e| e.as_str()) { Some(e) => Err(e.to_string()), None => serde_json::from_value(v).map_err(|e| e.to_string()) });
            return v;
        }
        let end = if stop() { "Stopped." } else if Instant::now() > until { "Reading this PDF took too long." }
            else if crate::sys::child_memory(&child) > MAX_MEMORY { "Reading this PDF needs too much memory." } else { "" };
        if !end.is_empty() {
            let _ = child.kill();
            return Err(end.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `--extract` entry point (child process): prints one JSON object.
pub fn child_main(path: &Path, ocr: bool) {
    crate::sys::com_init();
    let v = match extract_here(path, ocr) {
        Ok(x) => serde_json::to_value(x).unwrap(),
        Err(e) => serde_json::json!({ "error": e }),
    };
    println!("{v}");
}

pub fn extract_here(path: &Path, ocr: bool) -> Result<Extracted, String> {
    let t = Instant::now();
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    let mut x = match ext.as_str() {
        "pdf" => pdf(path, ocr)?,
        "docx" => Extracted { pages: 0, text: docx(path)?, ..Default::default() },
        _ => Extracted { pages: 0, text: plain(path)?, ..Default::default() },
    };
    if meaningful(&x.text) == 0 { return Err("No text found in this file.".into()); }
    cap(&mut x.text);
    x.ms = t.elapsed().as_secs_f64() * 1000.0;
    Ok(x)
}

fn cap(s: &mut String) {
    if s.len() > MAX_CHARS {
        let mut cut = MAX_CHARS;
        while !s.is_char_boundary(cut) { cut -= 1; }
        s.truncate(cut);
    }
}

fn meaningful(s: &str) -> usize { s.chars().filter(|c| c.is_alphanumeric()).count() }

fn pdf(path: &Path, ocr: bool) -> Result<Extracted, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let pages: Vec<String> = pdf_extract::extract_text_from_mem_by_pages(&bytes).unwrap_or_default();
    drop(bytes);
    let mut out = Extracted { pages: pages.len() as u32, ..Default::default() };
    let scanned: Vec<usize> = (0..pages.len()).filter(|&i| meaningful(&pages[i]) < 25).collect();
    let mut texts: Vec<String> = pages.into_iter().map(|p| clean(&p)).collect();
    // OCR the scanned pages: pages with an empty or near-empty text layer, or the whole file when the
    // extractor couldn't read it at all.
    let mut ocr_err = String::new();
    if ocr && (texts.is_empty() || !scanned.is_empty()) {
        match (crate::ocr::Ocr::new(), crate::ocr::Pdf::open(path)) {
            (Ok(engine), Ok(doc)) => {
                let n = doc.pages();
                if texts.len() != n as usize { texts.resize(n as usize, String::new()); out.pages = n; }
                let todo: Vec<usize> = (0..n as usize).filter(|&i| meaningful(&texts[i]) < 25).collect();
                for i in todo.into_iter().take(MAX_OCR_PAGES as usize) {
                    match doc.ocr_page(&engine, i as u32, 150.0) {
                        Ok(t) if meaningful(&t) > meaningful(&texts[i]) => { texts[i] = t; out.ocr_pages += 1; }
                        Ok(_) => {}
                        Err(e) => ocr_err = e,
                    }
                }
            }
            (Err(e), _) | (_, Err(e)) => ocr_err = e,
        }
    }
    if texts.iter().all(|t| meaningful(t) == 0) {
        // never index a document as empty: say why, so it shows up in text.jsonl as an error
        return Err(if ocr_err.is_empty() { "No text found in this PDF.".into() } else { format!("No text found in this PDF (OCR: {ocr_err}).") });
    }
    out.text = texts.join("\n\n");
    Ok(out)
}

/// Undo the extractor's layout artefacts: hyphenated line breaks, runs of spaces.
fn clean(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut lines = s.lines().map(str::trim_end).peekable();
    while let Some(l) = lines.next() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() { if !o.ends_with("\n\n") && !o.is_empty() { o.push('\n'); } continue; }
        if let Some(stem) = l.strip_suffix('-')
            && lines.peek().is_some_and(|n| n.trim_start().chars().next().is_some_and(|c| c.is_lowercase())) { o.push_str(stem); continue; }
        o.push_str(&l);
        o.push('\n');
    }
    o
}

fn plain(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut b = Vec::new();
    f.by_ref().take(4 << 20).read_to_end(&mut b).map_err(|e| e.to_string())?;
    Ok(decode(&b))
}

/// Text file bytes → text with plain line ends: UTF-16 with a byte order mark, UTF-8, otherwise the
/// Western Windows code page (older German text files).
fn decode(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<u16>>());
    let s = match b {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
            match std::str::from_utf8(b) {
                Ok(s) => s.to_string(),
                // only the last character is cut in half (we read the first 4 MB)
                Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(),
                // UTF-8 with a damaged place
                Err(e) if !b[..e.valid_up_to()].is_ascii() => String::from_utf8_lossy(b).into_owned(),
                Err(_) => b.iter().map(|c| match c { 0x80..=0x9F => CP1252[*c as usize - 0x80], c => *c as char }).collect(),
            }
        }
    };
    s.replace("\r\n", "\n")
}

/// Windows-1252 from 0x80 to 0x9F; the rest is the same as Unicode.
const CP1252: [char; 32] = ['€', ' ', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', ' ', 'Ž', ' ',
    ' ', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', ' ', 'ž', 'Ÿ'];

/// Paragraph text of a Word document (word/document.xml: `<w:t>` runs, `</w:p>` = new line).
fn docx(path: &Path) -> Result<String, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "Not a Word document.".to_string())?;
    let mut xml = String::new();
    z.by_name("word/document.xml").map_err(|_| "Not a Word document.".to_string())?
        .take(32 << 20).read_to_string(&mut xml).map_err(|e| e.to_string())?;
    let mut out = String::new();
    let mut i = 0;
    while let Some(p) = xml[i..].find('<') {
        let start = i + p;
        let Some(e) = xml[start..].find('>') else { break };
        let tag = &xml[start + 1..start + e];
        let end = start + e + 1;
        if (tag.starts_with("w:t ") || tag == "w:t") && !tag.ends_with('/') {
            if let Some(close) = xml[end..].find("</w:t>") {
                out.push_str(&unescape(&xml[end..end + close]));
                i = end + close + 6;
                continue;
            }
        } else if tag == "/w:p" { out.push('\n'); }
        else if tag.starts_with("w:tab") || tag.starts_with("w:br") { out.push(if tag.starts_with("w:tab") { '\t' } else { '\n' }); }
        i = end;
    }
    Ok(out)
}

fn unescape(s: &str) -> String {
    if !s.contains('&') { return s.to_string(); }
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        o.push_str(&rest[..p]);
        let r = &rest[p..];
        let Some(semi) = r.find(';') else { o.push_str(r); return o };
        let ent = &r[1..semi];
        let c = match ent {
            "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c { Some(c) => { o.push(c); rest = &r[semi + 1..]; } None => { o.push('&'); rest = &r[1..]; } }
    }
    o.push_str(rest);
    o
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_files_of_all_ages() {
        let d = super::decode;
        assert_eq!(d("Grüße\r\n\r\nzwei".as_bytes()), "Grüße\n\nzwei");
        assert_eq!(d(b"\xEF\xBB\xBFGr\xC3\xBC"), "Grü"); // UTF-8 with a mark, and cut off in the middle:
        assert_eq!(d(b"Gr\xC3\xBC\xC3"), "Grü");
        assert_eq!(d(b"Gr\xFC\xDFe \x84Rechnung\x93 5 \x80"), "Grüße „Rechnung“ 5 €"); // Windows-1252
        assert_eq!(d(b"\xFF\xFEG\0\xFC\0"), "Gü");
        assert_eq!(d(b"\xFE\xFF\0G\0\xFC"), "Gü");
        assert_eq!(d(b"Gr\xC3\xBC \xFF \xC3\xBC"), "Grü \u{FFFD} ü");
        assert_eq!(d(b""), "");
    }
}
