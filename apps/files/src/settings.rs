//! Per-user settings: %LOCALAPPDATA%\GalaxyStudio\Files\settings.json, plus the suite-wide theme
//! in %LOCALAPPDATA%\GalaxyStudio\suite.json (shared by every Cosmos Suite app).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Backdrop { #[default] Solid, Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    /// Opacity of panel backgrounds over the backdrop.
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.55, Backdrop::Acrylic => 0.42 } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ViewMode { #[default] Details, List, Icons }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum SortBy { #[default] Name, Date, Type, Size }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum GroupBy { #[default] None, Date, Type }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Startup { #[default] Home, LastFolder, Folder }

pub const PALETTE_NAMES_SUITE: [&str; 4] = ["Orange", "Windows 11 (black & blue)", "Windows 11 × One UI", "shellkit"];

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub backdrop: Backdrop,
    pub palette: usize,
    pub show_hidden: bool,
    pub show_ext: bool,
    pub thumbnails: bool,
    /// View of folders that aren't mostly photos/videos and that the user never switched.
    pub view: ViewMode,
    /// The view the user picked per folder (lower-case path → view), bounded.
    pub folder_views: std::collections::BTreeMap<String, ViewMode>,
    /// Tile size in the Icons view (points).
    pub tile: f32,
    pub sort: SortBy,
    pub sort_desc: bool,
    pub group: GroupBy,
    pub startup: Startup,
    pub startup_folder: Option<PathBuf>,
    pub last_folder: Option<PathBuf>,
    pub pinned: Vec<PathBuf>,
    /// Details columns: name, date, type, size.
    pub columns: [f32; 4],
    pub preview: bool,
    pub keys: std::collections::BTreeMap<String, Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            backdrop: Backdrop::Solid, palette: 2, show_hidden: false, show_ext: true, thumbnails: true,
            view: ViewMode::Details, tile: 132.0, sort: SortBy::Name, sort_desc: false, group: GroupBy::None,
            startup: Startup::Home, startup_folder: None, last_folder: None, pinned: Vec::new(),
            columns: [340.0, 150.0, 150.0, 100.0], preview: false, keys: Default::default(), folder_views: Default::default(),
        }
    }
}

/// Key of a folder in `folder_views`.
pub fn view_key(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().to_lowercase();
    let t = s.trim_end_matches('\\');
    if t.len() <= 2 { s } else { t.to_string() }
}

fn base() -> PathBuf { std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio") }
pub fn app_dir() -> PathBuf { base().join("Files") }
fn path() -> PathBuf { app_dir().join("settings.json") }
fn suite_path() -> PathBuf { base().join("suite.json") }

/// The settings as this window last read or wrote them.
static LAST: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

/// `disk` with everything that changed from `last` to `now`.
fn merge(mut disk: Value, last: &Value, now: &Value) -> Value {
    let (Some(d), Some(l), Some(n)) = (disk.as_object_mut(), last.as_object(), now.as_object()) else { return now.clone() };
    for (k, v) in n {
        let old = l.get(k);
        if old == Some(v) { continue; }
        let v = match (d.get(k), old) { (Some(dv), Some(ov)) if v.is_object() && dv.is_object() => merge(dv.clone(), ov, v), _ => v.clone() };
        d.insert(k.clone(), v);
    }
    for k in l.keys().filter(|k| !n.contains_key(*k)) { d.remove(k); }
    disk
}

/// Temp file + rename: nobody ever reads half a file.
fn write(path: &std::path::Path, v: &Value) -> bool {
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let ok = serde_json::to_vec_pretty(v).is_ok_and(|b| std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, path).is_ok());
    if !ok { let _ = std::fs::remove_file(&tmp); }
    ok
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        if let Ok(b) = std::fs::read(path()) {
            match serde_json::from_slice(&b) {
                Ok(v) => s = v,
                // unreadable: start afresh, but keep it for a look
                Err(_) => { let _ = std::fs::copy(path(), path().with_file_name("settings.damaged.json")); }
            }
        }
        *LAST.lock().unwrap() = serde_json::to_value(&s).ok();
        s.read_suite();
        s
    }

    /// The suite's shared theme wins (changed from any Cosmos Suite app). Returns true if it changed.
    pub fn read_suite(&mut self) -> bool {
        let Ok(b) = std::fs::read(suite_path()) else { return false };
        let Ok(v) = serde_json::from_slice::<Value>(&b) else { return false };
        let before = (self.backdrop, self.palette);
        match v["backdrop"].as_str() { Some("Solid") => self.backdrop = Backdrop::Solid, Some("Mica") => self.backdrop = Backdrop::Mica, Some("Acrylic") => self.backdrop = Backdrop::Acrylic, _ => {} }
        if let Some(i) = v["palette"].as_str().and_then(|p| PALETTE_NAMES_SUITE.iter().position(|n| *n == p)) { self.palette = i; }
        before != (self.backdrop, self.palette)
    }

    /// Every window is a program of its own: only what was changed in this one is written, so that
    /// closing an old window doesn't undo what was pinned or set in another.
    pub fn save(&self) {
        let Ok(now) = serde_json::to_value(self) else { return };
        let mut last = LAST.lock().unwrap();
        let disk = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object);
        let v = match (disk, &*last) { (Some(d), Some(l)) => merge(d, l, &now), _ => now.clone() };
        if write(&path(), &v) { *last = Some(now); }
    }

    /// Write the theme to suite.json so every Cosmos Suite app follows.
    pub fn save_suite(&self) {
        let mut v: Value = std::fs::read(suite_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::json!({}));
        v["backdrop"] = self.backdrop.name().into();
        v["palette"] = PALETTE_NAMES_SUITE.get(self.palette).copied().unwrap_or("Windows 11 × One UI").into();
        write(&suite_path(), &v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn two_windows_keep_each_others_changes() {
        let last = json!({ "pinned": [], "tile": 132.0, "folder_views": { "a": "List", "b": "Icons" } });
        // the other window pinned a folder and chose a view; this one changed the size and dropped a view
        let disk = json!({ "pinned": ["C:/x"], "tile": 132.0, "folder_views": { "a": "List", "b": "Icons", "c": "List" }, "newer": 1 });
        let now = json!({ "pinned": [], "tile": 90.0, "folder_views": { "b": "Icons" } });
        assert_eq!(merge(disk, &last, &now), json!({ "pinned": ["C:/x"], "tile": 90.0, "folder_views": { "b": "Icons", "c": "List" }, "newer": 1 }));
    }
}
