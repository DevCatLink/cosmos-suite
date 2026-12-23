//! Client for Cosmos Index, the on-device AI search of Cosmos Suite ("cat on a tree", PDF summaries).
//!
//! Dependency-light on purpose (std + serde_json, a few raw Win32 imports) so every Cosmos app can
//! use it without pulling in the `windows` crate features it doesn't otherwise need.
//!
//! Protocol (SUITE.md "Cosmos Index"): per-user named pipe `\\.\pipe\GalaxyIndex-<user SID>`, one JSON
//! object per line, one answer line per request. If the pipe is absent the client starts
//! `<own exe dir>\..\GalaxyIndex\GalaxyIndex.exe --serve` and waits for the pipe.
//!
//! All calls block: run them on a worker thread, never on a UI thread.
//!
//! ```ignore
//! let hits = galaxy_index_client::search("Katze auf einem Baum", &[Kind::Image], 30)?;
//! let s = galaxy_index_client::summary(Path::new(r"C:\Users\…\Rechnung.pdf"))?;
//! ```

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// What a hit is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Photo (or video, by its Gallery thumbnail) matched by content, OCR text or name.
    Image,
    /// PDF matched by text, meaning or name.
    Pdf,
    /// Other indexed documents (.txt, .md, .docx).
    File,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self { Kind::Image => "image", Kind::Pdf => "pdf", Kind::File => "file" }
    }
}

/// One search result.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hit {
    pub path: PathBuf,
    pub kind: Kind,
    /// 0..1, higher is better; comparable across kinds of the same query only.
    pub score: f32,
    /// Cosmos Gallery's cached thumbnail (images/videos), if it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<PathBuf>,
    /// Matching text (OCR line, PDF sentence or summary start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Why it matched: "content", "text", "name" (several joined with "+").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A document summary.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    /// 3–5 sentences in the document's language.
    pub text: String,
    pub pages: u32,
    /// "extractive" (instant, no model) or the LLM used, e.g. "qwen2.5-0.5b-instruct-q4_k_m".
    pub model: String,
    /// "de", "en", … (best guess).
    #[serde(default)]
    pub lang: String,
    /// The PDF had scanned pages that were read with OCR.
    #[serde(default)]
    pub ocr: bool,
}

impl Summary {
    /// Where the summary came from, in plain words for the line under it
    /// ("Quick summary", "AI summary · on this device", "… · from scanned pages").
    pub fn source_label(&self) -> String {
        let base = if self.model == "extractive" || self.model.is_empty() { "Quick summary" } else { "AI summary · on this device" };
        if self.ocr { format!("{base} · from scanned pages") } else { base.to_string() }
    }
    /// True for the instant (non-AI) summary: offer "Better summary" (`summarize_with_ai`).
    pub fn is_quick(&self) -> bool { self.model == "extractive" || self.model.is_empty() }
}

impl Hit {
    /// Why it matched, in plain words ("Matches the picture", "Text inside", "File name").
    pub fn reason_label(&self) -> Option<&'static str> {
        let w = self.why.as_deref()?;
        Some(if w.contains("content") { if self.kind == Kind::Image { "Matches the picture" } else { "Matches the meaning" } }
             else if w.contains("text") { "Text inside" }
             else if w.contains("name") { "File name" }
             else { return None })
    }
}

