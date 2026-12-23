//! Laptop folders shared read-only with the paired phone (chosen in Settings; none by default).
//! Phone paths look like `/<shared folder name>/sub/file.jpg`; everything is resolved and checked
//! to stay inside the shared folder (no `..`, no links pointing outside).

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use galaxy_link_proto::Entry;

use crate::settings::SharedFolder;

/// Map a phone path to a real path inside one of the shared folders.
pub fn resolve(shared: &[SharedFolder], path: &str) -> Result<PathBuf, String> {
    let mut parts = path.split(['/', '\\']).filter(|p| !p.is_empty());
    let Some(top) = parts.next() else { return Err("root".into()) };
    let f = shared.iter().find(|f| f.name == top).ok_or("That folder isn't shared")?;
    let root = std::fs::canonicalize(&f.path).map_err(|_| "Shared folder is missing")?;
    let mut p = root.clone();
    for part in parts {
        let c = Path::new(part).components().next();
        if !matches!(c, Some(Component::Normal(_))) || part.contains(':') { return Err("Invalid path".into()); }
        p.push(part);
    }
    let real = std::fs::canonicalize(&p).map_err(|_| "Not found")?;
    if !real.starts_with(&root) { return Err("Outside the shared folder".into()); }
    Ok(real)
}

/// Listing for `browse{path}`. "/" lists the shared folders themselves.
pub fn list(shared: &[SharedFolder], path: &str) -> Result<Vec<Entry>, String> {
    if path.trim_matches(['/', '\\']).is_empty() {
        return Ok(shared.iter().map(|f| Entry { name: f.name.clone(), dir: true, size: 0, mtime_ms: 0 }).collect());
    }
    let dir = resolve(shared, path)?;
    let mut out = vec![];
    for e in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        let Ok(m) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if hidden(&m) || name.starts_with('.') { continue; }
        let mtime_ms = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
        out.push(Entry { name, dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, mtime_ms });
        if out.len() >= 5000 { break; } // keep the message bounded
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

fn hidden(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x6 != 0 // HIDDEN | SYSTEM
}
