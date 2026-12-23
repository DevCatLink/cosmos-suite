//! Client for Cosmos Index (on-device AI search: "cat on a tree").
//! Protocol: named pipe `\\.\pipe\GalaxyIndex-<user SID>`, one JSON object per line:
//! `{"t":"search","q":"…","kinds":["image"],"limit":200}` → `{"t":"results","items":[{"path","kind","score",…}]}`.
//! If the pipe is missing, `GalaxyIndex.exe --serve` is started and the pipe is waited for (≤ 8 s).
//! Runs on a short-lived thread; the UI never waits for it.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Slot = Arc<Mutex<Option<(u64, Result<Vec<(PathBuf, f32)>, String>)>>>;

fn user_sid() -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), len, &mut len).is_ok();
        let _ = CloseHandle(tok);
        if !ok { return None; }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        LocalFree(Some(HLOCAL(s.0 as _)));
        out
    }
}

fn pipe_name() -> Option<String> { user_sid().map(|sid| format!(r"\\.\pipe\GalaxyIndex-{sid}")) }

fn connect(name: &str) -> std::io::Result<std::fs::File> { std::fs::OpenOptions::new().read(true).write(true).open(name) }

/// The server runs but every pipe instance is taken for a moment (ERROR_PIPE_BUSY).
fn busy(r: &std::io::Result<std::fs::File>) -> bool { r.as_ref().is_err_and(|e| e.raw_os_error() == Some(231)) }

/// A search that takes longer than this has failed (the first one loads the models).
const ANSWER_LIMIT: Duration = Duration::from_secs(90);

/// Search photos and videos by content. The answer lands in `slot` tagged with `serial`; `wake` repaints.
pub fn search(query: String, serial: u64, slot: Slot, wake: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        // the pipe has no read timeout, so a second thread asks and this one watches the clock
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(ask(&query)); });
        let r = rx.recv_timeout(ANSWER_LIMIT).unwrap_or_else(|_| Err("Cosmos Index didn't answer.".into()));
        let mut s = slot.lock().unwrap();
        // a late answer to an older question never replaces a newer one
        if s.as_ref().is_none_or(|x| x.0 < serial) { *s = Some((serial, r)); }
        drop(s);
        wake();
    });
}

fn ask(query: &str) -> Result<Vec<(PathBuf, f32)>, String> {
    let name = pipe_name().ok_or("Couldn't identify the Windows user.")?;
    let mut f = connect(&name);
    if f.is_err() {
        // start the index server (unless it's only busy) and wait for its pipe
        if !busy(&f) {
            let exe = crate::sys::sibling("GalaxyIndex");
            std::process::Command::new(&exe).arg("--serve").spawn().map_err(|e| format!("Couldn't start Cosmos Index: {e}"))?;
        }
        let until = Instant::now() + Duration::from_secs(8);
        while f.is_err() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(150));
            f = connect(&name);
        }
    }
    let mut f = f.map_err(|_| "Cosmos Index didn't answer.")?;
    let req = serde_json::json!({ "t": "search", "q": query, "kinds": ["image"], "limit": 300 });
    writeln!(f, "{req}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(f).read_line(&mut line).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&line).map_err(|_| "Cosmos Index sent an unexpected answer.".to_string())?;
    if let Some(e) = v.get("error").and_then(|e| e.as_str()) { return Err(e.to_string()); }
    Ok(v.get("items").and_then(|i| i.as_array()).map(|a| a.iter().filter_map(|it| {
        Some((PathBuf::from(it.get("path")?.as_str()?), it.get("score").and_then(|s| s.as_f64()).unwrap_or(0.0) as f32))
    }).collect()).unwrap_or_default())
}
