//! perf.jsonl (SUITE.md "Performance testing").
//!
//! - Event lines are always written for the key operations (`"ev"`: cold_start, search, index_batch,
//!   llm, ocr, pdf), so the numbers exist even when nobody turned perf mode on.
//! - With `--perf` or `GALAXY_PERF=1`, a sampler thread also writes one line per second:
//!   working set / peak MB, process CPU % (of all cores) and the running counters.

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

static ENABLED: AtomicBool = AtomicBool::new(false);
static FILE: Mutex<()> = Mutex::new(());
static COUNTERS: Mutex<Option<serde_json::Map<String, Value>>> = Mutex::new(None);

pub fn enabled() -> bool { ENABLED.load(Ordering::Relaxed) }

/// Turn on per-second sampling for this process (`mode` = "worker", "serve", "bench").
pub fn start(mode: &'static str) {
    if ENABLED.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("perf".into()).stack_size(128 * 1024).spawn(move || {
        let t0 = Instant::now();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f64;
        let (mut last_cpu, mut last_t) = (crate::sys::cpu_time(), Instant::now());
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let (cpu, now) = (crate::sys::cpu_time(), Instant::now());
            let pct = (cpu - last_cpu).as_secs_f64() / (now - last_t).as_secs_f64() / cores * 100.0;
            (last_cpu, last_t) = (cpu, now);
            let (ws, peak) = crate::sys::memory_mb();
            let mut line = json!({ "t": crate::sys::now_unix(), "app": "Index", "mode": mode, "uptime_s": t0.elapsed().as_secs(),
                "ws_mb": round1(ws), "peak_mb": round1(peak), "cpu_pct": round1(pct) });
            if let Some(c) = COUNTERS.lock().unwrap().as_ref() {
                for (k, v) in c { line[k] = v.clone(); }
            }
            write(&line);
        }
    });
}

/// Set a counter that the per-second line carries (e.g. "images_per_min").
pub fn set(key: &str, v: Value) {
    COUNTERS.lock().unwrap().get_or_insert_with(Default::default).insert(key.to_string(), v);
}

/// Write an event line: `ev` + fields + current RAM.
pub fn event(ev: &str, mut fields: Value) {
    let (ws, peak) = crate::sys::memory_mb();
    fields["ev"] = json!(ev);
    fields["t"] = json!(crate::sys::now_unix());
    fields["app"] = json!("Index");
    fields["ws_mb"] = json!(round1(ws));
    fields["peak_mb"] = json!(round1(peak));
    write(&fields);
}

pub fn round1(x: f64) -> f64 { (x * 10.0).round() / 10.0 }

fn write(v: &Value) {
    let _g = FILE.lock().unwrap();
    crate::paths::ensure();
    let p = crate::paths::perf_file();
    if std::fs::metadata(&p).map(|m| m.len() > 4 << 20).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_extension("old.jsonl"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{v}");
    }
}