#[derive(Debug, Clone)]
pub enum Error {
    /// Cosmos Index isn't installed next to this app (hide the feature).
    NotInstalled,
    /// The models for this feature aren't downloaded yet (offer "Download AI models" →
    /// `GalaxyIndex.exe --install-models <pack>` or Cosmos Settings).
    NoModels(String),
    /// Anything else, as a sentence that can be shown to the user.
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotInstalled => f.write_str("Cosmos Index isn't installed."),
            // the pack id stays in the variant for callers; the sentence is for people
            Error::NoModels(_) => f.write_str("The AI search models aren't downloaded yet."),
            Error::Other(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Error {}

/// Search photos, PDFs and documents. `kinds` empty = all kinds.
pub fn search(query: &str, kinds: &[Kind], limit: usize) -> Result<Vec<Hit>, Error> {
    let kinds: Vec<&str> = kinds.iter().map(|k| k.as_str()).collect();
    let v = request(&serde_json::json!({ "t": "search", "q": query, "kinds": kinds, "limit": limit }), Duration::from_secs(20))?;
    serde_json::from_value(v.get("items").cloned().unwrap_or_default()).map_err(|e| Error::Other(e.to_string()))
}

/// Summary of a PDF (or .docx/.txt/.md). Answers instantly with the cached or extractive summary.
pub fn summary(path: &Path) -> Result<Summary, Error> {
    let v = request(&serde_json::json!({ "t": "summary", "path": path }), Duration::from_secs(60))?;
    serde_json::from_value(v).map_err(|e| Error::Other(e.to_string()))
}

/// The "Summarize" button: an abstractive summary from the local LLM (slow: seconds to a minute,
/// runs even on battery because the user asked for it). Falls back to the extractive summary when no
/// LLM pack is installed (`model` then says "extractive").
pub fn summarize_with_ai(path: &Path) -> Result<Summary, Error> {
    let v = request(&serde_json::json!({ "t": "summary", "path": path, "llm": true }), Duration::from_secs(300))?;
    serde_json::from_value(v).map_err(|e| Error::Other(e.to_string()))
}

/// Index status for settings pages: counts, installed packs, backend, paused reason.
pub fn status() -> Result<serde_json::Value, Error> {
    request(&serde_json::json!({ "t": "status" }), Duration::from_secs(10))
}

/// "Index now": start indexing immediately (ignores the idle rule, still EcoQoS + pauses on battery < 30 %).
pub fn index_now() -> Result<(), Error> {
    request(&serde_json::json!({ "t": "index_now" }), Duration::from_secs(10)).map(|_| ())
}

/// Make sure the query server runs (start it if needed). Call early (e.g. when the search box
/// gets focus) to hide the model load time.
pub fn ensure_server() -> Result<(), Error> {
    connect(Duration::from_secs(10)).map(|_| ())
}

/// `\\.\pipe\GalaxyIndex-<SID>` of the current user (looked up once per process: every request
/// used to open the process token again).
pub fn pipe_name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| sys::user_sid().map(|sid| format!(r"\\.\pipe\GalaxyIndex-{sid}"))).clone()
}

/// Where GalaxyIndex.exe is expected: next to the calling app's folder (`..\GalaxyIndex\`), or the
/// calling exe's own folder (GalaxyIndex itself, tools).
pub fn index_exe() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    [dir.join("GalaxyIndex.exe"), dir.parent()?.join("GalaxyIndex").join("GalaxyIndex.exe")].into_iter().find(|p| p.exists())
}

/// Send one request and return the answer object (errors in the answer become `Err`).
pub fn request(req: &serde_json::Value, timeout: Duration) -> Result<serde_json::Value, Error> {
    let f = connect(Duration::from_secs(10))?;
    let line = req.to_string();
    // The pipe has no read timeout: answer on a helper thread and give up after `timeout`.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("galaxy-index-client".into()).stack_size(256 * 1024).spawn(move || {
        let r = (|| -> Result<String, String> {
            let mut f = f;
            f.write_all(line.as_bytes()).and_then(|_| f.write_all(b"\n")).map_err(|e| e.to_string())?;
            let mut answer = String::new();
            BufReader::new(f).read_line(&mut answer).map_err(|e| e.to_string())?;
            Ok(answer)
        })();
        let _ = tx.send(r);
    }).map_err(|e| Error::Other(e.to_string()))?;
    let answer = rx.recv_timeout(timeout).map_err(|_| Error::Other("Cosmos Index didn't answer in time.".into()))?.map_err(Error::Other)?;
    let v: serde_json::Value = serde_json::from_str(&answer).map_err(|_| Error::Other("Cosmos Index sent an unexpected answer.".into()))?;
    if let Some(p) = v.get("needs_models").and_then(|p| p.as_str()) { return Err(Error::NoModels(p.to_string())); }
    if let Some(e) = v.get("error").and_then(|e| e.as_str()) { return Err(Error::Other(e.to_string())); }
    Ok(v)
}

