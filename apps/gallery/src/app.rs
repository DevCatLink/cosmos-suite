//! Application state and user-level actions (shared by buttons, shortcuts and context menus).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::TextureId;
use serde::{Deserialize, Serialize};

use crate::collections::{Collections, Mark};
use crate::exif::Exif;
use crate::media::Player;
use galaxy_picker::index::{self, Entry, Kind};
use crate::scan::{self, Scanner};
use crate::sys;
use crate::work::Level;

/// Window material, like Windows 11's own apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    /// Opacity of panel backgrounds over the backdrop.
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.62, Backdrop::Acrylic => 0.5 } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Sort { #[default] Newest, Oldest, Name, Size }

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Newest, Sort::Oldest, Sort::Name, Sort::Size];
    pub fn name(self) -> &'static str { match self { Sort::Newest => "Date taken (newest)", Sort::Oldest => "Date taken (oldest)", Sort::Name => "Name", Sort::Size => "File size" } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Filter { #[default] All, Photos, Videos, Raw }

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, Default)]
/// What the grid shows. `Ai` = Cosmos Index results for a query ("cat on a tree"), `Copies` = files that exist more than once, `Album` = one of `App::marks`.
pub enum Source { #[default] All, Folder(PathBuf), Camera(String), Hidden, Ai(String), Favourites, Album(u64), Copies }

/// A question on top of the gallery.
pub enum Ask {
    /// Name of a new album (`id` None, `add` goes into it) or a new name for an old one.
    Name { id: Option<u64>, name: String, add: Vec<u32> },
    /// Which album do these go into?
    AddTo(Vec<u32>),
    DeleteAlbum(u64),
    /// Something to read, with an OK button.
    Note { title: String, text: String },
}

/// Per-user settings: %LOCALAPPDATA%\GalaxyStudio\Gallery\settings.json
/// (the window material and colours are suite-wide: see `load_look`).
#[derive(Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)] pub keys: BTreeMap<String, Vec<String>>,
    /// Folders the user added (sidebar; always scanned, never junk).
    #[serde(default)] pub folders: Vec<PathBuf>,
    /// Folders never scanned.
    #[serde(default)] pub exclude: Vec<PathBuf>,
    #[serde(default = "yes")] pub whole_device: bool,
    #[serde(default = "tile")] pub tile: f32,
    /// Disk budget for the thumbnail cache (MB); older thumbnails are trimmed at start-up.
    #[serde(default = "cache_mb")] pub cache_mb: u32,
    #[serde(default)] pub sort: Sort,
    /// A RAW file and the JPEG of the same shot are one tile (the JPEG).
    #[serde(default)] pub raw_with_jpeg: bool,
    #[serde(default = "volume")] pub volume: f32,
    #[serde(default)] pub muted: bool,
    #[serde(default)] pub loop_video: bool,
    #[serde(default = "slide")] pub slide_secs: f32,
    /// Look used last for developing raw photos.
    #[serde(default)] pub look: Option<crate::develop::Look>,
}
fn yes() -> bool { true }
fn tile() -> f32 { 150.0 }
fn cache_mb() -> u32 { 1024 }
fn volume() -> f32 { 0.8 }
fn slide() -> f32 { 4.0 }

impl Default for Settings {
    fn default() -> Self { serde_json::from_str("{}").unwrap() }
}

impl Settings {
    fn path() -> PathBuf { index::app_dir().join("settings.json") }
    pub fn load() -> Self {
        let Ok(b) = std::fs::read(Self::path()) else { return Self::default() };
        serde_json::from_slice(&b).unwrap_or_else(|e| {
            // damaged: start with the defaults, but keep the old file (folders and shortcuts are in it)
            crate::log::line(&format!("settings.json can't be read ({e}); kept as settings.broken.json"));
            let _ = std::fs::copy(Self::path(), Self::path().with_file_name("settings.broken.json"));
            Self::default()
        })
    }
    /// `--scan-all`: include every drive from now on, or the next normal scan would drop its photos again.
    /// Changes only that key; a settings file that can't be read is left alone.
    pub fn turn_on_whole_device() {
        let mut v = match std::fs::read(Self::path()) {
            Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) { Ok(v) if v.is_object() => v, _ => return },
            Err(_) => return, // no file yet: on by default
        };
        if v.get("whole_device").and_then(|x| x.as_bool()) != Some(false) { return; }
        v["whole_device"] = true.into();
        if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = galaxy_window_state::write_atomic(&Self::path(), &b); }
    }
    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = galaxy_window_state::write_atomic(&Self::path(), &b); }
    }
}

/// Where the gallery was left: %LOCALAPPDATA%\GalaxyStudio\Gallery\view.json (sort and tile size are in `Settings`).
#[derive(Serialize, Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
pub struct LastView {
    pub source: Source,
    pub filter: Filter,
    /// First photo of the top row on screen; None = scrolled to the very top (so new photos show up there).
    pub top: Option<PathBuf>,
}

fn suite_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("suite.json")
}

