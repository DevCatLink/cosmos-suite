//! The background worker (`GalaxyIndex.exe --worker`).
//!
//! Waits (sleeping, ~0 % CPU) until the laptop is on AC power and the user hasn't touched it for
//! `idle_minutes`, then indexes in duty-cycled batches with EcoQoS + below-normal priority:
//! photos from Cosmos Gallery's index (CLIP embedding from the cached thumbnail, OCR for photos
//! that look like they contain text), then documents (text, extractive summary, MiniLM passages,
//! optionally an LLM summary). Every 2 s a watchdog checks input/power and stops the work the
//! moment the user uses the laptop, unplugs it or the battery drops below 30 %. Everything is
//! appended to the index as it goes, so the next pass resumes where this one stopped.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

use crate::models::text::{ClipText, MiniLm};
use crate::settings::Settings;
use crate::store::{Rec, TextRec};
use crate::sys;

/// Why work stopped (0 = keep going).
#[derive(Clone)]
pub struct Stop(Arc<AtomicU8>);
const USER: u8 = 1;
const UNPLUGGED: u8 = 2;
const BATTERY: u8 = 3;
const QUIT: u8 = 4;
const PAUSED: u8 = 5;
/// A note from `--index-all` is waiting.
const COMMAND: u8 = 6;
const FULL_SCREEN: u8 = 7;

impl Default for Stop {
    fn default() -> Self {
        Self::new()
    }
}

impl Stop {
    pub fn new() -> Stop { Stop(Arc::new(AtomicU8::new(0))) }
    pub fn stopped(&self) -> bool { self.0.load(Ordering::Relaxed) != 0 }
    pub fn reason(&self) -> &'static str {
        match self.0.load(Ordering::Relaxed) { USER => "user active", UNPLUGGED => "unplugged", BATTERY => "battery low", QUIT => "quit", PAUSED => "paused", COMMAND => "command", FULL_SCREEN => "full screen", _ => "" }
    }
    fn set(&self, r: u8) { let _ = self.0.compare_exchange(0, r, Ordering::Relaxed, Ordering::Relaxed); }
    /// Sleep up to `d`, returning early when stopped.
    pub fn sleep(&self, d: Duration) {
        let until = Instant::now() + d;
        while !self.stopped() && Instant::now() < until { std::thread::sleep(Duration::from_millis(100).min(until - Instant::now())); }
    }
}

/// Watchdog: every 2 s check input, power, battery and the Now Bar's Pause button; for a visible
/// all-drives run (`all`) every second, with its commands and its progress file.
fn watchdog(stop: Stop, forced: bool, min_battery: u8, pause: Option<Arc<sys::Event>>, all: bool) -> Arc<std::sync::atomic::AtomicBool> {
    let tick = Duration::from_secs(if all { 1 } else { 2 });
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let d2 = done.clone();
    let _ = std::thread::Builder::new().name("watchdog".into()).stack_size(64 * 1024).spawn(move || {
        while !d2.load(Ordering::Relaxed) && !stop.stopped() {
            let p = sys::power();
            if !forced && sys::idle_time() < Duration::from_millis(2500) { stop.set(USER); }
            if !forced && sys::full_screen() { stop.set(FULL_SCREEN); }
            if !forced && !p.ac { stop.set(UNPLUGGED); }
            if !p.ac && p.percent.is_some_and(|b| b < min_battery) { stop.set(BATTERY); }
            if crate::alldrives::peek().is_some_and(|c| !all || c != crate::alldrives::Cmd::Start) { stop.set(COMMAND); }
            if all { crate::alldrives::beat(); }
            // waiting on the pause event doubles as the sleep
            match &pause {
                Some(ev) => if ev.wait(tick) { stop.set(PAUSED); },
                None => std::thread::sleep(tick),
            }
        }
    });
    done
}

#[derive(Deserialize)]
struct GalleryEntry {
    path: PathBuf,
    #[serde(default)] kind: String,
    #[serde(default)] size: u64,
    #[serde(default)] mtime: i64,
    #[serde(default)] taken: i64,
    #[serde(default)] junk: Option<String>,
    #[serde(default)] thumb: PathBuf,
    #[serde(default)] cloud: bool,
}

/// Is Cosmos Gallery looking for photos right now? Its list may be incomplete until it is done.
fn gallery_scanning() -> bool {
    let Ok(b) = std::fs::read(crate::paths::suite_dir().join("Gallery").join("scan.json")) else { return false };
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
    // "updated" (ms) is refreshed while it runs
    v["state"] == "scanning" && v["updated"].as_i64().is_some_and(|t| (sys::now_unix() - t / 1000).abs() < 60)
}