/// Start `exe` on its own: it gets none of our output handles. Otherwise a script that reads the
/// output of a command would wait until the server or worker started by it ends.
pub fn spawn_detached(exe: &Path, args: &[&str]) -> std::io::Result<()> { sys::spawn_detached(exe, args) }

fn open(name: &str) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).write(true).open(name)
}

fn connect(wait: Duration) -> Result<std::fs::File, Error> {
    let name = pipe_name().ok_or_else(|| Error::Other("Couldn't identify the Windows user.".into()))?;
    let mut started = false;
    let until = Instant::now() + wait;
    loop {
        match open(&name) {
            Ok(f) => return Ok(f),
            // ERROR_PIPE_BUSY: every instance is serving someone; the server makes a new one at once.
            Err(e) if e.raw_os_error() == Some(231) => {}
            Err(_) if !started => {
                let exe = index_exe().ok_or(Error::NotInstalled)?;
                spawn_detached(&exe, &["--serve"]).map_err(|e| Error::Other(format!("Couldn't start Cosmos Index: {e}")))?;
                started = true;
            }
            Err(_) => {}
        }
        if Instant::now() >= until { return Err(Error::Other("Cosmos Index didn't start.".into())); }
        std::thread::sleep(Duration::from_millis(60));
    }
}

#[cfg(windows)]
mod sys {
    use std::os::windows::process::CommandExt;
    use std::path::Path;

    type Handle = *mut core::ffi::c_void;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(token: Handle, class: i32, info: *mut u8, len: u32, ret: *mut u32) -> i32;
        fn ConvertSidToStringSidW(sid: *mut core::ffi::c_void, out: *mut *mut u16) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn GetStdHandle(which: u32) -> Handle;
        fn SetHandleInformation(h: Handle, mask: u32, flags: u32) -> i32;
        fn LocalFree(p: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }

    /// String SID ("S-1-5-21-…") of the user running this process.
    pub fn user_sid() -> Option<String> {
        const TOKEN_QUERY: u32 = 8;
        const TOKEN_USER: i32 = 1;
        unsafe {
            let mut tok: Handle = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 { return None; }
            let mut len = 0u32;
            GetTokenInformation(tok, TOKEN_USER, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let ok = GetTokenInformation(tok, TOKEN_USER, buf.as_mut_ptr() as *mut u8, len, &mut len) != 0;
            CloseHandle(tok);
            if !ok { return None; }
            // TOKEN_USER { SID_AND_ATTRIBUTES { PSID Sid; DWORD Attributes } }
            let sid = *(buf.as_ptr() as *const *mut core::ffi::c_void);
            let mut s: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut s) == 0 || s.is_null() { return None; }
            let mut n = 0;
            while *s.add(n) != 0 { n += 1; }
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
            LocalFree(s as _);
            Some(out)
        }
    }

    pub fn spawn_detached(exe: &Path, args: &[&str]) -> std::io::Result<()> {
        // GalaxyIndex.exe is a windows-subsystem exe (no console); this only guards older builds.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const HANDLE_FLAG_INHERIT: u32 = 1;
        // stdin, stdout, stderr: a new process inherits them even when its own are set to null
        for which in [-10i32, -11, -12] { unsafe { SetHandleInformation(GetStdHandle(which as u32), HANDLE_FLAG_INHERIT, 0); } }
        let null = std::process::Stdio::null;
        std::process::Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).stdin(null()).stdout(null()).stderr(null()).spawn().map(|_| ())
    }
}

#[cfg(not(windows))]
mod sys {
    pub fn user_sid() -> Option<String> { None }
    pub fn spawn_detached(_: &std::path::Path, _: &[&str]) -> std::io::Result<()> { Err(std::io::ErrorKind::Unsupported.into()) }
}