/// Suite-wide look shared by every Cosmos Suite app: `%LOCALAPPDATA%\GalaxyStudio\suite.json` =
/// `{"backdrop":"Solid"|"Mica"|"Acrylic","palette":"Windows 11 × One UI"}` (palette by name).
pub fn load_look() -> (Backdrop, usize) {
    let v: serde_json::Value = std::fs::read(suite_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let backdrop = v.get("backdrop").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
    let palette = v.get("palette").and_then(|p| p.as_str())
        .and_then(|n| crate::ui::PALETTE_NAMES.iter().position(|x| *x == n))
        .unwrap_or(crate::ui::DEFAULT_PALETTE);
    (backdrop, palette)
}

/// Write the look so the other apps follow (other keys in suite.json are kept).
pub fn save_look(b: Backdrop, palette: usize) {
    let p = suite_path();
    let mut v = serde_json::json!({});
    for _ in 0..5 {
        match std::fs::read(&p) {
            Ok(b) => if let Some(old) = serde_json::from_slice::<serde_json::Value>(&b).ok().filter(|o| o.is_object()) { v = old; break; },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => {}
        }
        // another app is writing it right now: wait, or its other keys would be lost
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    v["backdrop"] = serde_json::json!(b.name());
    v["palette"] = serde_json::json!(crate::ui::PALETTE_NAMES[palette.min(crate::ui::PALETTE_NAMES.len() - 1)]);
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = galaxy_window_state::write_atomic(&p, &b); }
}

/// `lower` (a lower-cased path) is `dir` (lower-cased, no trailing backslash) or inside it.
pub fn under_lower(lower: &str, dir: &str) -> bool {
    lower.starts_with(dir) && (lower.len() == dir.len() || lower.as_bytes()[dir.len()] == b'\\')
}

pub struct Item {
    pub e: Entry,
    pub lower: String,
    pub gone: bool,
    /// Counts changes of the file: a decode that started before the last one is out of date.
    pub rev: u32,
}

/// What the grid shows: item ids in display order, grouped by day.
#[derive(Default)]
pub struct View {
    pub ids: Vec<u32>,
    /// (index into ids where the group starts, label)
    pub groups: Vec<(usize, String)>,
    /// Photos that stand for their RAW file too.
    pub with_raw: std::collections::HashSet<u32>,
    pub generation: u64,
}

/// Sidebar entry with its item count.
pub struct Place { pub name: String, pub icon: &'static str, pub source: Source, pub count: usize, pub removable: bool }

pub struct Thumb { pub tex: TextureId, pub size: [f32; 2], pub bytes: usize, pub used: u64 }

/// The id of a texture we made ourselves (goes into `App::to_free` when it's no longer needed).
pub fn user_tex(t: TextureId) -> Option<u64> { if let TextureId::User(u) = t { Some(u) } else { None } }

#[derive(Clone, Copy)]
pub struct ImgTex { pub tex: TextureId, pub w: u32, pub h: u32 }

pub struct Viewer {
    pub list: Vec<u32>,
    pub pos: usize,
    /// Videos in `list`.
    pub videos: usize,
    /// None = fit to window; Some(s) = screen pixels per image pixel.
    pub zoom: Option<f32>,
    pub pan: egui::Vec2,
    /// Extra quarter turns clockwise (not saved yet / can't be saved).
    pub rot: u32,
    pub info: bool,
    /// Running slideshow: since when this photo is shown.
    pub slideshow: Option<Instant>,
    /// The slideshow is paused (it stays on this photo).
    pub slide_hold: bool,
    /// Last pointer activity (controls hide after a while).
    pub active: Instant,
    pub exif: Option<(u32, Option<Exif>)>,
    /// Video seek-bar previews for the current video: bucket → texture.
    pub hover: HashMap<u32, ImgTex>,
    pub hover_want: Option<(u32, f64)>,
    pub speed: f32,
    /// Seek bar drag in progress (shows keyframes, exact seek on release).
    pub scrub: Option<f64>,
}

impl Viewer {
    pub fn current(&self) -> u32 { self.list[self.pos.min(self.list.len().saturating_sub(1))] }
}

/// Thumbnail texture budget on the GPU (bytes).
pub const THUMB_BUDGET: usize = 96 << 20;
/// `THUMB_BUDGET` scaled by RAM (the laptop's 8 GB: as before; 32 GB: 384 MB of thumbnails, so
/// scrolling back through a big library on the desktop doesn't decode them again).
pub fn thumb_budget() -> usize { THUMB_BUDGET * crate::hw::ram_scale() }

pub struct App {
    /// Cosmos Update: chip, Updates settings page, install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Close at the end of this frame (restart to update / roll back).
    pub quit: bool,
    pub settings: Settings,
    pub backdrop: Backdrop,
    pub palette: usize,
    pub translucent_ok: bool,
    pub keymap: crate::keymap::Keymap,
    pub hwnd: windows::Win32::Foundation::HWND,
    // ---- catalog
    pub items: Vec<Item>,
    pub by_path: HashMap<PathBuf, u32>,
    pub view: View,
    pub view_dirty: bool,
    pub view_built: Instant,
    /// Favourites and albums.
    pub marks: Collections,
    /// A scan has finished since the start, so what is missing now is really missing.
    pub scanned: bool,
    /// Favourites and album photos outside the scanned folders, read on a short-lived thread; each is looked up once.
    outside: std::sync::Arc<std::sync::Mutex<Vec<Entry>>>,
    outside_tried: HashSet<PathBuf>,
    pub places: Vec<Place>,
    pub hidden_count: usize,
    pub counts: (usize, usize),
    pub source: Source,
    /// The last source worth coming back to (not search results or hidden files).
    pub home: Source,
    pub filter: Filter,
    /// Saves `last_view` (honours the suite's "Remember window size and position" switch).
    pub view_store: galaxy_window_state::view::Store<LastView>,
    /// Scroll here once the index is loaded (restoring the last view).
    pub restore_top: Option<PathBuf>,
    /// First item of the top row on screen; None at the very top.
    pub top_item: Option<u32>,
    pub search: String,
    pub progress: scan::Progress,
    pub scanner: Scanner,
    pub selected: Vec<u32>,
    pub scroll_to_top: bool,
    // ---- thumbnails
    pub thumbs: HashMap<u32, Thumb>,
    pub thumb_bytes: usize,
    pub thumb_failed: HashSet<u32>,
    /// Item ids the grid wants thumbnails for (filled each frame, most urgent last).
    pub want: Vec<u32>,
    /// Texture ids the runtime must free.
    pub to_free: Vec<u64>,
    pub frame: u64,
    // ---- viewer
    pub viewer: Option<Viewer>,
    /// Closing is deferred to the start of the next frame, so code later in the same frame never sees the viewer vanish.
    pub close_req: bool,
    /// Screen-size images of the current photo and its neighbours.
    pub images: HashMap<u32, ImgTex>,
    /// Full-resolution image of the current photo.
    pub full: Option<(u32, ImgTex)>,
    pub img_want: Vec<(u32, Level)>,
    pub img_failed: HashSet<(u32, Level)>,
    pub player: Option<Player>,
    pub video_tex: Option<ImgTex>,
    /// The player couldn't be created: not tried again before the next video is opened.
    pub player_failed: bool,
    /// Where the video was (seconds, playing) when the GPU device got lost.
    pub resume_at: Option<(f64, bool)>,
    pub screen_px: (u32, u32),
    // ---- chrome
    pub fullscreen: bool,
    pub settings_open: bool,
    pub settings_page: u8,
    pub key_listen: Option<&'static str>,
    pub settings_msg: String,
    pub confirm_delete: Option<Vec<u32>>,
    pub ask: Option<Ask>,
    pub develop: crate::develop::Develop,
    pub picker: Option<galaxy_picker::Picker>,
    pub toast: Option<(String, Instant)>,
    pub focus_search: bool,
    pub perf_hud: bool,
    pub perf: (f32, f32),
    /// Installed Cosmos Suite siblings (actions for missing apps are hidden).
    pub sib: sys::Siblings,
    /// Windows known folders (looked up once).
    pub known: Vec<(&'static str, &'static str, PathBuf)>,
    /// Cosmos Index search: answer slot, request serial, results (best first), state.
    pub ai_slot: crate::index_client::Slot,
    pub ai_serial: u64,
    pub ai_results: Vec<PathBuf>,
    pub ai_busy: bool,
    pub ai_error: Option<String>,
    pub copies: crate::copies::Copies,
    pub wake: crate::work::Wake,
}

impl App {
    pub fn new(hwnd: windows::Win32::Foundation::HWND, scanner: Scanner, settings: Settings, wake: crate::work::Wake) -> Self {
        let (backdrop, palette) = load_look();
        crate::ui::set_palette(palette);
        let keymap = crate::keymap::Keymap::from_overrides(&settings.keys);
        let (view_store, last) = galaxy_window_state::view::Store::<LastView>::load("Gallery");
        App {
            settings, backdrop, palette, translucent_ok: false, keymap, hwnd,
            items: Vec::new(), by_path: HashMap::new(), view: View::default(), view_dirty: true, view_built: Instant::now(),
            marks: Collections::load(index::app_dir().join("collections.json")), scanned: false, outside: Default::default(), outside_tried: HashSet::new(),
            places: Vec::new(), hidden_count: 0, counts: (0, 0), source: last.source.clone(), home: last.source, filter: last.filter, view_store, restore_top: last.top, top_item: None, search: String::new(),
            progress: scan::Progress::default(), scanner, selected: Vec::new(), scroll_to_top: false,
            thumbs: HashMap::new(), thumb_bytes: 0, thumb_failed: HashSet::new(), want: Vec::new(), to_free: Vec::new(), frame: 0,
            viewer: None, close_req: false, images: HashMap::new(), full: None, img_want: Vec::new(), img_failed: HashSet::new(),
            player: None, video_tex: None, player_failed: false, resume_at: None, screen_px: (1920, 1080),
            fullscreen: false, settings_open: false, settings_page: 0, key_listen: None, settings_msg: String::new(),
            upd: galaxy_update::ui::Updater::new("Gallery", env!("CARGO_PKG_VERSION")), quit: false,
            confirm_delete: None, copies: Default::default(), ask: None, develop: Default::default(), picker: None, toast: None, focus_search: false, perf_hud: false, perf: (0.0, 0.0),
            sib: sys::Siblings::detect(),
            known: index::known_folders(),
            ai_slot: Default::default(), ai_serial: 0, ai_results: Vec::new(), ai_busy: false, ai_error: None, wake,
        }
    }

    pub fn save_settings(&mut self) {
        self.settings.keys = self.keymap.overrides();
        self.settings.save();
    }

    pub fn toast(&mut self, msg: impl Into<String>) { self.toast = Some((msg.into(), Instant::now())); }

    pub fn scan_rules(&self) -> scan::Rules {
        scan::Rules { whole_device: self.settings.whole_device, include: self.settings.folders.clone(), exclude: self.settings.exclude.clone() }
    }

    pub fn push_rules(&self) { let _ = self.scanner.tx.send(scan::Cmd::Rules(self.scan_rules())); }

    // ------------------------------------------------------------ catalog

    pub fn upsert(&mut self, list: Vec<Entry>) {
        for e in list {
            match self.by_path.get(&e.path) {
                Some(&id) => {
                    let it = &mut self.items[id as usize];
                    let changed_file = it.e.size != e.size || it.e.mtime != e.mtime;
                    it.e = e;
                    it.gone = false;
                    if changed_file {
                        it.rev += 1;
                        self.drop_thumb(id);
                        self.thumb_failed.remove(&id);
                        self.img_failed.retain(|f| f.0 != id);
                        self.drop_photo(id);
                    }
                }
                None => {
                    let id = self.items.len() as u32;
                    self.by_path.insert(e.path.clone(), id);
                    let lower = e.path.to_string_lossy().to_lowercase();
                    self.items.push(Item { e, lower, gone: false, rev: 0 });
                }
            }
        }
        self.view_dirty = true;
    }

    pub fn remove(&mut self, paths: &[PathBuf]) {
        for p in paths {
            if let Some(&id) = self.by_path.get(p) { self.items[id as usize].gone = true; self.drop_thumb(id); }
        }
        let items = &self.items;
        self.selected.retain(|i| !items[*i as usize].gone);
        self.view_dirty = true;
    }

    /// Forget the decoded pictures of one photo (its file changed).
    fn drop_photo(&mut self, id: u32) {
        let full = if self.full.is_some_and(|f| f.0 == id) { self.full.take().map(|f| f.1) } else { None };
        for t in self.images.remove(&id).into_iter().chain(full) { self.to_free.extend(user_tex(t.tex)); }
    }

    pub fn drop_thumb(&mut self, id: u32) {
        if let Some(t) = self.thumbs.remove(&id) {
            self.thumb_bytes -= t.bytes;
            self.to_free.extend(user_tex(t.tex));
        }
    }

    /// Keep the GPU thumbnail cache within budget (least recently drawn go first).
    pub fn trim_thumbs(&mut self) {
        let budget = thumb_budget();
        if self.thumb_bytes <= budget { return; }
        let mut v: Vec<(u32, u64)> = self.thumbs.iter().map(|(k, t)| (*k, t.used)).collect();
        v.sort_by_key(|x| x.1);
        for (id, used) in v {
            if self.thumb_bytes <= budget * 3 / 4 || used + 2 >= self.frame { break; }
            self.drop_thumb(id);
        }
    }

    fn admits(&self, it: &Item, q: &str, folder: &str) -> bool {
        if it.gone { return false; }
        let e = &it.e;
        let junk_ok = matches!(self.source, Source::Hidden) == e.junk.is_some() || matches!(self.source, Source::Ai(_) | Source::Favourites | Source::Album(_));
        if !junk_ok { return false; }
        let kind_ok = match self.filter { Filter::All => true, Filter::Photos => e.kind != Kind::Video, Filter::Videos => e.kind == Kind::Video, Filter::Raw => e.kind == Kind::Raw };
        if !kind_ok { return false; }
        let src_ok = match &self.source {
            Source::All | Source::Hidden | Source::Ai(_) => true,
            Source::Folder(_) => under_lower(&it.lower, folder),
            Source::Camera(c) => e.camera == *c,
            // `rebuild_view` only asks about their members
            Source::Favourites | Source::Album(_) | Source::Copies => true,
        };
        src_ok && (q.is_empty() || {
            it.lower.contains(q) || e.camera.to_lowercase().contains(q) || index::day_label(e.taken).to_lowercase().contains(q)
        })
    }

    /// Rebuild the grid order, groups and sidebar counts.
    pub fn rebuild_view(&mut self) {
        self.view_dirty = false;
        self.view_built = Instant::now();
        self.view.with_raw.clear();
        self.sync_marks();
        let q = self.search.to_lowercase();
        let folder = match &self.source { Source::Folder(d) => d.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string(), _ => String::new() };
        if let Source::Ai(query) = &self.source {
            // Cosmos Index results, best match first
            let ids: Vec<u32> = self.ai_results.iter().filter_map(|p| self.by_path.get(p).copied())
                .filter(|&i| self.admits(&self.items[i as usize], "", "")).collect();
            self.view.groups = if ids.is_empty() { Vec::new() } else { vec![(0, format!("Best matches for “{query}”"))] };
            self.view.ids = ids;
            self.view.generation += 1;
            self.trim_selection();
            self.rebuild_places();
            return;
        }
        if self.source == Source::Copies {
            // whole groups: a photo without its copies would say nothing
            let all = self.copy_groups();
            (self.view.ids, self.view.groups) = Default::default();
            for g in all {
                if !g.iter().any(|&i| self.admits(&self.items[i as usize], &q, "")) { continue; }
                let e = &self.items[g[0] as usize].e;
                let name = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.view.groups.push((self.view.ids.len(), format!("{name} · {} times, {} each", g.len(), crate::ui::viewer::human_size(e.size))));
                self.view.ids.extend(g);
            }
            self.view.generation += 1;
            self.trim_selection();
            self.rebuild_places();
            return;
        }
        let mut ids: Vec<u32> = match self.source {
            Source::Favourites => self.ids_of(self.marks.favourites()).into_iter().collect(),
            Source::Album(a) => self.marks.album(a).map(|a| self.ids_of(&a.items)).unwrap_or_default().into_iter().collect(),
            _ => (0..self.items.len() as u32).collect(),
        };
        ids.sort_unstable();
        ids.retain(|&i| self.admits(&self.items[i as usize], &q, &folder));
        // the RAW chip is there to see the RAW files, favourites and albums show what was put in
        if self.settings.raw_with_jpeg && self.filter != Filter::Raw && !matches!(self.source, Source::Favourites | Source::Album(_)) {
            let (raw, with) = raw_beside(ids.iter().map(|&i| { let it = &self.items[i as usize]; (i, &*it.lower, it.e.kind) }));
            ids.retain(|i| !raw.contains(i));
            self.view.with_raw = with;
        }
        let it = &self.items;
        match self.settings.sort {
            Sort::Newest => ids.sort_by(|a, b| it[*b as usize].e.taken.cmp(&it[*a as usize].e.taken)),
            Sort::Oldest => ids.sort_by(|a, b| it[*a as usize].e.taken.cmp(&it[*b as usize].e.taken)),
            Sort::Name => ids.sort_by(|a, b| it[*a as usize].e.path.file_name().cmp(&it[*b as usize].e.path.file_name())),
            Sort::Size => ids.sort_by(|a, b| it[*b as usize].e.size.cmp(&it[*a as usize].e.size)),
        }
        let mut groups = Vec::new();
        if matches!(self.settings.sort, Sort::Newest | Sort::Oldest) {
            let today = (index::now_unix() + index::local_offset()).div_euclid(86_400);
            let mut last = i64::MIN;
            for (i, id) in ids.iter().enumerate() {
                let day = it[*id as usize].e.taken.div_euclid(86_400);
                if day != last {
                    last = day;
                    let (_, m, d, _) = index::civil(day);
                    let label = match today - day {
                        0 => format!("Today · {d} {}", &index::MONTHS[m as usize - 1][..3]),
                        1 => format!("Yesterday · {d} {}", &index::MONTHS[m as usize - 1][..3]),
                        _ => index::day_label(day * 86_400),
                    };
                    groups.push((i, label));
                }
            }
        } else if !ids.is_empty() {
            groups.push((0, self.settings.sort.name().to_string()));
        }
        self.view.ids = ids;
        self.view.groups = groups;
        self.view.generation += 1;
        self.trim_selection();
        self.rebuild_places();
    }

    /// Photos hidden by a filter or a search don't stay selected: Delete would still reach them.
    fn trim_selection(&mut self) {
        if self.selected.is_empty() { return; }
        let shown: std::collections::HashSet<u32> = self.view.ids.iter().copied().collect();
        self.selected.retain(|i| shown.contains(i));
    }

    fn rebuild_places(&mut self) {
        let mut places = vec![Place { name: "All".into(), icon: crate::ui::ic::ALL, source: Source::All, count: 0, removable: false },
            Place { name: "Favourites".into(), icon: crate::ui::ic::HEART, source: Source::Favourites, count: self.ids_of(self.marks.favourites()).len(), removable: false }];
        for (name, icon, path) in self.known.clone() {
            places.push(Place { name: name.into(), icon, source: Source::Folder(path), count: 0, removable: false });
        }
        let removable: Vec<PathBuf> = scan::drives().into_iter().filter(|d| d.1).map(|d| d.0).collect();
        let mut cams: BTreeMap<String, usize> = BTreeMap::new();
        let (mut hidden, mut photos, mut videos) = (0, 0, 0);
        let mut drive_counts: Vec<usize> = vec![0; removable.len()];
        let user: Vec<PathBuf> = self.settings.folders.clone();
        let mut user_counts = vec![0usize; user.len()];
        let low = |d: &PathBuf| d.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
        let known: Vec<String> = self.known.iter().map(|k| low(&k.2)).collect();
        let (rem_l, user_l): (Vec<String>, Vec<String>) = (removable.iter().map(low).collect(), user.iter().map(low).collect());
        let mut known_counts = vec![0usize; known.len()];
        for it in self.items.iter().filter(|i| !i.gone) {
            if it.e.junk.is_some() { hidden += 1; continue; }
            if it.e.kind == Kind::Video { videos += 1 } else { photos += 1 }
            if !it.e.camera.is_empty() { *cams.entry(it.e.camera.clone()).or_default() += 1; }
            for (i, k) in known.iter().enumerate() { if under_lower(&it.lower, k) { known_counts[i] += 1; } }
            for (i, k) in rem_l.iter().enumerate() { if under_lower(&it.lower, k) { drive_counts[i] += 1; } }
            for (i, k) in user_l.iter().enumerate() { if under_lower(&it.lower, k) { user_counts[i] += 1; } }
        }
        places[0].count = photos + videos;
        for (p, c) in places.iter_mut().skip(2).zip(known_counts) { p.count = c; }
        for a in self.marks.albums() {
            places.push(Place { name: a.name.clone(), icon: crate::ui::ic::ALBUM, source: Source::Album(a.id), count: self.ids_of(&a.items).len(), removable: false });
        }
        // cameras with a real collection (10+ shots, or any Samsung NX), biggest first, at most 6
        let mut cams: Vec<(String, usize)> = cams.into_iter().filter(|(n, c)| *c >= 10 || n.to_uppercase().contains(" NX")).collect();
        cams.sort_by_key(|c| std::cmp::Reverse(c.1));
        cams.truncate(6);
        for (name, n) in cams {
            let label = format!("Camera ({})", name.trim_start_matches("SAMSUNG ").trim());
            places.push(Place { name: label, icon: crate::ui::ic::CAMERA, source: Source::Camera(name), count: n, removable: false });
        }
        for (d, n) in removable.into_iter().zip(drive_counts) {
            if n == 0 { continue; }
            let letter = d.to_string_lossy().trim_end_matches('\\').to_string();
            places.push(Place { name: format!("SD card / USB ({letter})"), icon: crate::ui::ic::DRIVE, source: Source::Folder(d), count: n, removable: true });
        }
        for (d, n) in user.into_iter().zip(user_counts) {
            let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.display().to_string());
            places.push(Place { name, icon: crate::ui::ic::FOLDER, source: Source::Folder(d), count: n, removable: false });
        }
        self.places = places;
        self.hidden_count = hidden;
        self.counts = (photos, videos);
    }

    /// Ask Cosmos Index for photos matching a description.
    pub fn ai_search(&mut self, q: String) {
        self.ai_serial += 1;
        self.ai_busy = true;
        self.ai_error = None;
        self.ai_results.clear();
        let w = self.wake.clone();
        crate::index_client::search(q.clone(), self.ai_serial, self.ai_slot.clone(), move || w());
        self.set_source(Source::Ai(q));
        self.view_dirty = true;
    }

    /// Pick up a finished Cosmos Index answer.
    pub fn poll_ai(&mut self) {
        let got = self.ai_slot.lock().unwrap().take();
        if let Some((serial, r)) = got {
            if serial != self.ai_serial { return; }
            self.ai_busy = false;
            match r { Ok(v) => self.ai_results = v.into_iter().map(|x| x.0).collect(), Err(e) => self.ai_error = Some(e) }
            self.view_dirty = true;
        }
    }

    pub fn set_source(&mut self, s: Source) {
        if !matches!(s, Source::Hidden | Source::Ai(_) | Source::Copies) { self.home = s.clone(); }
        if self.source != s { self.source = s; self.view_dirty = true; self.scroll_to_top = true; self.selected.clear(); }
    }

    /// Remember the place, filter and scroll position for the next start (written only when changed).
    pub fn save_view(&mut self) {
        let top = if self.source != self.home { None }
            else if self.restore_top.is_some() { self.restore_top.clone() } // closed before the index was loaded
            else { self.top_item.map(|i| self.path_of(i).to_path_buf()) };
        self.view_store.update(&LastView { source: self.home.clone(), filter: self.filter, top });
    }

    /// The place on screen is gone (SD card pulled out, folder or camera no longer in the library): show everything.
    pub fn check_source(&mut self) {
        if !matches!(self.source, Source::Folder(_) | Source::Camera(_) | Source::Album(_)) { return; }
        self.rebuild_view();
        if !self.places.iter().any(|p| p.source == self.source) { self.set_source(Source::All); }
    }

    // ------------------------------------------------------------ opening

    /// Open the viewer at item `id`, browsing `list`.
    pub fn open_item(&mut self, id: u32, list: Vec<u32>) {
        let pos = list.iter().position(|x| *x == id).unwrap_or(0);
        let list = if list.is_empty() { vec![id] } else { list };
        self.close_req = false;
        self.free_hover();
        self.viewer = Some(Viewer {
            list, pos, videos: 0, zoom: None, pan: egui::Vec2::ZERO, rot: 0, info: false, slideshow: None, slide_hold: false, active: Instant::now(),
            exif: None, hover: HashMap::new(), hover_want: None, speed: 1.0, scrub: None,
        });
        self.on_item_changed();
    }

    /// Files/folders from the command line, the picker or drag & drop.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let Some(first) = paths.first().cloned() else { return };
        if first.is_dir() {
            if !self.settings.folders.iter().any(|f| f == &first) { self.settings.folders.push(first.clone()); self.save_settings(); self.push_rules(); }
            let _ = self.scanner.tx.send(scan::Cmd::Rescan { roots: Some(vec![first.clone()]), urgent: true });
            self.set_source(Source::Folder(first));
            self.close_viewer();
            return;
        }
        // Files: browse their folder (like Photos), or just the given files when several were passed.
        // (one directory listing; its metadata comes free with the listing on Windows)
        let mut found: Vec<(PathBuf, std::fs::Metadata)> = Vec::new();
        if paths.len() > 1 {
            for p in paths { if let (Some(_), Ok(m)) = (index::kind_of(&p), std::fs::metadata(&p)) { found.push((p, m)); } }
        } else {
            if let Some(dir) = first.parent() {
                if let Ok(rd) = std::fs::read_dir(dir) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if index::kind_of(&p).is_none() { continue; }
                        if let Ok(m) = e.metadata() { if m.is_file() { found.push((p, m)); } }
                    }
                }
            }
            found.sort_by_key(|(p, _)| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            if !found.iter().any(|(p, _)| *p == first) { if let Ok(m) = std::fs::metadata(&first) { found.push((first.clone(), m)); } }
        }
        let mut list = Vec::new();
        let mut fresh = Vec::new();
        for (p, md) in &found {
            if !self.by_path.contains_key(p) {
                if let Some(k) = index::kind_of(p) { fresh.push(index::entry_from_fs(p.clone(), k, md)); }
            }
        }
        let files: Vec<PathBuf> = found.into_iter().map(|x| x.0).collect();
        if !fresh.is_empty() { self.upsert(fresh); }
        for p in &files { if let Some(&id) = self.by_path.get(p) { list.push(id); } }
        if let Some(&id) = self.by_path.get(&first) { self.open_item(id, list); }
    }

    /// Reset per-item viewer state and start loading.
    pub fn on_item_changed(&mut self) {
        self.player_failed = false;
        let Some(v) = &mut self.viewer else { return };
        v.zoom = None;
        v.pan = egui::Vec2::ZERO;
        v.rot = 0;
        v.scrub = None;
        v.videos = v.list.iter().filter(|i| self.items[**i as usize].e.kind == Kind::Video).count();
        let id = v.current();
        let list = v.list.clone();
        let pos = v.pos;
        // keep screen images of the neighbours only
        let keep: HashSet<u32> = [pos.wrapping_sub(1), pos, pos + 1].iter().filter_map(|i| list.get(*i)).copied().collect();
        let drop: Vec<u32> = self.images.keys().filter(|k| !keep.contains(k)).copied().collect();
        for k in drop { if let Some(t) = self.images.remove(&k) { self.to_free.extend(user_tex(t.tex)); } }
        if self.full.is_some_and(|f| f.0 != id) { if let Some((_, t)) = self.full.take() { self.to_free.extend(user_tex(t.tex)); } }
        self.free_hover();
        let is_video = self.items[id as usize].e.kind == Kind::Video;
        if let Some(p) = &mut self.player {
            if is_video {
                p.open(&self.items[id as usize].e.path.clone());
                p.set_volume(self.settings.volume);
                p.set_muted(self.settings.muted);
                p.set_loop(self.settings.loop_video);
                p.set_rate(1.0);
            } else if p.path.is_some() { p.close(); }
        }
        if let Some(t) = self.video_tex.take() { self.to_free.extend(user_tex(t.tex)); }
        if let Some(v) = &mut self.viewer { v.speed = 1.0; v.exif = None; }
    }

    pub fn close_viewer(&mut self) {
        if let Some(p) = &mut self.player { p.close(); }
        if let Some(t) = self.video_tex.take() { self.to_free.extend(user_tex(t.tex)); }
        for (_, t) in self.images.drain() { self.to_free.extend(user_tex(t.tex)); }
        if let Some((_, t)) = self.full.take() { self.to_free.extend(user_tex(t.tex)); }
        self.free_hover();
        self.viewer = None;
    }

    /// Seek-bar previews of the video that was open.
    fn free_hover(&mut self) {
        let Some(v) = &mut self.viewer else { return };
        for (_, t) in v.hover.drain() { self.to_free.extend(user_tex(t.tex)); }
    }

    /// The GPU device was replaced: every texture is gone and is made again when it's needed. A video
    /// starts again where it was.
    pub fn gpu_reset(&mut self) {
        self.thumbs.clear();
        self.thumb_bytes = 0;
        self.images.clear();
        self.full = None;
        self.img_failed.clear();
        self.video_tex = None;
        self.to_free.clear();
        if let Some(p) = &mut self.picker { p.forget_textures(); }
        self.develop.forget_texture();
        if let Some(v) = &mut self.viewer { v.hover.clear(); }
        if let Some(p) = self.player.take() { if p.path.is_some() { self.resume_at = Some((p.time(), p.playing())); } }
    }

    pub fn step(&mut self, d: i32) {
        let Some(v) = &mut self.viewer else { return };
        let n = v.list.len() as i32;
        if n <= 1 { return; }
        let p = (v.pos as i32 + d).rem_euclid(n) as usize;
        if p != v.pos { v.pos = p; self.on_item_changed(); }
    }

    // ------------------------------------------------------------ slideshow and Now Bar

    /// Next photo of a running slideshow when its time is up. Returns how long this one still stays.
    pub fn slide_tick(&mut self) -> Option<Duration> {
        let secs = Duration::from_secs_f32(self.settings.slide_secs.max(1.0));
        let v = self.viewer.as_mut().filter(|v| !v.slide_hold)?;
        let left = secs.saturating_sub(v.slideshow?.elapsed());
        if !left.is_zero() { return Some(left); }
        v.slideshow = Some(Instant::now());
        self.step(1);
        Some(secs)
    }

    pub fn hold_slideshow(&mut self, hold: bool) {
        let Some(v) = &mut self.viewer else { return };
        if v.slideshow.is_none() || v.slide_hold == hold { return; }
        v.slide_hold = hold;
        v.slideshow = Some(Instant::now());
        if let Some(p) = self.player.as_mut().filter(|p| p.path.is_some()) { if hold { p.pause() } else { p.play() } }
    }

    /// The open video or running slideshow for the Now Bar, with the position in seconds.
    pub fn now_playing(&self) -> Option<(crate::nowbar::Info, f64)> {
        let v = self.viewer.as_ref()?;
        let e = &self.items[v.current() as usize].e;
        let info = |text, slideshow, playing, more, len| crate::nowbar::Info {
            title: e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            text, slideshow, playing, more, len, path: e.path.clone(), kind: e.kind, thumb: e.thumb.clone(), cloud: e.cloud,
        };
        let n = v.list.len();
        if let Some(t) = v.slideshow {
            let secs = self.settings.slide_secs.max(1.0) as f64;
            let on = if v.slide_hold { 0.0 } else { t.elapsed().as_secs_f64().min(secs) };
            return Some((info(format!("Slideshow · {} of {n}", v.pos + 1), true, !v.slide_hold, n > 1, n as f64 * secs), v.pos as f64 * secs + on));
        }
        let p = self.player.as_ref().filter(|p| p.path.as_ref() == Some(&e.path) && p.error().is_none())?;
        Some((info(index::datetime_label(e.taken), false, p.playing(), v.videos > 1, p.duration()), p.time()))
    }

    /// A button in the Now Bar (or a media key).
    pub fn now_command(&mut self, c: crate::nowbar::Cmd) {
        use crate::nowbar::Cmd;
        let secs = self.settings.slide_secs.max(1.0) as f64;
        let Some(v) = &mut self.viewer else { return };
        if v.slideshow.is_some() {
            match c {
                Cmd::Play | Cmd::Pause => return self.hold_slideshow(c == Cmd::Pause),
                Cmd::Next => self.step(1),
                Cmd::Prev => self.step(-1),
                Cmd::Seek(t) => { let to = ((t / secs) as usize).min(v.list.len() - 1); let d = to as i32 - v.pos as i32; self.step(d) }
            }
            if let Some(v) = &mut self.viewer { v.slideshow = Some(Instant::now()); }
            return;
        }
        let Some(p) = self.player.as_mut().filter(|p| p.path.is_some()) else { return };
        match c {
            Cmd::Play => p.play(),
            Cmd::Pause => p.pause(),
            Cmd::Seek(t) => p.seek(t, false),
            // from video to video: a photo in between has nothing to play
            Cmd::Next | Cmd::Prev => {
                let video = |id: &u32| self.items[*id as usize].e.kind == Kind::Video;
                if let Some(d) = next_video(&v.list.iter().map(video).collect::<Vec<_>>(), v.pos, c == Cmd::Next) { self.step(d); }
            }
        }
    }

    // ------------------------------------------------------------ file actions

    /// The items an action applies to: the open item in the viewer, else the selection.
    pub fn targets(&self) -> Vec<u32> {
        if let Some(v) = &self.viewer { return vec![v.current()]; }
        self.selected.clone()
    }

    fn paths(&self, ids: &[u32]) -> Vec<PathBuf> { ids.iter().map(|i| self.items[*i as usize].e.path.clone()).collect() }

    /// Photos → Cosmos Photo, videos → Cosmos Studio (added to its current project).
    pub fn edit(&mut self, ids: &[u32]) {
        let (videos, photos): (Vec<u32>, Vec<u32>) = ids.iter().partition(|i| self.items[**i as usize].e.kind == Kind::Video);
        let mut msgs = Vec::new();
        if !photos.is_empty() { if let Err(e) = sys::launch("GalaxyPhoto", "Cosmos Photo", &self.paths(&photos)) { msgs.push(e); } }
        if !videos.is_empty() {
            let mut args: Vec<std::ffi::OsString> = Vec::new();
            for p in self.paths(&videos) { args.push("--import".into()); args.push(p.into()); }
            if let Err(e) = sys::launch_args("GalaxyVideo", "Cosmos Studio", &args) { msgs.push(e); }
        }
        if !msgs.is_empty() { self.toast(msgs.join("\n")); }
        else if let Some(p) = &mut self.player { p.pause(); }
    }

    /// The raw photos among these (what Develop works on).
    pub fn raws(&self, ids: &[u32]) -> Vec<u32> { ids.iter().copied().filter(|i| self.items[*i as usize].e.kind == Kind::Raw).collect() }

    /// Open the Develop window for the raw photos among these.
    pub fn develop(&mut self, ids: &[u32]) {
        if !self.sib.develop { return; }
        let ids = self.raws(ids);
        let photos = self.paths(&ids);
        if let Err(e) = self.develop.open(photos, self.settings.look.clone(), self.wake.clone()) { self.toast(e); }
    }

    pub fn close_develop(&mut self) {
        if let Some(d) = &self.develop.dialog {
            let look = Some(d.look.clone());
            if self.settings.look != look { self.settings.look = look; self.save_settings(); }
        }
        if let Some(t) = self.develop.close() { self.to_free.extend(user_tex(t.tex)); }
    }

    pub fn on_developed(&mut self, f: crate::develop::Finished) {
        let n = f.saved.len();
        if n > 0 {
            let mut dirs: Vec<PathBuf> = f.saved.iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
            dirs.sort();
            dirs.dedup();
            let _ = self.scanner.tx.send(scan::Cmd::Rescan { roots: Some(dirs), urgent: true });
        }
        let photos = if n == 1 { "1 developed photo".to_string() } else { format!("{n} developed photos") };
        let done = if f.cancelled { format!("Stopped. {photos} saved before that.") } else { format!("{photos} saved next to the RAW files.") };
        let mut problems: Vec<String> = f.errors.into_iter().chain(f.notes).collect();
        if problems.is_empty() { self.toast(done); return; }
        let more = problems.len().saturating_sub(8);
        problems.truncate(8);
        if more > 0 { problems.push(format!("and {more} more")); }
        self.ask = Some(Ask::Note { title: "Not everything worked".into(), text: format!("{done}\n\n{}", problems.join("\n")) });
    }

    /// Reveal in Cosmos Files when installed, else in Explorer.
    pub fn show_in_folder(&mut self, ids: &[u32]) {
        let Some(i) = ids.first() else { return };
        let p = self.items[*i as usize].e.path.clone();
        if self.sib.files && sys::launch_args("GalaxyFiles", "Cosmos Files", &["--select".into(), p.clone().into()]).is_ok() { return; }
        sys::show_in_explorer(&p);
    }

    /// Cosmos Mail with the files attached.
    pub fn email(&mut self, ids: &[u32]) {
        let mut args: Vec<std::ffi::OsString> = vec!["--compose".into()];
        for p in self.paths(ids) { args.push("--attach".into()); args.push(p.into()); }
        if let Err(e) = sys::launch_args("GalaxyMail", "Cosmos Mail", &args) { self.toast(e); }
    }

    /// Cosmos Select: search the web for what is in this photo.
    pub fn search_image(&mut self, id: u32) {
        let p = self.items[id as usize].e.path.clone();
        if let Err(e) = sys::launch_args("GalaxySelect", "Cosmos Select", &["--image".into(), p.into()]) { self.toast(e); }
    }

    pub fn copy(&mut self, ids: &[u32]) {
        if ids.is_empty() { return; }
        let n = ids.len();
        if sys::copy_files(self.hwnd, &self.paths(ids)) {
            self.toast(if n == 1 { "Copied. Paste it in Explorer, a chat or an e-mail.".to_string() } else { format!("{n} files copied.") });
        } else { self.toast("Couldn't use the clipboard."); }
    }

    /// Cosmos Share when installed (more reliable than Nearby sharing), else the Windows share sheet.
    pub fn share(&mut self, ids: &[u32]) {
        if ids.is_empty() { return; }
        let paths = self.paths(ids);
        if self.sib.share {
            let mut args: Vec<std::ffi::OsString> = vec!["--send".into()];
            args.extend(paths.iter().map(|p| p.clone().into_os_string()));
            match sys::launch_args("GalaxyShare", "Cosmos Share", &args) { Ok(()) => return, Err(e) => self.toast(e) }
        }
        if let Err(e) = sys::share(self.hwnd, &paths) {
            sys::copy_text(self.hwnd, &paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n"));
            self.toast(format!("The share window isn't available ({e}). The file path was copied instead."));
        }
    }

    // ------------------------------------------------------------ favourites and albums

    fn ids_of(&self, marks: &[Mark]) -> HashSet<u32> {
        marks.iter().filter_map(|m| self.by_path.get(&m.path).copied()).filter(|i| !self.items[*i as usize].gone).collect()
    }

    fn marks_of(&self, ids: &[u32]) -> Vec<Mark> {
        ids.iter().map(|i| &self.items[*i as usize].e).map(|e| Mark { path: e.path.clone(), size: e.size, mtime: e.mtime, deleted: false }).collect()
    }

    pub fn is_fav(&self, id: u32) -> bool { self.marks.is_fav(self.path_of(id)) }

    /// Keep favourites and albums in line with the catalog (renamed and moved photos, photos outside the scanned folders).
    fn sync_marks(&mut self) {
        self.marks.refresh();
        let found = std::mem::take(&mut *self.outside.lock().unwrap());
        let found: Vec<Entry> = found.into_iter().filter(|e| self.by_path.get(&e.path).is_none_or(|i| self.items[*i as usize].gone)).collect();
        if !found.is_empty() { self.upsert(found); self.view_dirty = false; }
        // half-way through a scan a moved photo can be gone already and not found again yet
        if !self.scanned || self.progress.active { return; }
        let (items, by_path) = (&self.items, &self.by_path);
        let live = |p: &Path| by_path.get(p).map(|i| &items[*i as usize]).filter(|i| !i.gone).map(|i| (i.e.size, i.e.mtime));
        let all = items.iter().filter(|i| !i.gone).map(|i| (i.e.path.as_path(), i.e.size, i.e.mtime));
        let drives = scan::drives();
        let lost = self.marks.sync(galaxy_window_state::write_atomic, live, all, |p| drives.iter().any(|d| p.starts_with(&d.0)), |p| !p.try_exists().is_ok_and(|x| !x));
        let mut lost = match lost { Ok(l) => l, Err(e) => { crate::log::line(&format!("collections.json: {e}")); return } };
        lost.retain(|p| !self.settings.exclude.iter().any(|x| scan::under(p, x)) && self.outside_tried.insert(p.clone()));
        if lost.is_empty() { return; }
        let (slot, wake) = (self.outside.clone(), self.wake.clone());
        let _ = std::thread::Builder::new().name("outside".into()).spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            let found: Vec<Entry> = lost.into_iter().filter_map(|p| {
                let (k, md) = (index::kind_of(&p)?, std::fs::metadata(&p).ok()?);
                let mut e = index::entry_from_fs(p, k, &md);
                if !e.cloud { scan::probe_entry(&mut e); }
                e.junk = Some("not in a folder that Gallery scans".into());
                Some(e)
            }).collect();
            if !found.is_empty() { *slot.lock().unwrap() = found; wake(); }
        });
    }

    /// Photos read by `sync_marks` are waiting.
    pub fn poll_outside(&mut self) { if !self.outside.lock().unwrap().is_empty() { self.view_dirty = true; } }

    /// After a change of the lists: show it, or say why it couldn't be saved.
    fn marks_done<T>(&mut self, r: Result<T, String>) -> Option<T> {
        self.view_dirty = true;
        r.map_err(|e| self.toast(format!("Couldn't save your favourites and albums: {e}"))).ok()
    }

    /// Photos that just left the list on screen must not stay selected: Delete would still reach them.
    fn left_view(&mut self, ids: &[u32]) { self.selected.retain(|i| !ids.contains(i)); }

    /// All of them favourites already: take them out; else add the missing ones.
    pub fn toggle_fav(&mut self, ids: &[u32]) {
        if ids.is_empty() { return; }
        let on = !ids.iter().all(|i| self.is_fav(*i));
        let r = self.marks.set_fav(galaxy_window_state::write_atomic, &self.marks_of(ids), on);
        if self.marks_done(r).is_none() { return; }
        if !on && self.source == Source::Favourites { self.left_view(ids); }
        let n = ids.len();
        self.toast(match (on, n) {
            (true, 1) => "Added to favourites.".to_string(),
            (true, _) => format!("{n} items are favourites now."),
            (false, 1) => "Removed from favourites.".to_string(),
            (false, _) => format!("{n} items removed from favourites."),
        });
    }

    pub fn add_to_album(&mut self, album: u64, ids: &[u32]) {
        let r = self.marks.add_to_album(galaxy_window_state::write_atomic, album, &self.marks_of(ids));
        let Some(n) = self.marks_done(r) else { return };
        let name = self.marks.album(album).map(|a| a.name.clone()).unwrap_or_default();
        self.toast(match n { 0 => format!("Already in “{name}”."), 1 => format!("Added to “{name}”."), n => format!("{n} items added to “{name}”.") });
    }

    /// Take them out of the album on screen; the files stay.
    pub fn remove_from_album(&mut self, ids: &[u32]) {
        let Source::Album(a) = self.source else { return };
        let r = self.marks.remove_from_album(galaxy_window_state::write_atomic, a, &self.marks_of(ids));
        if self.marks_done(r).is_none() { return; }
        self.left_view(ids);
        self.toast("Removed from the album. The files are still in their folders.");
    }

    /// Make an album (with `add` in it) or rename one.
    pub fn name_album(&mut self, id: Option<u64>, name: &str, add: &[u32]) {
        if let Some(id) = id {
            let r = self.marks.rename_album(galaxy_window_state::write_atomic, id, name);
            self.marks_done(r);
            return;
        }
        let r = self.marks.new_album(galaxy_window_state::write_atomic, name, &self.marks_of(add));
        let Some(id) = self.marks_done(r) else { return };
        if add.is_empty() { self.set_source(Source::Album(id)); } else { self.toast(format!("Added to the new album “{name}”.")); }
    }

    pub fn delete_album(&mut self, id: u64) {
        let r = self.marks.delete_album(galaxy_window_state::write_atomic, id);
        if self.marks_done(r).is_none() { return; }
        if self.home == Source::Album(id) { self.home = Source::All; }
        if self.source == Source::Album(id) { self.set_source(Source::All); }
        self.toast("Album deleted. The photos are still in their folders.");
    }

    pub fn ask_delete(&mut self, ids: Vec<u32>) { if !ids.is_empty() { self.confirm_delete = Some(ids); } }

    pub fn delete_now(&mut self, ids: &[u32]) {
        let paths = self.paths(ids);
        // release the file first (a playing video keeps it open)
        if let Some(p) = &mut self.player { if p.path.as_ref().is_some_and(|x| paths.contains(x)) { p.close(); } }
        let r = sys::recycle(self.hwnd, &paths);
        // also after an error or a cancel: what was deleted until then is gone
        let gone: Vec<PathBuf> = paths.into_iter().filter(|p| p.try_exists().is_ok_and(|x| !x)).collect();
        for p in &gone { let _ = self.scanner.tx.send(scan::Cmd::Forget(p.clone())); }
        let n = gone.len();
        self.remove(&gone);
        if n > 0 { if let Err(e) = self.marks.deleted(galaxy_window_state::write_atomic, &gone) { crate::log::line(&format!("collections.json: {e}")); } }
        if r.is_ok() { self.selected.retain(|i| !ids.contains(i)); }
        let items = &self.items;
        if let Some(v) = &mut self.viewer {
            v.list.retain(|i| !(ids.contains(i) && items[*i as usize].gone));
            if v.list.is_empty() { self.close_viewer(); } else { v.pos = v.pos.min(v.list.len() - 1); self.on_item_changed(); }
        }
        match r {
            Ok(()) if n == 1 => self.toast("Moved to the Recycle Bin."),
            Ok(()) if n > 0 => self.toast(format!("{n} files moved to the Recycle Bin.")),
            Ok(()) => {}
            Err(e) => self.toast(e),
        }
    }

    /// Rotate the photo on screen by quarter turns. JPEG/TIFF with an EXIF orientation tag are rotated
    /// losslessly in place (only the tag changes); other formats rotate on screen only.
    pub fn rotate(&mut self, quarter: i32) {
        let Some(v) = &mut self.viewer else { return };
        let id = v.current();
        let e = self.items[id as usize].e.clone();
        if e.kind == Kind::Video { return; }
        v.rot = (v.rot as i32 + quarter).rem_euclid(4) as u32;
        if e.kind == Kind::Raw { self.toast("RAW files are rotated on screen only (the original stays untouched)."); return; }
        let Some(ex) = crate::exif::read(&e.path) else { self.toast("This format can't store a rotation; it is rotated on screen only."); return };
        let Some((at, le)) = ex.orientation_at else { self.toast("This file has no orientation tag; it is rotated on screen only."); return };
        let (q, flip) = galaxy_picker::wic::orient_parts(ex.orientation as u32);
        if flip { self.toast("Mirrored photos are rotated on screen only."); return; }
        let nq = (q as i32 + quarter).rem_euclid(4);
        let val = [1u16, 6, 3, 8][nq as usize];
        match crate::exif::patch_orientation(&e.path, at, le, val) {
            Ok(()) => {
                // the file is now upright with the new tag: reload it and reset the on-screen turn
                if let Some(v) = &mut self.viewer { v.rot = 0; }
                self.drop_photo(id);
                if let Ok(md) = crate::exif::newer_than(&e.path, e.mtime) {
                    let mut ne = index::entry_from_fs(e.path.clone(), e.kind, &md);
                    ne.taken = e.taken; ne.camera = e.camera.clone(); ne.probed = e.probed; ne.junk = e.junk.clone();
                    (ne.width, ne.height) = if quarter % 2 != 0 { (e.height, e.width) } else { (e.width, e.height) };
                    let _ = self.scanner.tx.send(scan::Cmd::Update(ne.clone()));
                    self.upsert(vec![ne]);
                }
            }
            Err(err) => self.toast(format!("Couldn't save the rotation: {err}")),
        }
    }

    pub fn add_folder(&mut self, dir: PathBuf) {
        if !self.settings.folders.contains(&dir) { self.settings.folders.push(dir.clone()); }
        self.settings.exclude.retain(|x| !scan::under(x, &dir));
        self.save_settings();
        self.push_rules();
        let _ = self.scanner.tx.send(scan::Cmd::Rescan { roots: Some(vec![dir.clone()]), urgent: true });
        self.set_source(Source::Folder(dir));
        self.view_dirty = true;
    }

    pub fn exclude_folder(&mut self, dir: PathBuf) {
        self.settings.folders.retain(|x| !scan::under(x, &dir));
        if !self.settings.exclude.contains(&dir) { self.settings.exclude.push(dir.clone()); }
        self.save_settings();
        self.push_rules();
        // hide right away; the scanner removes them from the index on its next pass
        let gone: Vec<PathBuf> = self.items.iter().filter(|i| !i.gone && scan::under(&i.e.path, &dir)).map(|i| i.e.path.clone()).collect();
        self.remove(&gone);
        self.toast(format!("{} won't be scanned any more. Undo in Settings → Folders.", dir.display()));
    }

    pub fn path_of(&self, id: u32) -> &Path { &self.items[id as usize].e.path }
}