/// Photos and videos from Cosmos Gallery's index (we never scan the disk for them ourselves).
fn gallery_entries() -> Option<Vec<GalleryEntry>> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(crate::paths::gallery_index()).ok()?).split(b'\n').map_while(Result::ok);
    let header: serde_json::Value = serde_json::from_slice(&lines.next()?).ok()?;
    if header["splice_index"].as_u64() != Some(1) { return None; }
    Some(lines.filter_map(|l| serde_json::from_slice::<GalleryEntry>(&l).ok()).filter(|e| e.junk.is_none()).collect())
}

struct Doc { path: PathBuf, size: u64, mtime: i64, cloud: bool }

/// What [`documents`] found; `complete` = every folder was looked at.
struct Found { docs: Vec<Doc>, complete: bool }

/// Documents (path, size, mtime, cloud-only) under the configured folders (depth ≤ 6, at most 200 000
/// files, no hidden/system folders), or with `drives` also everywhere on those drives, without limits.
/// Cloud-only OneDrive placeholders are listed but never read (that would download them).
fn documents(s: &Settings, drives: Option<&[PathBuf]>, stop: &Stop) -> Found {
    use std::os::windows::fs::MetadataExt;
    let mut out = Vec::new();
    let mut visited = 0usize;
    let mut seen: HashSet<String> = HashSet::new();
    // everyday folders first; a folder is only walked once
    let mut roots = s.doc_folders();
    roots.extend(drives.unwrap_or_default().iter().cloned());
    for root in roots {
        crate::alldrives::edit(|a| a.drive = root.ancestors().last().unwrap_or(&root).to_path_buf());
        let on_drive = drives.is_some_and(|d| d.contains(&root));
        let mut stack: Vec<(PathBuf, u32)> = vec![(root, 0)];
        while let Some((dir, depth)) = stack.pop() {
            if stop.stopped() { return Found { docs: out, complete: false }; }
            if !seen.insert(crate::store::key(&dir)) { continue; }
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                visited += 1;
                if drives.is_none() && visited > 200_000 { return Found { docs: out, complete: false }; }
                let Ok(m) = e.metadata() else { continue };
                let attrs = m.file_attributes();
                let name = e.file_name().to_string_lossy().to_string();
                if attrs & 0x6 != 0 || name.starts_with('.') || name.starts_with('$') { continue; } // hidden/system
                if m.is_dir() {
                    // 0x400 = junctions and links: they lead to folders found elsewhere, or in circles
                    if (drives.is_some() || depth < 6) && !crate::alldrives::skip_dir(&name, on_drive && depth == 0) && attrs & 0x400 == 0 {
                        stack.push((e.path(), depth + 1));
                    }
                    continue;
                }
                let p = e.path();
                if !crate::extract::is_doc(&p, s.index_text_files) { continue; }
                if m.len() == 0 || m.len() > 150 << 20 { continue; }
                out.push(Doc { path: p, size: m.len(), mtime: mtime(&m), cloud: sys::is_cloud_placeholder(attrs) });
            }
            crate::alldrives::edit(|a| a.found = out.len());
        }
    }
    Found { docs: out, complete: true }
}

