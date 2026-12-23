//! What the user opened from the search (apps, photos, documents, files, actions, settings pages),
//! newest first, for the empty search panel and a small ranking boost while typing.
//! `%LOCALAPPDATA%\GalaxyStudio\Taskbar\search_recent.json`, written atomically (temp + rename),
//! at most 50 entries, one per item. The Start menu's search will share it.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { App, Photo, Document, File, Action }

impl Kind {
    pub fn label(self) -> &'static str {
        match self { Kind::App => "App", Kind::Photo => "Photo", Kind::Document => "Document", Kind::File => "File", Kind::Action => "Action" }
    }
    /// A file on disk (skipped when it no longer exists).
    pub fn is_file(self) -> bool { matches!(self, Kind::Photo | Kind::Document | Kind::File) }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub kind: Kind,
    /// App: AUMID or exe path · files: full path · Action: action id.
    pub id: String,
    pub title: String,
    pub at_ms: i64,
}

const MAX: usize = 50;

#[derive(Default)]
pub struct Recent { pub items: Vec<Item> }

fn path() -> PathBuf { crate::config::suite_dir().join("Taskbar").join("search_recent.json") }

fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

impl Recent {
    /// Load the list; the first time, start from the older "recent apps" in settings.json.
    pub fn load(seed: &[crate::config::Recent]) -> Self {
        match std::fs::read(path()) {
            Ok(b) => Recent { items: serde_json::from_slice(&b).unwrap_or_default() },
            Err(_) => {
                let r = Recent { items: seed.iter().map(|r| Item { kind: Kind::App, id: r.id.clone(), title: r.name.clone(), at_ms: r.at_ms }).collect() };
                if !r.items.is_empty() { r.save(); }
                r
            }
        }
    }

    fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        let tmp = p.with_extension("json.tmp");
        let ok = serde_json::to_vec_pretty(&self.items).ok().is_some_and(|b| std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, &p).is_ok());
        if !ok { crate::modules::log(&format!("search: couldn't save {}", p.display())); }
    }

    pub fn add(&mut self, kind: Kind, id: &str, title: &str) {
        self.items.retain(|i| !(i.kind == kind && i.id.eq_ignore_ascii_case(id)));
        self.items.insert(0, Item { kind, id: id.into(), title: title.into(), at_ms: now_ms() });
        self.items.truncate(MAX);
        self.save();
    }

    pub fn remove(&mut self, kind: Kind, id: &str) {
        let n = self.items.len();
        self.items.retain(|i| !(i.kind == kind && i.id == id));
        if self.items.len() != n { self.save(); }
    }

    pub fn clear(&mut self) {
        if self.items.is_empty() { return; }
        self.items.clear();
        self.save();
    }

    /// The newest `n` items that still exist (files are checked on disk).
    pub fn shown(&self, n: usize) -> Vec<Item> {
        self.items.iter().filter(|i| !i.kind.is_file() || std::path::Path::new(&i.id).exists()).take(n).cloned().collect()
    }

    /// Used before: ranks a little higher while typing.
    pub fn contains(&self, kind: Kind, id: &str) -> bool { self.items.iter().any(|i| i.kind == kind && i.id.eq_ignore_ascii_case(id)) }
}

/// "Just now", "5 min ago", "2 h ago", "Yesterday", "3 days ago".
pub fn ago(ms: i64) -> String {
    let s = ((now_ms() - ms) / 1000).max(0);
    match s {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => { let d = s / 86_400; if d == 1 { "Yesterday".into() } else { format!("{d} days ago") } }
    }
}