/// Steps from `pos` to the next (or previous) video, around the end if needed. None: there is no other.
fn next_video(videos: &[bool], pos: usize, forward: bool) -> Option<i32> {
    let n = videos.len();
    (1..n).find(|d| videos[(pos + if forward { *d } else { n - d }) % n]).map(|d| if forward { d as i32 } else { -(d as i32) })
}

/// RAW files with a picture of the same name in the same folder, and those pictures.
fn raw_beside<'a>(items: impl Iterator<Item = (u32, &'a str, Kind)>) -> (std::collections::HashSet<u32>, std::collections::HashSet<u32>) {
    let mut shots: HashMap<&str, (Vec<u32>, Vec<u32>)> = HashMap::new();
    for (id, path, kind) in items {
        let shot = path.rsplit_once('.').map_or(path, |x| x.0);
        match kind { Kind::Raw => shots.entry(shot).or_default().0.push(id), Kind::Image => shots.entry(shot).or_default().1.push(id), Kind::Video => {} }
    }
    let (mut raw, mut with) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    for (r, p) in shots.into_values().filter(|(r, p)| !r.is_empty() && !p.is_empty()) { raw.extend(r); with.extend(p); }
    (raw, with)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raw_file_goes_with_the_jpeg_of_its_shot() {
        let l = [(0, r"c:\a\sam_1.srw", Kind::Raw), (1, r"c:\a\sam_1.jpg", Kind::Image), (2, r"c:\b\sam_1.srw", Kind::Raw), (3, r"c:\a\sam_1.mp4", Kind::Video),
            (4, r"c:\a\sam_2.srw", Kind::Raw), (5, r"c:\a\sam_2.mp4", Kind::Video), (6, r"c:\a\sam_1-edit.jpg", Kind::Image)];
        let (raw, with) = raw_beside(l.into_iter());
        assert_eq!((raw, with), ([0].into(), [1].into()));
    }

    #[test]
    fn next_and_previous_skip_photos() {
        let v = [true, false, false, true, false];
        assert_eq!(next_video(&v, 0, true), Some(3));
        assert_eq!(next_video(&v, 0, false), Some(-2));
        assert_eq!(next_video(&v, 3, true), Some(2));
        assert_eq!(next_video(&[false, true, false], 1, true), None);
        assert_eq!(next_video(&[true], 0, false), None);
    }
}