pub fn mtime(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Fixed CLIP prompts deciding which photos get OCR (cached embeddings, so the worker doesn't keep
/// the text encoder in RAM).
const TEXT_PROMPTS: &[&str] = &["a screenshot", "a photo of a document", "a receipt", "a page of text", "a sign with writing on it",
    "a whiteboard with writing", "a restaurant menu", "a poster with text", "a letter", "a presentation slide", "a ticket", "a business card"];
const OTHER_PROMPTS: &[&str] = &["a photo of a landscape", "a photo of a person", "a photo of people", "a photo of an animal", "a photo of food",
    "a photo of a building", "a photo of a car", "a photo of a plant", "a selfie", "a photo of the sky", "a photo of a room", "a photo of an object"];

fn prompt_embeddings() -> Option<Vec<f32>> {
    let n = TEXT_PROMPTS.len() + OTHER_PROMPTS.len();
    let p = crate::paths::prompts_file();
    if let Ok(b) = std::fs::read(&p)
        && b.len() == n * crate::models::CLIP_DIM * 4 { return Some(b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()); }
    let enc = ClipText::load().ok()?;
    let mut v = Vec::new();
    for t in TEXT_PROMPTS.iter().chain(OTHER_PROMPTS) { v.extend(enc.embed(t).ok()?); }
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    let _ = std::fs::write(&p, bytes);
    Some(v)
}

/// Probability mass CLIP puts on "contains text" prompts (logit scale 100, as CLIP was trained).
fn textiness(img: &[f32], prompts: &[f32]) -> f32 {
    let d = crate::models::CLIP_DIM;
    let logits: Vec<f32> = prompts.chunks_exact(d).map(|p| 100.0 * crate::models::dot(img, p)).collect();
    let m = logits.iter().cloned().fold(f32::MIN, f32::max);
    let e: Vec<f32> = logits.iter().map(|l| (l - m).exp()).collect();
    let z: f32 = e.iter().sum();
    e[..TEXT_PROMPTS.len()].iter().sum::<f32>() / z
}

fn looks_like_text_by_name(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    ["screenshot", "screen shot", "bildschirmfoto", "scan", "receipt", "rechnung", "beleg", "quittung", "dokument", "document"].iter().any(|k| n.contains(k))
}

pub struct PassStats { pub images: usize, pub docs: usize, pub stopped: &'static str }

/// One indexing pass. `forced` = "Index now" (ignores idle/AC, still stops on low battery).
pub fn run_pass(forced: bool, pause: Option<Arc<sys::Event>>) -> PassStats {
    let s = Settings::load();
    let stop = Stop::new();
    let wd = watchdog(stop.clone(), forced, s.min_battery, fresh(pause), false);
    let mut st = PassStats { images: 0, docs: 0, stopped: "" };
    let t0 = Instant::now();
    crate::paths::ensure();
    let mut res = index_images(&s, &stop, &mut st);
    if !stop.stopped() {
        let found = documents(&s, None, &stop);
        let mut todo = plan_docs(&s, found);
        res = res.and(work_docs(&s, &stop, &mut st, &mut todo, &mut || false));
    }
    if let Err(e) = res { sys::log(&e); }
    wd.store(true, Ordering::Relaxed);
    crate::live::clear();
    st.stopped = stop.reason();
    sys::log(&format!("pass: {} images, {} documents in {:.0} s{}", st.images, st.docs, t0.elapsed().as_secs_f64(),
        if st.stopped.is_empty() { String::new() } else { format!(" (paused: {})", st.stopped) }));
    st
}

/// The Pause button of an earlier run, pressed as that run ended, must not stop the new one.
fn fresh(pause: Option<Arc<sys::Event>>) -> Option<Arc<sys::Event>> {
    if let Some(p) = &pause { p.wait(Duration::ZERO); }
    pause
}

/// Photos and documents on all fixed drives. `visible` = the user asked for it: it ignores the idle rule
/// and reports its progress (`alldrives`); otherwise it is the quiet daily look for new files.
/// Returns why it stopped ("" = complete).
pub fn run_all(visible: bool, pause: Option<Arc<sys::Event>>) -> &'static str {
    use crate::alldrives as all;
    let s = Settings::load();
    let stop = Stop::new();
    let t0 = Instant::now();
    if visible {
        let old = all::load().unwrap_or_default();
        all::begin(all::Status { state: "scanning".into(), phase: "files".into(), drives: all::fixed_drives(), found: 0, reason: String::new(), ..old });
    }
    let wd = watchdog(stop.clone(), visible, s.min_battery, fresh(pause), visible);
    let mut st = PassStats { images: 0, docs: 0, stopped: "" };
    let mut gallery = if visible { all::Gallery::start() } else { all::Gallery::none() };
    let drives = all::fixed_drives();
    let found = documents(&s, Some(&drives), &stop);
    let mut todo = if stop.stopped() { VecDeque::new() } else { plan_docs(&s, found) };
    // Documents are read while Gallery looks for photos; the photos go first once their list is ready.
    let mut photos_done = false;
    let mut res = Ok(());
    while !stop.stopped() && res.is_ok() {
        if !photos_done && gallery.finished() {
            all::edit(|a| { a.state = "indexing".into(); a.phase = "photos".into(); a.reason.clear(); });
            res = index_images(&s, &stop, &mut st);
            photos_done = !stop.stopped();
        } else if !todo.is_empty() {
            all::edit(|a| { a.state = "indexing".into(); a.phase = "documents".into(); a.reason.clear(); });
            res = work_docs(&s, &stop, &mut st, &mut todo, &mut || !photos_done && gallery.finished());
        } else if photos_done {
            break;
        } else {
            all::edit(|a| { a.state = "scanning".into(); a.phase = "files".into(); a.reason = "gallery_scan".into(); });
            stop.sleep(Duration::from_secs(1));
        }
    }
    wd.store(true, Ordering::Relaxed);
    crate::live::clear();
    let why = match &res { Err(e) if !stop.stopped() => { sys::log(e); "error" } _ => stop.reason() };
    if visible {
        all::end(|a| match why {
            "error" => {
                a.state = "error".into();
                a.reason.clear();
                a.error = res.err().unwrap_or_default();
            }
            "" => {
                a.state = "done".into();
                // files that couldn't be read are dealt with too
                a.photos.done = a.photos.total;
                a.documents.done = a.documents.total;
                a.reason = if !crate::install::installed("vision") { "models" } else { gallery.note }.into();
                a.finished_at = a.updated.max(sys::now_unix() * 1000);
            }
            "paused" => { a.state = "paused".into(); a.reason.clear(); }
            "battery low" => a.reason = "battery".into(),
            _ => {} // the worker applies the waiting command
        });
    } else if why.is_empty() { all::refreshed(); }
    sys::log(&format!("all drives: {} images, {} documents in {:.0} s ({})", st.images, st.docs, t0.elapsed().as_secs_f64(), if why.is_empty() { "complete" } else { why }));
    why
}

/// Text for a failed write to the index (the usual cause).
fn cant_save(e: std::io::Error) -> String {
    let full = if e.kind() == std::io::ErrorKind::StorageFull { "The disk is full. " } else { "" };
    format!("Couldn't save the search index. {full}({e})")
}

/// Err = it can't go on (what is there stays; the next pass tries again).
fn index_images(s: &Settings, stop: &Stop, st: &mut PassStats) -> Result<(), String> {
    if !crate::install::installed("vision") { return Ok(()); }
    let scanning = gallery_scanning();
    let Some(mut entries) = gallery_entries() else { sys::log("Cosmos Gallery index not found; no photos to index yet"); return Ok(()) };
    let mut store = crate::store::images();
    let mut texts = crate::store::texts(false);
    // forget photos Gallery no longer lists
    let listed: HashSet<String> = entries.iter().map(|e| crate::store::key(&e.path)).collect();
    let mut drives = Drives::default();
    let gone: Vec<PathBuf> = store.live.iter().filter(|(k, r)| !scanning && !listed.contains(*k) && drives.there(&r.path)).map(|(_, r)| r.path.clone()).collect();
    if !gone.is_empty() { let _ = store.remove(&gone); let _ = texts.delete(&gone); }
    store.compact();
    let all = entries.len();
    entries.retain(|e| {
        !store.has(&e.path, e.size, e.mtime)
            && !texts.current(&e.path, e.size, e.mtime).is_some_and(|t| !t.error.is_empty())
            && (e.thumb.exists() || (e.kind != "video" && e.kind != "raw" && !e.cloud))
    });
    let known = all - entries.len();
    crate::alldrives::edit(|a| a.photos = crate::alldrives::Count { done: known, total: all });
    if entries.is_empty() { return Ok(()); }
    entries.sort_by_key(|e| std::cmp::Reverse(e.taken.max(e.mtime))); // newest first: what the user searches for most
    sys::log(&format!("indexing {} photos", entries.len()));
    let prompts = prompt_embeddings();
    let tl = Instant::now();
    let mut enc = crate::models::image_encoder(&s.backend, s.worker_threads()).map_err(|e| format!("Couldn't load the photo model: {e}"))?;
    let load_ms = tl.elapsed().as_secs_f64() * 1000.0;
    crate::perf::event("model_load", json!({ "model": "clip_vision", "backend": enc.name(), "ms": crate::perf::round1(load_ms) }));
    let ocr = if s.ocr != "off" { crate::ocr::Ocr::new().ok() } else { None };
    let (mut done, start) = (0usize, Instant::now());
    let (live_id, total) = (format!("index-{}", sys::now_unix()), entries.len());
    crate::live::publish(&live_id, "Getting photos ready", 0, total, true);
    let mut tried = 0;
    for batch in entries.chunks(enc.batch()) {
        if stop.stopped() { break; }
        crate::alldrives::edit(|a| a.photos.done = known + tried);
        tried += batch.len();
        let tb = Instant::now();
        let mut chw = Vec::with_capacity(batch.len() * 3 * 224 * 224);
        let mut ok: Vec<&GalleryEntry> = Vec::new();
        for e in batch {
            let src = if e.thumb.exists() { &e.thumb } else { &e.path };
            match crate::imaging::load_square_rgba(src) {
                Ok(px) => { crate::imaging::to_chw(&px, &mut chw); ok.push(e); }
                // a drive that was pulled out says nothing about the photo
                Err(_) if !e.path.exists() => {}
                Err(err) => {
                    texts.put(TextRec { path: e.path.clone(), size: e.size, mtime: e.mtime, kind: "ocr".into(), error: err, ..Default::default() }).map_err(cant_save)?;
                }
            }
        }
        let decode_ms = tb.elapsed().as_secs_f64() * 1000.0;
        if ok.is_empty() { continue; }
        let ti = Instant::now();
        let mut res = enc.embed(&chw, ok.len());
        if let Err(e) = &res && enc.name() != "candle-cpu" {
            // e.g. the graphics driver was updated or reset (standby): the CPU can always go on
            sys::log(&format!("{} failed ({e}); using candle-cpu", enc.name()));
            enc = crate::models::open_backend("candle-cpu", s.worker_threads())?;
            res = enc.embed(&chw, ok.len());
        }
        let vecs = res.map_err(|e| format!("The photo model stopped working: {e}"))?;
        let infer_ms = ti.elapsed().as_secs_f64() * 1000.0;
        let mut recs = Vec::new();
        let mut ocr_ms = 0.0;
        for (i, e) in ok.iter().enumerate() {
            let v = &vecs[i * crate::models::CLIP_DIM..(i + 1) * crate::models::CLIP_DIM];
            let tx = prompts.as_ref().map(|p| textiness(v, p));
            let want_ocr = e.kind != "video" && !e.cloud && match s.ocr.as_str() {
                "all" => true,
                "off" => false,
                _ => looks_like_text_by_name(&e.path) || tx.is_some_and(|t| t >= 0.3),
            };
            if let (true, Some(o)) = (want_ocr && !stop.stopped(), &ocr) {
                let t = Instant::now();
                if let Ok(text) = o.recognize_file(&e.path)
                    && !text.trim().is_empty() {
                        let lang = crate::lang::detect(&text).to_string();
                        let _ = texts.put(TextRec { path: e.path.clone(), size: e.size, mtime: e.mtime, kind: "ocr".into(), text, lang, ..Default::default() });
                    }
                ocr_ms += t.elapsed().as_secs_f64() * 1000.0;
            }
            recs.push(Rec { path: e.path.clone(), size: e.size, mtime: e.mtime, thumb: e.thumb.exists().then(|| e.thumb.clone()),
                video: e.kind == "video", textiness: tx, ..Default::default() });
        }
        store.append(recs, &vecs).map_err(cant_save)?;
        done += ok.len();
        st.images += ok.len();
        crate::live::publish(&live_id, "Getting photos ready", done, total, false);
        let busy = tb.elapsed();
        let per_min = done as f64 / start.elapsed().as_secs_f64().max(1e-3) * 60.0;
        crate::perf::set("images_per_min", json!(crate::perf::round1(per_min)));
        crate::perf::event("index_batch", json!({ "backend": enc.name(), "n": ok.len(), "ms_per_image": crate::perf::round1(infer_ms / ok.len() as f64),
            "decode_ms": crate::perf::round1(decode_ms), "ocr_ms": crate::perf::round1(ocr_ms), "images_per_min": crate::perf::round1(per_min) }));
        // thermal duty cycle: compute d of the time, sleep the rest
        stop.sleep(busy.mul_f32((1.0 - s.duty()) / s.duty()));
    }
    Ok(())
}

/// Error text marking an online-only OneDrive file that was skipped.
pub const CLOUD_ONLY: &str = "Only in OneDrive (not downloaded), skipped";

/// Which drives are connected (asked once per drive).
#[derive(Default)]
struct Drives(HashMap<PathBuf, bool>);
impl Drives {
    fn there(&mut self, p: &Path) -> bool {
        let root = p.ancestors().last().unwrap_or(p);
        *self.0.entry(root.to_path_buf()).or_insert_with(|| crate::alldrives::drive_there(p))
    }
}

/// Compare what is on the disk with the index: forget what is gone, return what has to be read.
fn plan_docs(s: &Settings, found: Found) -> VecDeque<Doc> {
    let mut texts = crate::store::texts(false);
    let mut vecs = crate::store::docs();
    // Forget documents that were deleted or moved, or that the settings no longer cover. Not those on a
    // disconnected drive, and not a summary the user asked for while its file exists.
    let present: HashSet<String> = found.docs.iter().map(|d| crate::store::key(&d.path)).collect();
    let covered = |r: &crate::store::Meta| s.all_drives || r.on_demand || !found.complete;
    let mut drives = Drives::default();
    let gone: Vec<PathBuf> = texts.recs.iter()
        .filter(|(k, r)| r.kind != "ocr" && !present.contains(*k) && drives.there(&r.path) && !(covered(r) && r.path.exists()))
        .map(|(_, r)| r.path.clone()).collect();
    if !gone.is_empty() { let _ = texts.delete(&gone); let _ = vecs.remove(&gone); let _ = crate::store::summaries().delete(&gone); }
    vecs.compact();
    texts.compact();
    let meaning = MiniLm::available();
    // Cloud-only files are marked, not read. Redo a file when it has no current record, was marked
    // cloud-only but is on the disk now, was only read for a summary or before the meaning search was
    // installed (no passages yet), or was stored with no text and no reason (older builds).
    let total = found.docs.len();
    let mut todo: Vec<Doc> = Vec::new();
    for d in found.docs {
        let cur = texts.current(&d.path, d.size, d.mtime);
        if d.cloud {
            if cur.is_none_or(|r| !r.error.starts_with(CLOUD_ONLY)) {
                let _ = vecs.remove(std::slice::from_ref(&d.path));
                let _ = texts.put(TextRec { kind: crate::extract::kind_of(&d.path).into(), path: d.path, size: d.size, mtime: d.mtime, error: CLOUD_ONLY.into(), ..Default::default() });
            }
            continue;
        }
        let stale = match cur {
            None => true,
            Some(r) => r.on_demand || r.error.starts_with(CLOUD_ONLY) || (r.error.is_empty() && !r.has_text)
                || (meaning && r.has_text && !vecs.has(&d.path, d.size, d.mtime)),
        };
        if stale { todo.push(d); }
    }
    todo.sort_by_key(|d| std::cmp::Reverse(d.mtime));
    crate::alldrives::edit(|a| a.documents = crate::alldrives::Count { done: total - todo.len(), total });
    todo.into()
}

/// More passages than this in the index: long documents get fewer, so it stays quick to search.
const MANY_PASSAGES: usize = 500_000;

/// Read the documents in `todo`, front to back, until it is empty, `stop`, or `interrupt` says there
/// is something more important to do. Err = the index can't be written.
fn work_docs(s: &Settings, stop: &Stop, st: &mut PassStats, todo: &mut VecDeque<Doc>, interrupt: &mut dyn FnMut() -> bool) -> Result<(), String> {
    if todo.is_empty() { return Ok(()); }
    let mut texts = crate::store::texts(false);
    let mut vecs = crate::store::docs();
    let mut sums = crate::store::summaries();
    // AI summaries take a minute each: only for the everyday folders, elsewhere on request
    let everyday: Vec<PathBuf> = s.doc_folders().iter().map(|p| crate::store::key(p).into()).collect();
    let minilm = match MiniLm::load() {
        Ok(m) => Some(m),
        Err(e) => {
            if MiniLm::available() {
                // damaged or no memory: what only lacks its passages would be read again in every pass
                sys::log(&format!("meaning search: {e}"));
                let all = todo.len();
                todo.retain(|d| texts.current(&d.path, d.size, d.mtime).is_none_or(|r| r.on_demand || !r.has_text));
                crate::alldrives::edit(|a| a.documents.done += all - todo.len());
                if todo.is_empty() { return Ok(()); }
            }
            None
        }
    };
    sys::log(&format!("indexing {} documents", todo.len()));
    let llm_pack = if s.llm_while_indexing { crate::models::llm::Llm::choose(&s.llm) } else { None };
    let mut llm: Option<crate::models::llm::Llm> = None;
    let (live_id, total) = (format!("docs-{}", sys::now_unix()), todo.len());
    crate::live::publish(&live_id, "Reading documents", 0, total, true);
    let mut n = 0;
    while !stop.stopped() && !interrupt() {
        let Some(Doc { path, size, mtime, .. }) = todo.front() else { break };
        let (path, size, mtime) = (path.clone(), *size, *mtime);
        let t = Instant::now();
        let kind = crate::extract::kind_of(&path).to_string();
        // read before (for a summary, or before the meaning search was installed): only the passages are missing
        let known = texts.current(&path, size, mtime).filter(|r| r.has_text).and_then(|m| texts.full(m))
            .map(|r| crate::extract::Extracted { pages: r.pages, text: r.text, ocr_pages: r.ocr_pages, ms: 0.0 });
        let rec = match known.map(Ok).unwrap_or_else(|| crate::extract::extract(&path, s.ocr != "off", Duration::from_secs(120), &|| stop.stopped())) {
            Ok(x) => {
                let lang = crate::lang::detect(&x.text).to_string();
                let summary = crate::summarize::extractive(&x.text);
                crate::perf::event("doc", json!({ "kind": kind, "pages": x.pages, "ocr_pages": x.ocr_pages, "extract_ms": crate::perf::round1(x.ms) }));
                // passages for meaning search
                if let Some(m) = &minilm {
                    let mut rs = Vec::new();
                    let mut vs = Vec::new();
                    for (i, c) in crate::models::text::chunks(&x.text, if vecs.rows > MANY_PASSAGES { 8 } else { 48 }).into_iter().enumerate() {
                        if stop.stopped() { break; }
                        if let Ok(v) = m.embed(&c) {
                            vs.extend(v);
                            rs.push(Rec { path: path.clone(), size, mtime, chunk: Some(i as u32), snippet: Some(c.chars().take(200).collect()), ..Default::default() });
                        }
                    }
                    if stop.stopped() { break; } // incomplete: redo next pass
                    vecs.append(rs, &vs).map_err(cant_save)?;
                }
                // LLM summary while plugged in and idle (never on battery: that's the "Summarize" button)
                if let Some(pack) = llm_pack.filter(|_| { let k = PathBuf::from(crate::store::key(&path)); everyday.iter().any(|e| k.starts_with(e)) }) {
                    let have = sums.current(&path, size, mtime).is_some();
                    if !have && sys::power().ac && x.text.chars().count() > 400 && !stop.stopped() {
                        if llm.is_none() { llm = crate::models::llm::Llm::load(pack).ok().map(|(l, _)| l); }
                        if let Some(l) = llm.as_mut()
                            && let Ok((sum, _)) = l.summarize(&x.text, &lang, &|| stop.stopped()) {
                                let _ = sums.put(TextRec { path: path.clone(), size, mtime, kind: l.name.clone(), summary: sum, lang: lang.clone(), pages: x.pages, ..Default::default() });
                            }
                    }
                }
                TextRec { path: path.clone(), size, mtime, kind, text: x.text, summary, lang, pages: x.pages, ocr_pages: x.ocr_pages, ..Default::default() }
            }
            // a drive that was pulled out says nothing about the file
            Err(_) if !path.exists() => { todo.pop_front(); crate::alldrives::edit(|a| a.documents.done += 1); continue; }
            Err(_) if stop.stopped() => break,
            Err(e) => {
                let _ = vecs.remove(std::slice::from_ref(&path)); // passages of an older version
                TextRec { path: path.clone(), size, mtime, kind, error: e, ..Default::default() }
            }
        };
        if stop.stopped() { break; }
        texts.put(rec).map_err(cant_save)?;
        todo.pop_front();
        st.docs += 1;
        n += 1;
        crate::alldrives::edit(|a| a.documents.done += 1);
        crate::live::publish(&live_id, "Reading documents", n, total, false);
        stop.sleep(t.elapsed().mul_f32((1.0 - s.duty()) / s.duty()));
    }
    Ok(())
}

/// Worker state for the simple status line: "indexing", "waiting" (+ why), "done".
pub fn set_state(state: &str, why: &str) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let key = format!("{state}/{why}");
    let mut last = LAST.lock().unwrap();
    if *last == key { return; } // no disk write every 30 s while nothing changes
    *last = key;
    let _ = std::fs::write(crate::paths::state_file(), json!({ "state": state, "why": why, "t": sys::now_unix() }).to_string());
}

/// `--worker [--now]`: the long-lived background process.
pub fn worker_main(now: bool) {
    let Some(_guard) = sys::single_instance("GalaxyIndex-Worker") else {
        if now { sys::signal("GalaxyIndex-Now"); }
        return;
    };
    sys::eco_process();
    sys::com_init();
    let s = Settings::load();
    crate::models::set_threads(s.worker_threads());
    let ev = sys::Event::named("GalaxyIndex-Now");
    let pause = sys::Event::named(crate::live::PAUSE_EVENT).map(Arc::new);
    let command = sys::Event::named(crate::alldrives::READY_EVENT);
    let mut forced = now;
    // Pause (Now Bar) = no automatic indexing for an hour; "Index now" still works.
    let mut paused_until: Option<Instant> = None;
    // Cosmos Update (INTEGRATION.md C): this is a real start (we own the worker mutex)
    galaxy_update::app_start(crate::UPDATE_ID, env!("CARGO_PKG_VERSION"));
    galaxy_update::mark_started_ok(crate::UPDATE_ID);
    crate::live::clear(); // left over from a worker that was ended while indexing
    sys::log("worker started");
    loop {
        if let Some(c) = crate::alldrives::take() {
            crate::alldrives::apply(c);
        }
        let s = Settings::load();
        let p = sys::power();
        if crate::alldrives::load().is_some_and(|a| a.active()) {
            if !p.ac && p.percent.is_some_and(|b| b < s.min_battery) {
                set_state("waiting", "battery low");
                let mut a = crate::alldrives::load().unwrap_or_default();
                a.reason = "battery".into();
                crate::alldrives::begin(a);
                crate::alldrives::end(|_| {});
                sys::wait_any(&[command.as_ref()], Duration::from_secs(5));
                continue;
            }
            set_state("indexing", "");
            let why = run_all(true, pause.clone());
            if why.is_empty() { set_state("done", ""); } else { set_state("waiting", why); }
            continue;
        }
        let idle = sys::idle_time() >= Duration::from_secs_f32(s.idle_minutes.clamp(0.0, 1440.0) * 60.0);
        let power_ok = p.ac && p.percent.is_none_or(|b| b >= s.min_battery);
        let paused = paused_until.is_some_and(|t| Instant::now() < t);
        // a game with a controller or a film counts as using the PC, although nobody types
        let full = !forced && idle && sys::full_screen();
        if forced || (power_ok && idle && !full && !paused) {
            set_state("indexing", "");
            let r = if !forced && s.all_drives && crate::alldrives::due() { PassStats { images: 0, docs: 0, stopped: run_all(false, pause.clone()) } } else { run_pass(forced, pause.clone()) };
            if r.stopped == "paused" { paused_until = Some(Instant::now() + Duration::from_secs(3600)); }
            if r.stopped.is_empty() { set_state("done", ""); } else { set_state("waiting", r.stopped); }
            // after a complete pass there's nothing to do until Gallery or the folders change
            let wait = if r.stopped.is_empty() { Duration::from_secs(15 * 60) } else { Duration::from_secs(30) };
            forced = sys::wait_any(&[ev.as_ref(), command.as_ref()], wait) == Some(0);
            continue;
        }
        set_state("waiting", if !p.ac { "unplugged" } else if !power_ok { "battery low" } else if full { "full screen" } else { "user active" });
        forced = sys::wait_any(&[ev.as_ref(), command.as_ref()], Duration::from_secs(30)) == Some(0);
    }
}

/// Make `n` calibration inputs for SNPE quantization from the user's own photos (Gallery thumbnails):
/// raw float32 files in the layout the DLC expects + `input_list.txt`.
pub fn export_calibration(dir: &Path, n: usize, nhwc: bool) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let entries = gallery_entries().ok_or("Cosmos Gallery index not found")?;
    let step = (entries.len() / n.max(1)).max(1);
    let mut list = String::new();
    let mut k = 0;
    for e in entries.iter().step_by(step) {
        if k >= n { break; }
        if !e.thumb.exists() { continue; }
        let Ok(px) = crate::imaging::load_square_rgba(&e.thumb) else { continue };
        let mut chw = Vec::new();
        crate::imaging::to_chw(&px, &mut chw);
        let data = if nhwc { crate::imaging::chw_to_hwc(&chw) } else { chw };
        let f = dir.join(format!("calib_{k:03}.raw"));
        std::fs::write(&f, data.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).map_err(|e| e.to_string())?;
        list.push_str(&format!("{}\n", f.display()));
        k += 1;
    }
    std::fs::write(dir.join("input_list.txt"), list).map_err(|e| e.to_string())?;
    Ok(k)
}
