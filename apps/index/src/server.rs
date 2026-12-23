//! `--serve`: the query server on `\\.\pipe\GalaxyIndex-<SID>` (current user only, no remote
//! clients). Newline-delimited JSON, one answer line per request, one thread per connection.
//! Started on demand by clients; exits after 2 minutes without requests, which unloads the models.
//!
//! Requests:
//! - `{"t":"search","q":"cat on a tree","kinds":["image","pdf","file"],"limit":30}`
//!   → `{"t":"results","items":[{"path","kind","score","thumb?","snippet?","why?"}],"ms":..}`
//! - `{"t":"summary","path":"x.pdf"[,"llm":true]}` → `{"t":"summary","text","pages","model","lang","ocr"}`
//! - `{"t":"status"}` → counts, packs, backend, worker state
//! - `{"t":"index_now"}` → starts/wakes the worker
//! - `{"t":"ping"}` → `{"t":"pong"}`
//!
//! Errors: `{"t":"error","error":"…"}`; missing models: `{"t":"error","needs_models":"vision","error":"…"}`.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::*;
use windows::core::HSTRING;

use crate::search::Core;
use crate::store::TextRec;

const IDLE_EXIT: Duration = Duration::from_secs(120);

struct Shared {
    core: Mutex<Core>,
    llm: Mutex<Option<crate::models::llm::Llm>>,
    last: AtomicI64,
    busy: AtomicUsize,
    started: Instant,
}

fn now_ms(s: &Shared) -> i64 { s.started.elapsed().as_millis() as i64 }

pub fn serve_main() {
    let t0 = Instant::now();
    let Some(name) = crate::sys::pipe_name() else { return };
    let sid = name.trim_start_matches(r"\\.\pipe\GalaxyIndex-").to_string();
    crate::sys::com_init();
    let s = crate::settings::Settings::load();
    crate::models::set_threads(s.threads());
    let shared = Arc::new(Shared {
        core: Mutex::new(Core::open()),
        llm: Mutex::new(None),
        last: AtomicI64::new(0),
        busy: AtomicUsize::new(0),
        started: Instant::now(),
    });
    // Create the first pipe instance before loading anything, so clients can connect at once;
    // their first request waits for the encoders below (core lock).
    let first = match create_pipe(&name, &sid, true) {
        Ok(h) => h,
        Err(_) => return, // another server owns the pipe
    };
    galaxy_update::app_start(crate::UPDATE_ID, env!("CARGO_PKG_VERSION"));
    {
        let sh = shared.clone();
        let mut core = sh.core.lock().unwrap();
        let loads = core.load_encoders(false);
        let mut ev = loads.clone();
        ev["total_ms"] = json!(crate::perf::round1(t0.elapsed().as_secs_f64() * 1000.0));
        crate::perf::event("cold_start", ev);
    }
    galaxy_update::mark_started_ok(crate::UPDATE_ID); // pipe up, encoders loaded
    // idle exit
    {
        let sh = shared.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            let idle = now_ms(&sh) - sh.last.load(Ordering::Relaxed);
            if sh.busy.load(Ordering::Relaxed) == 0 && idle > IDLE_EXIT.as_millis() as i64 {
                // install a staged update (downloaded by Cosmos Taskbar's daily check) once we're gone
                if galaxy_update::update_ready(crate::UPDATE_ID, env!("CARGO_PKG_VERSION")).is_some() {
                    galaxy_update::spawn_apply(crate::UPDATE_ID, false, &[]);
                }
                std::process::exit(0);
            }
        });
    }
    let mut h = first;
    loop {
        let connected = unsafe { ConnectNamedPipe(h, None) }.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if connected {
            let sh = shared.clone();
            let raw = h.0 as usize;
            std::thread::Builder::new().name("client".into()).stack_size(2 << 20).spawn(move || {
                let f = unsafe { std::fs::File::from_raw_handle(raw as _) };
                client(sh, f);
            }).ok();
        } else {
            unsafe { let _ = CloseHandle(h); }
        }
        h = match create_pipe(&name, &sid, false) { Ok(h) => h, Err(_) => { std::thread::sleep(Duration::from_millis(200)); continue; } };
    }
}

fn create_pipe(name: &str, sid: &str, first: bool) -> Result<HANDLE, String> {
    unsafe {
        // Only this user (and SYSTEM) may connect.
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)"));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let mut mode = PIPE_ACCESS_DUPLEX;
        if first { mode |= FILE_FLAG_FIRST_PIPE_INSTANCE; }
        let h = CreateNamedPipeW(&HSTRING::from(name), mode, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES, 64 * 1024, 64 * 1024, 0, Some(&sa));
        let _ = windows::Win32::Foundation::LocalFree(Some(HLOCAL(sd.0)));
        if h == INVALID_HANDLE_VALUE { return Err("CreateNamedPipe failed".into()); }
        Ok(h)
    }
}

