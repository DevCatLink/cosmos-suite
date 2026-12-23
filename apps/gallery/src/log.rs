//! Tiny diagnostics log: %LOCALAPPDATA%\GalaxyStudio\Gallery\gallery.log (kept under 1 MB).
//! Used for things that fail silently in the UI, e.g. a thumbnail that couldn't be made.

use std::io::Write;
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());

pub fn line(msg: &str) {
    let _g = LOCK.lock();
    let p = crate::picker::index::app_dir().join("gallery.log");
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20) { let _ = std::fs::remove_file(&p); }
    let _ = std::fs::create_dir_all(crate::picker::index::app_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let t = crate::picker::index::now_unix() + crate::picker::index::local_offset();
        let _ = writeln!(f, "{} {msg}", crate::picker::index::datetime_label(t));
    }
}
