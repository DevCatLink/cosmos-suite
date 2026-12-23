//! Thumbnail disk cache housekeeping (size, clear, trim to the user's budget).

use std::path::PathBuf;
use std::time::SystemTime;

use crate::picker::index;

fn files() -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(index::thumb_dir()) else { return out };
    for d in rd.flatten() {
        let Ok(sub) = std::fs::read_dir(d.path()) else { continue };
        for f in sub.flatten() {
            if let Ok(m) = f.metadata() {
                if m.is_file() { out.push((f.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH))); }
            }
        }
    }
    out
}

/// (bytes, number of thumbnails)
pub fn usage() -> (u64, usize) {
    let f = files();
    (f.iter().map(|x| x.1).sum(), f.len())
}

/// Delete every cached thumbnail. Returns how many were removed.
pub fn clear() -> usize {
    files().into_iter().filter(|(p, ..)| std::fs::remove_file(p).is_ok()).count()
}

/// Remove the oldest thumbnails until the cache fits in `max_bytes` (runs on a background thread).
pub fn trim(max_bytes: u64) {
    let mut f = files();
    let mut total: u64 = f.iter().map(|x| x.1).sum();
    if total <= max_bytes { return; }
    f.sort_by_key(|x| x.2);
    for (p, len, _) in f {
        if total <= max_bytes * 9 / 10 { break; }
        if std::fs::remove_file(&p).is_ok() { total -= len; }
    }
}
