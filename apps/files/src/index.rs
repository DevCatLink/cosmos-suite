//! Cosmos Index (on-device AI search + PDF summaries, SUITE.md "Cosmos Index") through its shared
//! client crate, which also starts `GalaxyIndex.exe --serve` when needed. The client blocks, so
//! every call runs on a short-lived EcoQoS thread and answers through a channel. Everything here
//! is hidden when GalaxyIndex isn't installed next to Cosmos Files (Error::NotInstalled).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use galaxy_index_client as gi;

pub fn installed() -> bool { gi::index_exe().is_some() }

fn spawn<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("index".into()).spawn(move || {
        crate::power::background_thread();
        let _ = tx.send(f());
        crate::wake();
    });
    rx
}

/// `source`: where it came from in plain words ("Quick summary", "AI summary · on this device");
/// `quick`: the instant one, so "Better summary" makes sense.
pub struct Summary { pub text: String, pub source: String, pub quick: bool }

/// PDF summary: the instant one, or with `better` the local LLM one ("Better summary").
pub fn summary(path: PathBuf, better: bool) -> Receiver<Option<Summary>> {
    spawn(move || {
        let r = if better { gi::summarize_with_ai(&path) } else { gi::summary(&path) };
        r.ok().map(|s| Summary { source: s.source_label(), quick: s.is_quick(), text: s.text })
    })
}

/// Warm the query server up (the search box got focus), so the first search doesn't wait for it.
pub fn warm_up() { let _ = spawn(|| { let _ = gi::ensure_server(); }); }

/// Content search (photos by what's in them, PDFs and documents by text), limited to `root`.
/// Hits come back as listing entries (directory table + entries); files are stat'ed on the worker.
pub fn search(query: String, root: PathBuf) -> Receiver<(Vec<PathBuf>, Vec<crate::fs::Entry>)> {
    spawn(move || {
        let Ok(hits) = gi::search(&query, &[], 60) else { return (Vec::new(), Vec::new()) };
        let r = root.to_string_lossy().to_lowercase();
        let r = r.trim_end_matches('\\').to_string();
        let hits: Vec<(PathBuf, String)> = hits.into_iter().filter_map(|h| {
            let l = h.path.to_string_lossy().to_lowercase();
            if !(l.starts_with(&format!("{r}\\")) || l == r) { return None; }
            let why = h.why.unwrap_or_else(|| h.kind.as_str().to_string());
            let snippet = match h.snippet { Some(s) => format!("{s} ({why})"), None => format!("matched by {why}") };
            Some((h.path, snippet))
        }).collect();
        entries(&hits)
    })
}

/// Turn index hits into entries (skips files that are gone).
fn entries(hits: &[(PathBuf, String)]) -> (Vec<PathBuf>, Vec<crate::fs::Entry>) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for (p, snippet) in hits {
        let Ok(md) = std::fs::metadata(p) else { continue };
        let dir = p.parent().unwrap_or(Path::new("")).to_path_buf();
        let di = match dirs.iter().position(|d| *d == dir) { Some(i) => i, None => { dirs.push(dir); dirs.len() - 1 } } as u32;
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| (d.as_secs() + 11_644_473_600) * 10_000_000).unwrap_or(0);
        let mut e = crate::fs::Entry::new(name.clone(), if md.is_dir() { crate::fs::ATTR_DIR } else { 0x20 }, md.len(), mtime, di);
        e.extra = Some(Box::new(crate::fs::Extra { real: name, orig: format!("Content: {snippet}") }));
        out.push(e);
    }
    (dirs, out)
}