fn client(sh: Arc<Shared>, f: std::fs::File) {
    let mut w = match f.try_clone() { Ok(w) => w, Err(_) => return };
    let mut r = BufReader::new(f);
    let mut line = String::new();
    loop {
        line.clear();
        match r.read_line(&mut line) { Ok(0) | Err(_) => break, _ => {} }
        if line.len() > 1 << 20 { break; }
        sh.busy.fetch_add(1, Ordering::Relaxed);
        sh.last.store(now_ms(&sh), Ordering::Relaxed);
        let answer = match serde_json::from_str::<Value>(line.trim()) {
            Ok(req) => handle(&sh, &req),
            Err(_) => json!({ "t": "error", "error": "bad request" }),
        };
        sh.last.store(now_ms(&sh), Ordering::Relaxed);
        sh.busy.fetch_sub(1, Ordering::Relaxed);
        if writeln!(w, "{answer}").and_then(|_| w.flush()).is_err() { break; }
    }
}

fn handle(sh: &Shared, req: &Value) -> Value {
    match req["t"].as_str().unwrap_or("") {
        "ping" => json!({ "t": "pong" }),
        "search" => {
            let t = Instant::now();
            let q = req["q"].as_str().unwrap_or("").trim().to_string();
            if q.is_empty() { return json!({ "t": "results", "items": [] }); }
            let kinds: Vec<String> = req["kinds"].as_array().map(|a| a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let limit = req["limit"].as_u64().unwrap_or(30).clamp(1, 1000) as usize;
            let mut core = sh.core.lock().unwrap();
            if kinds.iter().any(|k| k == "image") && kinds.len() == 1 && core.clip.is_none() && core.images.count() == 0 {
                return json!({ "t": "error", "needs_models": "vision", "error": "Photo search needs the AI models (Cosmos Settings → Cosmos Index → Download)." });
            }
            match core.search(&q, &kinds, limit) {
                Ok(hits) => {
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    crate::perf::event("search", json!({ "ms": crate::perf::round1(ms), "hits": hits.len(), "images": core.images.count() }));
                    json!({ "t": "results", "items": crate::search::hits_json(&hits), "ms": crate::perf::round1(ms) })
                }
                Err(e) => json!({ "t": "error", "error": e }),
            }
        }
        "summary" => summary(sh, &PathBuf::from(req["path"].as_str().unwrap_or("")), req["llm"].as_bool().unwrap_or(false)),
        "status" => {
            let mut core = sh.core.lock().unwrap();
            let mut v = status_json();
            v["index"] = core.stats();
            v["simple"] = simple_status(&v);
            v["t"] = json!("status");
            v
        }
        "index_now" => {
            if !crate::sys::signal("GalaxyIndex-Now") { let _ = crate::sys::spawn_self(&["--worker", "--now"]); }
            json!({ "t": "ok" })
        }
        _ => json!({ "t": "error", "error": "unknown request" }),
    }
}

pub fn status_json() -> Value {
    let s = crate::settings::Settings::load();
    let p = crate::sys::power();
    let worker = crate::sys::instance_exists("GalaxyIndex-Worker");
    json!({ "packs": crate::install::summary(), "backend": s.backend, "best_backend": crate::bench::best_backend(),
        "bench_from_other_pc": crate::bench::from_other_pc(), "threads": s.threads(),
        "worker_running": worker, "ac": p.ac, "battery": p.percent, "metered": crate::sys::metered(),
        "llm": crate::models::llm::Llm::choose(&s.llm) })
}

/// One plain line + a state for the simple settings page (SUITE.md "Simplicity rule"):
/// `{"state":"needs_download"|"indexing"|"waiting_for_charger"|"ready","line":"…","photos":n,"documents":n}`.
pub fn simple_status(v: &Value) -> Value {
    let photos = v["index"]["images"].as_u64().unwrap_or(0);
    let docs = v["index"]["documents"].as_u64().unwrap_or(0);
    let has_models = v["packs"]["vision"]["installed"].as_bool() == Some(true);
    let w: Value = std::fs::read(crate::paths::state_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let running = v["worker_running"].as_bool() == Some(true);
    // plain words, rounded/grouped numbers, singular/plural (Simplicity rule)
    let n = |k: u64, one: &str, many: &str| format!("{} {}", crate::live::group(k as usize), if k == 1 { one } else { many });
    let what = match (photos, docs) {
        (0, 0) => None,
        (p, 0) => Some(n(p, "photo", "photos")),
        (0, d) => Some(n(d, "document", "documents")),
        (p, d) => Some(format!("{} and {}", n(p, "photo", "photos"), n(d, "document", "documents"))),
    };
    let (state, line) = if !has_models {
        ("needs_download", "Download AI search to find photos by what's in them.".to_string())
    } else if running && w["state"] == "indexing" {
        ("indexing", match &what { Some(w) => format!("Getting things ready to search · {w} so far"), None => "Getting your photos and documents ready to search…".into() })
    } else if running && w["why"] == "unplugged" {
        ("waiting_for_charger", match &what { Some(w) => format!("{w} ready. More when you plug in."), None => "Starts when you plug in.".into() })
    } else {
        ("ready", match &what { Some(w) => format!("{w} ready to search."), None if crate::sys::no_battery() => "Nothing indexed yet. It starts when you aren't using the PC.".into(),
            None => "Nothing indexed yet. It starts when the laptop is idle and charging.".into() })
    };
    json!({ "state": state, "line": line, "photos": photos, "documents": docs })
}

fn summary(sh: &Shared, path: &std::path::Path, want_llm: bool) -> Value {
    let Ok(m) = std::fs::metadata(path) else { return json!({ "t": "error", "error": "File not found." }) };
    {
        use std::os::windows::fs::MetadataExt;
        if crate::sys::is_cloud_placeholder(m.file_attributes()) {
            // reading it would download it (SUITE.md metered rule: never fetch cloud files on our own)
            return json!({ "t": "error", "error": "This file is only in OneDrive. Open it once to download it, then try again." });
        }
    }
    let (size, mtime) = (m.len(), crate::indexer::mtime(&m));
    let answer = |r: &TextRec, model: &str| json!({ "t": "summary", "text": r.summary, "pages": r.pages, "model": model, "lang": r.lang, "ocr": r.ocr_pages > 0 });
    // 1. cached
    let (rec, llm_cached) = {
        let mut core = sh.core.lock().unwrap();
        core.texts.refresh();
        core.sums.refresh();
        let full = |s: &crate::store::TextStore| s.current(path, size, mtime).and_then(|m| s.full(m));
        (full(&core.texts), full(&core.sums))
    };
    if let Some(l) = &llm_cached && !l.summary.is_empty() { return answer(l, &l.kind.clone()); }
    // 2. extract now if not indexed yet
    let rec = match rec {
        Some(r) if r.error.is_empty() => r,
        Some(r) if !want_llm => return json!({ "t": "error", "error": r.error }),
        _ => match crate::extract::extract(path, true, Duration::from_secs(120), &|| false) {
            Ok(x) => {
                let lang = crate::lang::detect(&x.text).to_string();
                let r = TextRec { path: path.to_path_buf(), size, mtime, kind: crate::extract::kind_of(path).into(), summary: crate::summarize::extractive(&x.text),
                    text: x.text, lang, pages: x.pages, ocr_pages: x.ocr_pages, on_demand: true, ..Default::default() };
                let mut core = sh.core.lock().unwrap();
                let _ = core.texts.put(r.clone());
                r
            }
            Err(e) => return json!({ "t": "error", "error": e }),
        },
    };
    if !want_llm { return answer(&rec, "extractive"); }
    // 3. LLM ("Summarize" button: allowed on battery because the user asked for it)
    let s = crate::settings::Settings::load();
    let Some(pack) = crate::models::llm::Llm::choose(if s.llm == "off" { "auto" } else { &s.llm }) else {
        return answer(&rec, "extractive");
    };
    let mut llm = sh.llm.lock().unwrap();
    if llm.as_ref().is_none_or(|l| l.pack != pack) {
        match crate::models::llm::Llm::load(pack) {
            Ok((l, ms)) => { crate::perf::event("model_load", json!({ "model": l.name, "ms": crate::perf::round1(ms) })); *llm = Some(l); }
            Err(e) => return json!({ "t": "error", "error": format!("Couldn't load the summary model: {e}") }),
        }
    }
    let l = llm.as_mut().unwrap();
    match l.summarize(&rec.text, &rec.lang, &|| false) {
        Ok((text, _)) => {
            let out = TextRec { path: path.to_path_buf(), size, mtime, kind: l.name.clone(), summary: text, lang: rec.lang.clone(), pages: rec.pages, ocr_pages: rec.ocr_pages, ..Default::default() };
            let _ = sh.core.lock().unwrap().sums.put(out.clone());
            answer(&out, &l.name)
        }
        // the model copied the document (or failed): the extractive summary is still a good answer
        Err(e) => { crate::sys::log(&format!("llm summary of {}: {e}", path.display())); answer(&rec, "extractive") }
    }
}
