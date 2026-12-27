//! Application state: tabs, panes (one or two per tab), file actions, undo/redo and background
//! results. The UI (ui/*) draws from here and calls the actions; nothing in here blocks on IO.

use crate::ui::flyout::{self, Flyout};
pub use crate::shell::dnd::How;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use crate::fs::{archive, batch};
use crate::fs::rar::Fail;
use crate::fs::scan::Kind as Scan;
use crate::fs::search::{Matcher, Search};
use crate::fs::size::Sizer;
use crate::fs::{self, Entry, Kind, Lister};
use crate::icons::Icons;
use crate::keymap::Keymap;
use crate::preview::{Content, Previewer};
use crate::settings::{GroupBy, Settings, SortBy, ViewMode};
use crate::shell::{self, ops};
use crate::thumbs::Thumbs;

// ---------------------------------------------------------------- locations and panes

#[derive(Clone, Debug, PartialEq)]
pub enum Loc { Home, Folder(PathBuf), Recycle }

impl Loc {
    pub fn path(&self) -> Option<&Path> { if let Loc::Folder(p) = self { Some(p) } else { None } }
    pub fn title(&self) -> String {
        match self {
            Loc::Home => "Home".into(),
            Loc::Recycle => "Recycle Bin".into(),
            Loc::Folder(p) => folder_title(p),
        }
    }
}

pub fn folder_title(p: &Path) -> String {
    match p.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => {
            let s = p.display().to_string();
            let letter = s.chars().next().unwrap_or('C');
            if s.len() <= 3 { format!("{} ({letter}:)", if crate::fs::drives::drive_type(p) == crate::fs::drives::DriveKind::Removable { "SD card" } else { "Local Disk" }) } else { s }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State { Loading, Ready, Error(String), NotResponding }

/// `fresh`: the box was just opened; `focus`: give it the keyboard again (its name wasn't accepted).
pub struct Rename { pub idx: u32, pub text: String, pub fresh: bool, pub focus: bool, pub error: Option<String> }

/// The box that renames several items at once.
pub struct BatchBox {
    pub items: Vec<batch::Item>,
    /// Lower-case names in the folder (unknown for search results: they come from many).
    there: HashSet<String>,
    /// Find and replace instead of a name and a number.
    pub replace: bool,
    pub name: String,
    pub first: String,
    pub find: String,
    pub with: String,
    pub case: bool,
    /// The new names, for this rule.
    pub rows: Vec<batch::Row>,
    made_for: Option<batch::Rule>,
    pub focus: bool,
}

impl BatchBox {
    /// Work out the new names if anything was typed. Returns (items that change, items with a problem).
    pub fn update(&mut self) -> (usize, usize) {
        let rule = if self.replace { batch::Rule::Replace { find: self.find.clone(), with: self.with.clone(), case: self.case } }
            else { batch::Rule::Number { name: self.name.clone(), first: self.first.clone() } };
        if self.made_for.as_ref() != Some(&rule) { self.rows = batch::plan(&self.items, &rule, &self.there); self.made_for = Some(rule); }
        if !self.ready() { return (0, 0); }
        (self.items.iter().zip(&self.rows).filter(|(i, r)| i.name != r.new).count(), self.rows.iter().filter(|r| r.problem.is_some()).count())
    }

    /// Is there anything typed to go by?
    pub fn ready(&self) -> bool { if self.replace { !self.find.is_empty() } else { !self.name.trim().is_empty() } }
}

/// Recursive search state of a pane (its results replace the folder listing while it is on).
pub struct SearchView {
    pub job: Search,
    pub dirs: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    /// Which copies belong together, for each entry (0: none).
    pub groups: Vec<u32>,
    /// Shown in the order they were found: copies side by side, the biggest first. Until a column is clicked.
    pub as_found: bool,
    /// Searched hidden files too (a refresh runs the same search again).
    hidden: bool,
    /// Cosmos Index content matches still on their way (photos by content, PDF text…).
    pub index: Option<std::sync::mpsc::Receiver<(Vec<PathBuf>, Vec<Entry>)>>,
}

pub struct Pane {
    pub loc: Loc,
    pub back: Vec<Loc>,
    pub fwd: Vec<Loc>,
    pub dirs: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    /// Selection, parallel to `entries`.
    pub sel: Vec<bool>,
    /// Visible entries (filtered + sorted), indices into `entries`.
    pub view: Vec<u32>,
    pub view_dirty: bool,
    pub view_ver: u64,
    built: Instant,
    pub state: State,
    lister: Option<Lister>,
    /// When the lister last said something.
    heard: Instant,
    /// Re-listing in place (refresh): keep the old entries on screen until it is done.
    refreshing: Option<Vec<Entry>>,
    generation: u64,
    pub list_ms: Option<u32>,
    pub filter: String,
    pub search: Option<SearchView>,
    pub cursor: Option<usize>,
    pub anchor: Option<usize>,
    pub rename: Option<Rename>,
    pub scroll_to: Option<usize>,
    pub scroll_top: bool,
    /// Lower-case names to select (and maybe rename) once they show up in a listing.
    pub pending_select: Vec<String>,
    pub pending_rename: bool,
    pub mode: ViewMode,
    /// Folder `mode` was chosen for (remembered per folder, else picked from what the folder holds).
    pub mode_for: Option<PathBuf>,
    pub sort: SortBy,
    pub desc: bool,
    pub group: GroupBy,
    /// Last layout (rows) built by the UI for this pane.
    pub layout: crate::ui::view::Layout,
    pub type_ahead: (String, Instant),
    /// Entry (lower-case name) the cursor was on before a refresh.
    cursor_key: Option<String>,
    /// The archive this pane looks into. Until the lister has asked the drive it is a guess
    /// from the names.
    pub archive: Option<PathBuf>,
    /// The archive wants a password before it shows its names: not asked yet, `true` = the last one was wrong.
    ask: Option<bool>,
    pub locked: bool,
    /// In a background tab, where the folder isn't watched: re-listed when the tab comes back.
    asleep: bool,
    /// Something changed while the folder was being listed: list it once more afterwards.
    again: bool,
    /// Column widths of the Details view, made to fit the space there is (0: hidden).
    pub cols: [f32; 4],
    /// The selection box being drawn with the mouse.
    pub band: Option<crate::ui::band::Band>,
}

impl Pane {
    pub fn new(loc: Loc, s: &Settings) -> Pane {
        let mut p = Pane {
            loc: Loc::Home, back: Vec::new(), fwd: Vec::new(), dirs: Vec::new(), entries: Vec::new(), sel: Vec::new(), view: Vec::new(),
            view_dirty: false, view_ver: 0, built: Instant::now(), state: State::Ready, lister: None, heard: Instant::now(), refreshing: None, generation: 0, list_ms: None,
            filter: String::new(), search: None, cursor: None, anchor: None, rename: None, scroll_to: None, scroll_top: false,
            pending_select: Vec::new(), pending_rename: false, mode: s.view, mode_for: None, sort: s.sort, desc: s.sort_desc, group: s.group,
            layout: Default::default(), type_ahead: (String::new(), Instant::now()), cursor_key: None, asleep: false,
            archive: None, ask: None, locked: false, again: false, cols: s.columns, band: None,
        };
        p.load(loc);
        p
    }

    /// Show a location (no history change).
    fn load(&mut self, loc: Loc) {
        self.loc = loc;
        self.archive = self.loc.path().and_then(archive::guess);
        (self.ask, self.locked) = (None, false);
        self.entries.clear();
        self.sel.clear();
        self.view.clear();
        self.dirs.clear();
        self.search = None;
        self.filter.clear();
        self.cursor = None;
        self.anchor = None;
        self.rename = None;
        self.band = None;
        self.refreshing = None;
        self.again = false;
        self.scroll_top = true;
        self.list_ms = None;
        self.generation = next_gen();
        self.view_dirty = true;
        match &self.loc {
            Loc::Folder(p) => {
                self.dirs.push(p.clone());
                self.state = State::Loading;
                self.heard = Instant::now();
                self.lister = Some(Lister::start(p.clone(), self.generation));
            }
            Loc::Recycle => {
                self.state = State::Loading;
                self.lister = None;
                let generation = self.generation;
                let slot = RECYCLE.clone();
                let _ = std::thread::Builder::new().name("recycle".into()).spawn(move || {
                    let items = shell::recycle::list();
                    let (dirs, entries) = shell::recycle::entries(&items);
                    slot.lock().unwrap().push((generation, dirs, entries));
                    crate::wake();
                });
            }
            Loc::Home => { self.state = State::Ready; self.lister = None; }
        }
    }

    pub fn navigate(&mut self, loc: Loc) {
        if loc == self.loc { self.refresh(); return; }
        let old = std::mem::replace(&mut self.loc, Loc::Home);
        self.back.push(old);
        if self.back.len() > 64 { self.back.remove(0); }
        self.fwd.clear();
        self.load(loc);
    }

    pub fn go_back(&mut self) {
        if let Some(l) = self.back.pop() {
            let cur = std::mem::replace(&mut self.loc, Loc::Home);
            // coming back to the parent: select the folder we came from (like Explorer)
            if let (Loc::Folder(c), Loc::Folder(p)) = (&cur, &l) { if archive::origin(c).as_ref().unwrap_or(c).parent() == Some(p.as_path()) { self.pending_select = vec![name_key(c)]; } }
            self.fwd.push(cur);
            self.load(l);
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(l) = self.fwd.pop() {
            let cur = std::mem::replace(&mut self.loc, Loc::Home);
            self.back.push(cur);
            self.load(l);
        }
    }

    /// `n` steps back or forward at once (a row in the history).
    pub fn jump(&mut self, back: bool, n: usize) {
        for _ in 1..n {
            let (from, to) = if back { (&mut self.back, &mut self.fwd) } else { (&mut self.fwd, &mut self.back) };
            if from.len() < 2 { break; }
            if let Some(l) = from.pop() { to.push(std::mem::replace(&mut self.loc, l)); }
        }
        if back { self.go_back(); } else { self.go_forward(); }
    }

    pub fn go_up(&mut self) {
        if let Loc::Folder(p) = &self.loc {
            // an archive inside an archive: up leads to the one it came from
            let child = archive::origin(p).unwrap_or_else(|| p.clone());
            match child.parent() {
                Some(parent) => { let parent = parent.to_path_buf(); self.navigate(Loc::Folder(parent)); self.pending_select = vec![name_key(&child)]; }
                None => self.navigate(Loc::Home),
            }
        }
    }

    /// Re-list the current folder, keeping what's on screen until the new listing is complete.
    /// While a search is on screen, the search runs again instead.
    pub fn refresh(&mut self) {
        if let Some((q, kind, hidden)) = self.search.as_ref().map(|s| (s.job.query.clone(), s.job.kind, s.hidden)) {
            if kind == Scan::Name { self.start_search(&q, hidden); } else { self.start_scan(kind, hidden); }
            return;
        }
        self.relist();
    }

    fn relist(&mut self) {
        match &self.loc {
            Loc::Folder(p) => {
                // One at a time: starting over at every change would never get to the end in a slow
                // folder where something changes all the time. (A drive that doesn't answer: try anew.)
                if self.lister.is_some() && self.heard.elapsed() < HUNG { self.again = true; return; }
                self.again = false;
                self.heard = Instant::now();
                self.generation = next_gen();
                self.refreshing = Some(Vec::with_capacity(self.entries.len()));
                self.lister = Some(Lister::start(p.clone(), self.generation));
            }
            Loc::Recycle => { let l = self.loc.clone(); let keep = self.selected_names(); self.load(l); self.pending_select = keep; }
            Loc::Home => {}
        }
    }

    pub fn selected_names(&self) -> Vec<String> {
        self.sel.iter().enumerate().filter(|(_, s)| **s).map(|(i, _)| self.entries[i].id().to_string()).collect()
    }

    /// Path of an entry (search results and the Recycle Bin have their own folders).
    pub fn path_of(&self, i: u32) -> PathBuf {
        let (dirs, e) = self.table(i);
        dirs.get(e.dir as usize).map(|d| d.join(e.real_name())).unwrap_or_default()
    }

    /// (directory table, entry) for index `i` of whatever the pane currently shows.
    pub fn table(&self, i: u32) -> (&[PathBuf], &Entry) {
        match &self.search { Some(s) => (&s.dirs, &s.entries[i as usize]), None => (&self.dirs, &self.entries[i as usize]) }
    }

    pub fn shown(&self) -> &[Entry] { match &self.search { Some(s) => &s.entries, None => &self.entries } }

    pub fn selected(&self) -> Vec<u32> { self.sel.iter().enumerate().filter(|(_, s)| **s).map(|(i, _)| i as u32).collect() }
    pub fn selected_paths(&self) -> Vec<PathBuf> { self.selected().into_iter().map(|i| self.path_of(i)).collect() }
    pub fn sel_count(&self) -> usize { self.sel.iter().filter(|s| **s).count() }

    pub fn clear_sel(&mut self) { for s in &mut self.sel { *s = false; } }

    pub fn select_only(&mut self, pos: usize) {
        self.clear_sel();
        if let Some(&i) = self.view.get(pos) { self.sel[i as usize] = true; }
        self.cursor = Some(pos);
        self.anchor = Some(pos);
    }

    /// Folder shown (where new things go), None for Home / Recycle Bin / search / inside an archive.
    pub fn folder(&self) -> Option<&Path> { if self.search.is_some() || self.archive.is_some() { None } else { self.loc.path() } }

    /// Pull streamed results; returns true if anything changed.
    fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(l) = &self.lister {
            let msgs = l.poll();
            let started = l.started;
            if !msgs.is_empty() { self.heard = Instant::now(); }
            for m in msgs {
                match m {
                    fs::Msg::Batch(g, b) if g == self.generation => {
                        match &mut self.refreshing { Some(r) => r.extend(b), None => { self.entries.extend(b); self.view_dirty = true; } }
                        changed = true;
                    }
                    fs::Msg::Archive(g, a) if g == self.generation => { self.archive = a; self.locked = false; }
                    fs::Msg::Locked(g, wrong) if g == self.generation => { self.ask = Some(wrong); self.locked = true; }
                    fs::Msg::Done(g, r) if g == self.generation => {
                        self.lister = None;
                        match r {
                            Ok(ms) => {
                                self.list_ms = Some(ms);
                                if let Some(new) = self.refreshing.take() {
                                    // a search is on screen: selection, cursor and rename belong to its results
                                    if self.search.is_some() { self.entries = new; } else { self.swap_entries(new); }
                                }
                                self.state = State::Ready;
                            }
                            Err(e) => { self.refreshing = None; self.state = State::Error(e); }
                        }
                        self.view_dirty = true;
                        changed = true;
                        if std::mem::take(&mut self.again) { self.relist(); }
                    }
                    _ => {}
                }
            }
            // a share or drive that doesn't answer: say so instead of spinning forever (the lister
            // keeps going; if it ever finishes the folder appears)
            if self.lister.is_some() && self.state == State::Loading && self.entries.is_empty() && started.elapsed() > HUNG {
                self.state = State::NotResponding;
                changed = true;
            }
        }
        if matches!(self.loc, Loc::Recycle) && self.state == State::Loading {
            let mut g = RECYCLE.lock().unwrap();
            if let Some(i) = g.iter().position(|x| x.0 == self.generation) {
                let (_, d, e) = g.remove(i);
                self.dirs = d;
                self.entries = e;
                self.sel = vec![false; self.entries.len()];
                self.state = State::Ready;
                self.view_dirty = true;
                changed = true;
            }
        }
        if self.sel.len() < self.shown().len() { self.sel.resize(self.shown().len(), false); }
        if let Some(s) = &mut self.search {
            for b in s.job.poll() {
                s.dirs.extend(b.dirs);
                s.groups.extend(std::iter::repeat_n(b.group, b.entries.len()));
                s.entries.extend(b.entries);
                self.view_dirty = true;
                changed = true;
            }
            // content matches from Cosmos Index: add the ones the name search didn't find
            if let Some(Ok((dirs, mut hits))) = s.index.as_ref().map(|rx| rx.try_recv()) {
                s.index = None;
                let have: std::collections::HashSet<String> = s.entries.iter().map(|e| s.dirs[e.dir as usize].join(&*e.name).to_string_lossy().to_lowercase()).collect();
                let base = s.dirs.len() as u32;
                hits.retain(|e| !have.contains(&dirs[e.dir as usize].join(&*e.name).to_string_lossy().to_lowercase()));
                for e in &mut hits { e.dir += base; }
                s.dirs.extend(dirs);
                s.groups.extend(std::iter::repeat_n(0, hits.len()));
                s.entries.extend(hits);
                self.view_dirty = true;
                changed = true;
            } else if s.index.as_ref().is_some_and(|rx| matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected))) {
                s.index = None;
            }
            if self.sel.len() < s.entries.len() { self.sel.resize(s.entries.len(), false); }
        }
        changed
    }

    /// View for the folder on screen: the one the user picked there before; otherwise Icons for
    /// folders that are mostly photos and videos and the default view (Details) for the rest. Decided
    /// once the listing is done (or 300 items in), until then the default view is shown.
    fn choose_view(&mut self, s: &Settings) {
        let Loc::Folder(dir) = &self.loc else { return };
        if self.mode_for.as_deref() == Some(dir.as_path()) || self.search.is_some() { return; }
        if let Some(&m) = s.folder_views.get(&crate::settings::view_key(dir)) {
            self.mode = m;
            self.mode_for = Some(dir.clone());
            return;
        }
        let decided = self.state != State::Loading || self.entries.len() >= 300;
        if !decided { self.mode = s.view; return; }
        let (mut files, mut media) = (0usize, 0usize);
        for e in self.entries.iter().filter(|e| !e.is_dir() && !e.is_hidden()) {
            files += 1;
            if matches!(fs::kind_of(e), Kind::Image | Kind::Raw | Kind::Video) { media += 1; }
        }
        self.mode = if files >= 3 && media * 10 >= files * 6 { ViewMode::Icons } else { s.view };
        self.mode_for = Some(dir.clone());
    }

    /// Replace the listing with a fresh one. Indices change with every file added or removed, so
    /// the selection, the cursor and an open rename box are carried over by name.
    fn swap_entries(&mut self, new: Vec<Entry>) {
        let keep: HashSet<String> = self.selected_names().into_iter().collect();
        self.cursor_key = self.cursor.and_then(|c| self.view.get(c)).map(|&i| self.entries[i as usize].id().to_string());
        self.cursor = None;
        self.anchor = None;
        let renaming = self.rename.as_ref().map(|r| self.entries[r.idx as usize].key.clone());
        self.entries = new;
        self.sel = self.entries.iter().map(|e| keep.contains(&*e.key)).collect();
        if let Some(k) = renaming {
            // the file is gone: nothing left to rename
            match self.entries.iter().position(|e| e.key == k) {
                Some(i) => if let Some(r) = &mut self.rename { r.idx = i as u32; },
                None => self.rename = None,
            }
        }
        self.view_dirty = true;
    }

    /// Keep search results true after one of our own operations: drop what was deleted or moved
    /// away (and anything inside it), show renamed items under their new name.
    fn update_search(&mut self, deleted: &[PathBuf], moved: &[(PathBuf, PathBuf)]) {
        if self.search.is_none() || (deleted.is_empty() && moved.is_empty()) { return; }
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let gone: HashSet<String> = deleted.iter().map(|p| lower(p)).chain(moved.iter().map(|m| lower(&m.0))).collect();
        let renamed: HashMap<String, &PathBuf> = moved.iter().filter(|(a, b)| a.parent() == b.parent()).map(|(a, b)| (lower(a), b)).collect();
        let cursor = self.cursor.and_then(|c| self.view.get(c)).copied();
        let Some(s) = &mut self.search else { return };
        let (mut entries, mut sel, mut cursor_key) = (Vec::with_capacity(s.entries.len()), Vec::with_capacity(s.entries.len()), None);
        let mut new_idx: Vec<Option<u32>> = Vec::with_capacity(s.entries.len());
        let mut groups = Vec::with_capacity(s.groups.len());
        for (i, mut e) in std::mem::take(&mut s.entries).into_iter().enumerate() {
            let path = s.dirs[e.dir as usize].join(e.real_name());
            if let Some(n) = renamed.get(&lower(&path)).and_then(|p| p.file_name()) {
                let n = n.to_string_lossy().into_owned();
                e.key = n.to_lowercase().into_boxed_str();
                e.name = n.clone().into_boxed_str();
                if let Some(x) = &mut e.extra { x.real = n; }
            } else if path.ancestors().any(|a| gone.contains(&lower(a))) {
                new_idx.push(None);
                continue;
            }
            new_idx.push(Some(entries.len() as u32));
            if cursor == Some(i as u32) { cursor_key = Some(e.id().to_string()); }
            sel.push(self.sel.get(i).copied().unwrap_or(false));
            groups.push(s.groups.get(i).copied().unwrap_or(0));
            entries.push(e);
        }
        s.entries = entries;
        s.groups = groups;
        self.sel = sel;
        self.cursor = None;
        self.anchor = None;
        self.cursor_key = cursor_key;
        self.rename = self.rename.take().and_then(|r| new_idx.get(r.idx as usize).copied().flatten().map(|idx| Rename { idx, ..r }));
        // the old view's indices are no longer valid
        self.view.clear();
        self.view_dirty = true;
    }
}

/// A folder that takes longer than this doesn't answer.
const HUNG: Duration = Duration::from_secs(8);

static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
fn next_gen() -> u64 { GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }

static RECYCLE: std::sync::LazyLock<Arc<Mutex<Vec<(u64, Vec<PathBuf>, Vec<Entry>)>>>> = std::sync::LazyLock::new(|| Arc::new(Mutex::new(Vec::new())));

pub fn name_key(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default() }

// ---------------------------------------------------------------- view (filter + sort)

impl Pane {
    /// Rebuild the visible list. While a big folder is still streaming in, at most every 120 ms.
    pub fn rebuild_view_if_needed(&mut self, s: &Settings) -> bool {
        if !self.view_dirty { return false; }
        let streaming = self.lister.is_some() && self.refreshing.is_none() || self.search.as_ref().is_some_and(|x| !x.job.finished());
        if streaming && !self.view.is_empty() && self.built.elapsed() < Duration::from_millis(120) { return false; }
        self.rebuild_view(s);
        true
    }

    pub fn rebuild_view(&mut self, s: &Settings) {
        // positions in the old view mean nothing in the new one: carry the places over by name
        let id_at = |pos: Option<usize>| pos.and_then(|c| self.view.get(c)).map(|&i| self.shown()[i as usize].id().to_string());
        let keep_anchor = id_at(self.anchor);
        let keep_cursor = id_at(self.cursor);
        let keep_cursor = self.cursor_key.take().or(keep_cursor);
        let m = Matcher::new(if self.search.is_some() { "" } else { &self.filter });
        let entries = self.shown();
        let hidden = s.show_hidden;
        let mut v: Vec<u32> = (0..entries.len() as u32)
            .filter(|&i| { let e = &entries[i as usize]; (hidden || !e.is_hidden() || matches!(self.loc, Loc::Recycle)) && (m.is_empty() || m.matches(&e.key)) })
            .collect();
        let (sort, desc, group) = (self.sort, self.desc, self.group);
        let ord = |a: &Entry, b: &Entry| -> std::cmp::Ordering {
            use std::cmp::Ordering::*;
            let o = match sort {
                SortBy::Name => fs::natural(&a.key, &b.key),
                SortBy::Date => a.mtime.cmp(&b.mtime).then_with(|| fs::natural(&a.key, &b.key)),
                SortBy::Type => a.ext().cmp(b.ext()).then_with(|| fs::natural(&a.key, &b.key)),
                SortBy::Size => a.size.cmp(&b.size).then_with(|| fs::natural(&a.key, &b.key)),
            };
            if desc { o.reverse() } else { o }.then(Equal)
        };
        let group_key = |e: &Entry| -> u8 {
            match group {
                GroupBy::None => 0,
                GroupBy::Date => fs::date_group(e.mtime).0,
                GroupBy::Type => if e.is_dir() { 0 } else { 1 },
            }
        };
        let as_found = self.search.as_ref().is_some_and(|s| s.as_found);
        if !as_found { v.sort_unstable_by(|&a, &b| {
            let (a, b) = (&entries[a as usize], &entries[b as usize]);
            group_key(a).cmp(&group_key(b))
                .then_with(|| if group == GroupBy::Type { a.ext().cmp(b.ext()) } else { std::cmp::Ordering::Equal })
                // folders first, like Explorer
                .then_with(|| b.is_dir().cmp(&a.is_dir()))
                .then_with(|| ord(a, b))
        }); }
        let find = |k: Option<String>| k.and_then(|k| v.iter().position(|&i| entries[i as usize].id() == k));
        (self.cursor, self.anchor) = (find(keep_cursor), find(keep_anchor));
        // what isn't on screen isn't selected: Delete must never reach a file nobody sees
        let mut sel = vec![false; self.sel.len()];
        for &i in &v { if let Some(s) = self.sel.get(i as usize) { sel[i as usize] = *s; } }
        sel.resize(sel.len().max(self.shown().len()), false);
        self.sel = sel;
        self.view = v;
        self.view_dirty = false;
        self.view_ver += 1;
        self.built = Instant::now();
        // names waiting to be selected (new folder, item we came back from, pasted files…)
        if !self.pending_select.is_empty() {
            let want: HashSet<String> = std::mem::take(&mut self.pending_select).into_iter().collect();
            let mut first = None;
            let mut found = Vec::new();
            for (pos, &i) in self.view.iter().enumerate() {
                let e = &self.shown()[i as usize];
                if want.contains(e.id()) || want.contains(&*e.key) && !matches!(self.loc, Loc::Recycle) { found.push(i); first = first.or(Some(pos)); }
            }
            if first.is_some() {
                self.clear_sel();
                for i in &found { self.sel[*i as usize] = true; }
                self.cursor = first;
                self.anchor = first;
                self.scroll_to = first;
                if std::mem::take(&mut self.pending_rename) && found.len() == 1 {
                    let name = self.shown()[found[0] as usize].name.to_string();
                    self.rename = Some(Rename { idx: found[0], text: name, fresh: true, focus: false, error: None });
                }
            } else if self.lister.is_some() || self.refreshing.is_some() {
                self.pending_select = want.into_iter().collect(); // not listed yet: try again on the next batch
            } else {
                self.pending_rename = false;
            }
        }
    }

    pub fn start_search(&mut self, query: &str, hidden: bool) {
        let Loc::Folder(root) = &self.loc else { return };
        let index = (self.archive.is_none() && crate::index::installed()).then(|| crate::index::search(query.to_string(), root.clone()));
        self.search = Some(SearchView { job: Search::start(root.clone(), query, hidden), dirs: Vec::new(), entries: Vec::new(), groups: Vec::new(), as_found: false, hidden, index });
        self.reset_view();
    }

    /// Look for copies or for the biggest files in this folder and below.
    pub fn start_scan(&mut self, kind: Scan, hidden: bool) {
        let Loc::Folder(root) = &self.loc else { return };
        self.search = Some(SearchView { job: Search::scan(root.clone(), kind, hidden), dirs: Vec::new(), entries: Vec::new(), groups: Vec::new(), as_found: true, hidden, index: None });
        self.mode = ViewMode::Details; // folder and size matter here
        self.mode_for = None;
        self.reset_view();
    }

    /// The copies that could go: all but the first of each group, as far as they are on screen.
    fn extra_copies(&self) -> Vec<u32> {
        let Some(s) = &self.search else { return Vec::new() };
        let mut order: Vec<u32> = self.view.clone();
        order.sort_unstable(); // the one to keep was found first, whatever the list is sorted by
        let mut kept = HashSet::new();
        order.retain(|&i| { let g = s.groups.get(i as usize).copied().unwrap_or(0); g != 0 && !kept.insert(g) });
        order
    }

    /// (number, bytes) of the copies that could go.
    pub fn extra_size(&self) -> (usize, u64) {
        let v = self.extra_copies();
        (v.len(), v.iter().map(|&i| self.shown()[i as usize].size).sum())
    }

    pub fn select_extra(&mut self) {
        let v = self.extra_copies();
        self.clear_sel();
        for i in v { self.sel[i as usize] = true; }
    }

    pub fn stop_search(&mut self) {
        if self.search.take().is_some() {
            self.reset_view();
            self.sel = vec![false; self.entries.len()];
            // changes on disk weren't followed while the results were on screen
            self.relist();
        }
    }

    /// `shown()` now is a different list: forget everything that holds indices into the old one
    /// (this can happen in the middle of a frame, before the files are drawn).
    fn reset_view(&mut self) {
        self.view.clear();
        self.sel.clear();
        self.cursor = None;
        self.anchor = None;
        self.rename = None;
        self.band = None;
        self.view_dirty = true;
        self.scroll_top = true;
    }

    /// How long the current listing has been running (ms), 0 when idle.
    pub fn loading_ms(&self) -> u128 { self.lister.as_ref().map(|l| l.started.elapsed().as_millis()).unwrap_or(0) }

    pub fn busy(&self) -> bool {
        self.lister.is_some() || self.search.as_ref().is_some_and(|s| !s.job.finished() || s.index.is_some()) || (matches!(self.loc, Loc::Recycle) && self.state == State::Loading)
    }

    /// Move the keyboard cursor; `extend` = Shift (range from the anchor), `keep` = Ctrl (move only).
    pub fn move_cursor(&mut self, to: usize, extend: bool, keep: bool) {
        if self.view.is_empty() { return; }
        let to = to.min(self.view.len() - 1);
        if extend {
            let a = self.anchor.or(self.cursor).unwrap_or(0).min(self.view.len() - 1);
            self.anchor = Some(a);
            self.clear_sel();
            for p in a.min(to)..=a.max(to) { let i = self.view[p] as usize; self.sel[i] = true; }
        } else if !keep {
            self.clear_sel();
            self.sel[self.view[to] as usize] = true;
            self.anchor = Some(to);
        }
        self.cursor = Some(to);
        self.scroll_to = Some(to);
    }
}

// ---------------------------------------------------------------- undo records

/// What our own Undo/Redo can revert (Windows' undo record is added too, for Explorer).
#[derive(Clone, Debug)]
pub enum UndoRec {
    Rename { from: PathBuf, to: PathBuf },
    RenameAll { pairs: Vec<(PathBuf, PathBuf)> },
    Move { pairs: Vec<(PathBuf, PathBuf)> },
    Copy { pairs: Vec<(PathBuf, PathBuf)> },
    NewFolder { path: PathBuf },
    Shortcuts { src: Vec<PathBuf>, dst: PathBuf, made: Vec<PathBuf> },
    /// Sent to the Recycle Bin at `since` (FILETIME); undo restores the newest matching items.
    Recycle { originals: Vec<PathBuf>, since: u64 },
}

impl UndoRec {
    pub fn label(&self) -> String {
        match self {
            UndoRec::Rename { to, .. } => format!("rename of {}", to.file_name().unwrap_or_default().to_string_lossy()),
            UndoRec::RenameAll { pairs } => format!("rename of {} items", pairs.len()),
            UndoRec::Move { pairs } => format!("move of {} item{}", pairs.len(), if pairs.len() == 1 { "" } else { "s" }),
            UndoRec::Copy { pairs } => format!("copy of {} item{}", pairs.len(), if pairs.len() == 1 { "" } else { "s" }),
            UndoRec::NewFolder { .. } => "new folder".into(),
            UndoRec::Shortcuts { made, .. } => if made.len() == 1 { "new shortcut".into() } else { format!("{} new shortcuts", made.len()) },
            UndoRec::Recycle { originals, .. } => format!("delete of {} item{}", originals.len(), if originals.len() == 1 { "" } else { "s" }),
        }
    }
}

const ONE_JOB: &str = "Wait until the current archive is finished.";

fn file_name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }

fn said(s: String) -> (String, Vec<PathBuf>) { (s, Vec::new()) }

/// Paths that lead into `archive` → the part inside it.
fn inner_paths(archive: &Path, paths: &[PathBuf]) -> Vec<PathBuf> { paths.iter().filter_map(|p| p.strip_prefix(archive).ok()).map(Path::to_path_buf).collect() }

/// "photo.jpg" or "3 items".
fn names(paths: &[PathBuf]) -> String { if let [p] = paths { file_name(p) } else { format!("{} items", paths.len()) } }

impl ZipJob { /// Long enough to show its progress.
    pub fn slow(&self) -> bool { self.started.elapsed() > Duration::from_millis(350) } }

fn prefix(what: &str, e: Fail) -> Fail { match e { Fail::Text(t) => Fail::Text(format!("{what}: {t}")), p => p } }

// ---------------------------------------------------------------- app

pub struct Tab { pub panes: Vec<Pane>, pub active: usize }

impl Tab {
    pub fn pane(&self) -> &Pane { &self.panes[self.active] }
    pub fn pane_mut(&mut self) -> &mut Pane { &mut self.panes[self.active] }
}

type JobResult = Result<(String, Vec<PathBuf>), Fail>;

pub struct ZipJob { pub label: String, pub prog: Arc<fs::zip::Progress>, pub done: Arc<Mutex<Option<JobResult>>>, pub dest: PathBuf, pub job: Option<Job>, pub started: Instant }

/// Work on an archive that may have to wait for a password.
#[derive(Clone)]
pub enum Job {
    /// Unpack everything into a new folder next to it.
    All(PathBuf),
    /// Unpack `inner` (paths inside the archive) for something.
    Take { archive: PathBuf, inner: Vec<PathBuf>, to: To },
    /// Look into it.
    Browse(PathBuf),
}

impl Job { pub fn archive(&self) -> &Path { match self { Job::All(a) | Job::Browse(a) | Job::Take { archive: a, .. } => a } } }

/// What happens with files taken out of an archive.
#[derive(Clone, PartialEq)]
pub enum To {
    /// Into this folder; `true`: by drag & drop.
    Folder(PathBuf, bool),
    Open,
    OpenWith,
    /// A program, started with the files next to it. Its path below the unpacked folder.
    Run(PathBuf),
    Clipboard,
    Drag,
    /// An archive inside the archive: look into it.
    Enter,
}

/// The question for an archive's password. The text lives only here until it is used or the box closes.
pub struct PasswordBox { pub job: Job, pub text: String, pub wrong: bool, pub show: bool, pub focus: bool }

/// Our One UI context menu (Some while open).
pub struct Menu { pub pos: egui::Pos2, pub pane: usize, pub items: Vec<u32>, pub opened: Instant }

/// An item drag inside the window (becomes a shell drag when it leaves the window).
/// `over` = the drop target under the pointer and since when: a target only takes the drop once
/// the pointer has rested on it for `DROP_ARM` (view::drag_ghost), so a slip of the finger over a
/// neighbouring folder at the moment of release no longer moves anything into it.
/// `archive`: the items are inside this archive and have to be unpacked first.
pub struct Drag { pub paths: Vec<PathBuf>, pub archive: Option<PathBuf>, pub count: usize, /** with the right mouse button: letting go asks what to do */ pub right: bool, pub over: Option<(shell::dnd::Target, Instant)> }

/// Files unpacked for a drag out of the window: a second try with the same ones starts at once.
struct DragReady { archive: PathBuf, inner: Vec<PathBuf>, stamp: Option<(u64, Option<std::time::SystemTime>)>, files: Vec<PathBuf> }

/// The last drag & drop move/copy, offered for one-click undo ("Moved 'X' to Y · Undo").
/// `depth` = length of the undo stack right after it was recorded: the Undo button only acts
/// while that record is still the newest one.
pub struct UndoToast { pub text: String, pub at: Instant, pub depth: usize }

pub struct PreviewState {
    pub path: PathBuf,
    pub content: Option<Content>,
    pub tex: Option<egui::TextureHandle>,
    pub job: Option<egui::text::LayoutJob>,
    /// PDF summary from Cosmos Index: pending request, result, and whether it is the "better" (LLM) one.
    pub summary_rx: Option<std::sync::mpsc::Receiver<Option<crate::index::Summary>>>,
    pub summary: Option<crate::index::Summary>,
    pub summary_better: bool,
    pub summary_failed: bool,
}

/// Startup / frame timing for the performance overlay and perf.jsonl.
#[derive(Default)]
pub struct Perf { pub start_ms: f32, pub frames: Vec<f32>, pub adapter: String }

pub struct Confirm { pub paths: Vec<PathBuf>, pub title: String, pub body: String }

pub struct App {
    /// Cosmos Update: chip, Updates card, install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Close at the end of this frame (restart to update / roll back).
    pub quit: bool,
    pub settings: Settings,
    pub keymap: Keymap,
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub hwnd: HWND,
    pub icons: Icons,
    pub thumbs: Thumbs,
    previewer: Previewer,
    pub preview: Option<PreviewState>,
    pub ops: ops::Ops,
    pub undo: Vec<UndoRec>,
    pub redo: Vec<UndoRec>,
    watcher: fs::watch::Watcher,
    pub drives: Vec<fs::drives::Drive>,
    drive_done: Arc<Mutex<Vec<(char, String, Option<(u64, u64)>)>>>,
    drives_asked: Instant,
    pub known: Vec<(&'static str, &'static str, PathBuf)>,
    pub recent: Arc<Mutex<Vec<(String, PathBuf, u64)>>>,
    pub toast: Option<(String, Instant)>,
    /// The file whose checksum is being worked out, and where it arrives. Gone: it isn't wanted any more.
    checksum: Option<(String, std::sync::mpsc::Receiver<Result<Option<String>, String>>, Arc<std::sync::atomic::AtomicBool>)>,
    /// The checksum copied last: a number of our own says nothing about the next file.
    own_sum: String,
    pub undo_toast: Option<UndoToast>,
    pub confirm: Option<Confirm>,
    pub batch: Option<BatchBox>,
    /// The size of the selected folder, for the preview pane.
    pub sizer: Option<Sizer>,
    pub menu: Option<Menu>,
    pub flyout: Option<Flyout>,
    /// Tabs closed in this window, the last one last.
    pub closed: Vec<Loc>,
    /// Files that were cut (lower-case paths, shown faded) and the clipboard's number at that moment.
    pub cut: (HashSet<String>, u32),
    pub fullscreen: bool,
    /// Folders that fit what is typed in the address bar.
    pub suggest: Option<crate::ui::chrome::Suggest>,
    pub settings_open: bool,
    pub settings_page: usize,
    pub address: Option<String>,
    pub focus_address: bool,
    pub focus_search: bool,
    pub drag: Option<Drag>,
    /// Asking for the password of an archive.
    pub password: Option<PasswordBox>,
    pub zip: Option<ZipJob>,
    drag_ready: Option<DragReady>,
    /// The ZIP job as a Now Bar live activity.
    live: crate::live::Live,
    pub perf: Perf,
    pub perf_hud: bool,
    pub translucent_ok: bool,
    pub binding: Option<&'static str>,
    pub tab_drag: Option<usize>,
    pub ppp: f32,
    pub window_title: String,
    /// Items in the Recycle Bin (sidebar badge), refreshed off the UI thread.
    pub recycle_count: u64,
    recycle_slot: Arc<std::sync::atomic::AtomicU64>,
    /// Last pointer input was a finger: taps open, long-press selects (One UI behaviour).
    pub touch: bool,
    /// Where the pointer was last (for the keyboard-opened context menu).
    pub last_pointer: Option<egui::Pos2>,
    /// When the window last became the foreground window.
    pub focused_at: Option<Instant>,
    /// The last press was the one that activated the window (address bar: focus only, no navigation).
    pub activation_click: bool,
}

impl App {
    pub fn new(start: Option<Loc>, select: Option<PathBuf>) -> App {
        let settings = Settings::load();
        let start = start.unwrap_or_else(|| start_loc_of(&settings));
        let keymap = Keymap::from_overrides(&settings.keys);
        let mut pane = Pane::new(start, &settings);
        if let Some(s) = select { pane.pending_select = vec![name_key(&s)]; }
        let drives = fs::drives::list();
        let drive_done = Arc::new(Mutex::new(Vec::new()));
        fs::drives::fill_details(&drives, drive_done.clone());
        let app = App {
            keymap, tabs: vec![Tab { panes: vec![pane], active: 0 }], tab: 0, hwnd: HWND::default(),
            icons: Icons::new(), thumbs: Thumbs::new(), previewer: Previewer::new(), preview: None, ops: ops::Ops::new(),
            undo: Vec::new(), redo: Vec::new(), watcher: fs::watch::Watcher::new(), drives, drive_done, drives_asked: Instant::now(),
            known: fs::drives::known_folders(), recent: Arc::new(Mutex::new(Vec::new())), toast: None, checksum: None, own_sum: String::new(), undo_toast: None, confirm: None, batch: None, sizer: None, menu: None, flyout: None, closed: Vec::new(), cut: Default::default(), fullscreen: false, suggest: None,
            upd: galaxy_update::ui::Updater::new("Files", env!("CARGO_PKG_VERSION")), quit: false,
            settings_open: false, settings_page: 0, address: None, focus_address: false, focus_search: false, drag: None, password: None, zip: None, drag_ready: None,
            perf: Perf::default(), perf_hud: false, translucent_ok: false, binding: None, tab_drag: None, ppp: 1.0,
            window_title: String::new(), settings, recycle_count: 0, recycle_slot: Arc::new(std::sync::atomic::AtomicU64::new(0)), touch: false, last_pointer: None, live: Default::default(), focused_at: None, activation_click: false,
        };
        app.load_recent();
        app.count_recycle();
        archive::clean_old();
        app
    }

    pub fn tab(&self) -> &Tab { &self.tabs[self.tab] }
    pub fn tab_mut(&mut self) -> &mut Tab { &mut self.tabs[self.tab] }
    pub fn pane(&self) -> &Pane { self.tabs[self.tab].pane() }
    pub fn pane_mut(&mut self) -> &mut Pane { let t = self.tab; self.tabs[t].pane_mut() }

    pub fn toast(&mut self, s: impl Into<String>) { self.toast = Some((s.into(), Instant::now())); }

    pub fn save_settings(&mut self) {
        self.settings.keys = self.keymap.overrides();
        self.settings.save();
    }

    /// Recent files (Windows' Recent folder shortcuts), for Home. Loaded off the UI thread.
    pub fn load_recent(&self) {
        let slot = self.recent.clone();
        let _ = std::thread::Builder::new().name("recent".into()).spawn(move || {
            crate::power::background_thread();
            let dir = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join(r"Microsoft\Windows\Recent");
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let mut all: Vec<(String, PathBuf, u64)> = Vec::new();
            let _ = fs::enumerate(&dir, 0, 4096, &cancel, |b| {
                for e in b {
                    if e.is_dir() || !e.key.ends_with(".lnk") { continue; }
                    let name = e.name.trim_end_matches(".lnk").to_string();
                    all.push((name, dir.join(&*e.name), e.mtime));
                }
                true
            });
            all.sort_by_key(|e| std::cmp::Reverse(e.2));
            all.truncate(24);
            *slot.lock().unwrap() = all;
            crate::wake();
        });
    }

    pub fn count_recycle(&self) {
        let slot = self.recycle_slot.clone();
        let _ = std::thread::Builder::new().name("bincount".into()).stack_size(128 * 1024).spawn(move || {
            crate::power::background_thread();
            slot.store(shell::recycle::summary().0, std::sync::atomic::Ordering::Relaxed);
            crate::wake();
        });
    }

    // ---------------------------------------------------------------- per-frame housekeeping

    /// Collect background results. Returns true if something needs another look soon.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.icons.poll(ctx);
        self.thumbs.poll(ctx);
        let s = &self.settings;
        for (i, t) in self.tabs.iter_mut().enumerate() { for p in &mut t.panes {
            p.poll();
            p.choose_view(s);
            // only the folders on screen are watched: catch up when a tab comes to the front
            if i != self.tab { p.asleep = true; }
            else if std::mem::take(&mut p.asleep) && p.search.is_none() && matches!(p.loc, Loc::Folder(_)) { p.refresh(); }
        } }
        // finished file operations
        for d in self.ops.poll() { self.on_op_done(d); }
        // drops from other apps
        let drops = std::mem::take(&mut *shell::dnd::DROPPED.lock().unwrap());
        for d in drops { self.drop_any(d.paths, d.target, d.how, d.ask); }
        // something else is on the clipboard, or it was pasted: nothing is cut any more
        if !self.cut.0.is_empty() && self.cut.1 != shell::clip::number() { self.cut = Default::default(); }
        // folders changed on disk
        for dir in self.watcher.take() {
            for t in &mut self.tabs { for p in &mut t.panes {
                // for a place inside an archive the folder the archive is in is watched
                let hit = match &p.archive { Some(a) => !p.locked && a.parent() == Some(dir.as_path()), None => p.loc.path().is_some_and(|x| x == dir) };
                if p.search.is_none() && hit { p.refresh(); }
            } }
        }
        let shown: Vec<PathBuf> = self.tabs[self.tab].panes.iter().filter_map(|p| match &p.archive { Some(a) => a.parent(), None => p.loc.path() }.map(Path::to_path_buf)).collect();
        self.watcher.set(shown);
        // drives: details arriving, SD cards coming and going
        let details = std::mem::take(&mut *self.drive_done.lock().unwrap());
        for (letter, label, space) in details {
            if let Some(d) = self.drives.iter_mut().find(|d| d.letter == letter) { d.label = label; d.space = space; d.unavailable = space.is_none(); }
        }
        if shell::menu::DEVICES_CHANGED.swap(false, std::sync::atomic::Ordering::Relaxed) { self.refresh_drives(); }
        if self.drives.iter().any(|d| d.space.is_none() && !d.unavailable) && self.drives_asked.elapsed() > fs::drives::TIMEOUT {
            for d in &mut self.drives { if d.space.is_none() { d.unavailable = true; } }
        }
        // a protected archive was opened: ask for its password
        if self.password.is_none() && self.confirm.is_none() {
            let ask = self.tabs[self.tab].panes.iter_mut().find_map(|p| Some((p.archive.clone()?, p.ask.take()?)));
            if let Some((a, wrong)) = ask { self.ask_password(Job::Browse(a), wrong); }
        }
        // zip jobs (the quick ones, such as opening a small file, don't show up at all)
        let job = self.zip.as_ref().filter(|z| z.slow()).map(|z| {
            use std::sync::atomic::Ordering::Relaxed;
            (z.label.clone(), z.prog.done.load(Relaxed) as f32 / z.prog.total.load(Relaxed).max(1) as f32)
        });
        self.live.update(job.as_ref().map(|(l, p)| (l.as_str(), *p)));
        let zip_done = self.zip.as_ref().and_then(|z| z.done.lock().unwrap().take());
        if let Some(r) = zip_done {
            let (dest, job) = self.zip.take().map(|z| (z.dest, z.job)).unwrap_or_default();
            match (r, job) {
                (Ok((note, files)), Some(Job::Take { archive, inner, to })) => self.taken(archive, inner, to, files, note),
                (Ok((m, _)), _) => {
                    self.toast(m);
                    let key = name_key(&dest);
                    let pane = self.pane_mut();
                    if pane.loc.path() == dest.parent() { pane.pending_select = vec![key]; pane.refresh(); }
                }
                (Err(Fail::Password { wrong }), Some(job)) => {
                    if matches!(job, Job::Take { to: To::Drag, .. }) { self.drag = None; }
                    self.ask_password(job, wrong);
                }
                (Err(Fail::Text(e)), job) => {
                    if matches!(job, Some(Job::Take { to: To::Drag, .. })) { self.drag = None; }
                    self.toast(e);
                }
                (Err(Fail::Password { .. }), None) => {}
            }
        }
        if let Some(r) = self.checksum.as_ref().and_then(|c| c.1.try_recv().ok()) {
            let name = self.checksum.take().map(|c| c.0).unwrap_or_default();
            match r {
                Ok(Some(sum)) => {
                    // the number from the website is usually on the clipboard already
                    let m = match shell::clip::get_text(self.hwnd).and_then(|t| fs::checksum::in_text(&t)).filter(|t| *t != self.own_sum) {
                        Some(want) if want == sum => format!("{name} is the right file: its checksum is the one you copied."),
                        Some(_) => format!("{name} is NOT the file the copied checksum is for: it has {}…", &sum[..16]),
                        None if shell::clip::set_text(self.hwnd, &sum) => { let m = format!("SHA-256 of {name} copied: {}…", &sum[..16]); self.own_sum = sum; m }
                        None => "The clipboard is in use by another app. Try again.".into(),
                    };
                    self.toast(m);
                }
                Ok(None) => {}
                Err(e) => self.toast(format!("Couldn't read {name}: {e}")),
            }
        }
        // preview pane
        if let Some(r) = self.previewer.take() {
            if let Some(p) = &mut self.preview {
                if p.path == r.path {
                    p.tex = match &r.content {
                        Content::Image { bmp, .. } | Content::Pdf { bmp, .. } | Content::Video { bmp: Some(bmp), .. } => {
                            let img = egui::ColorImage::from_rgba_premultiplied([bmp.w as usize, bmp.h as usize], &bmp.to_rgba());
                            Some(ctx.load_texture("preview", img, egui::TextureOptions::LINEAR))
                        }
                        _ => None,
                    };
                    p.job = if let Content::Text { text, .. } = &r.content { Some(crate::ui::preview::highlight(text, &p.path)) } else { None };
                    p.content = Some(r.content);
                }
            }
        }
        if let Some(p) = &mut self.preview {
            if let Some(Ok(r)) = p.summary_rx.as_ref().map(|rx| rx.try_recv()) {
                p.summary_rx = None;
                match r { Some(s) => p.summary = Some(s), None => p.summary_failed = true }
            }
        }
        // views
        let s = &self.settings;
        for t in &mut self.tabs { for p in &mut t.panes { p.rebuild_view_if_needed(s); } }
        self.icons.trim();
        self.recycle_count = self.recycle_slot.load(std::sync::atomic::Ordering::Relaxed);
        // a frame with Touch events = finger; pointer moves without them = mouse/touchpad
        let (touch, moved) = ctx.input(|i| (
            i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. })),
            i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_))),
        ));
        if touch { self.touch = true; } else if moved { self.touch = false; }
        if let Some(p) = ctx.pointer_latest_pos() { self.last_pointer = Some(p); }
    }

    /// The graphics device is gone, and all pictures with it: they are loaded again when they are drawn.
    pub fn forget_textures(&mut self) {
        self.icons.forget();
        self.thumbs.forget();
        self.preview = None;
    }

    pub fn empty_bin(&mut self) { self.ops.start(self.hwnd, ops::Kind::EmptyBin, ops::Tag::User); }

    /// The window is closing: is there still work that must not be cut off half-way? Copying and
    /// moving go on in Windows' own progress window; an archive is finished (or cleaned up) without one.
    pub fn finishing(&mut self) -> bool {
        let _ = self.ops.poll();
        if let Some(z) = &self.zip {
            // files for something in this window (a preview, a drag, the clipboard): not wanted any more
            if matches!(&z.job, Some(Job::Browse(_)) | Some(Job::Take { to: To::Open | To::OpenWith | To::Run(_) | To::Clipboard | To::Drag | To::Enter, .. })) {
                z.prog.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if z.done.lock().unwrap().is_some() { self.zip = None; }
        }
        self.ops.running > 0 || self.zip.is_some()
    }

    /// Files are being copied, moved or packed: ending now would cut that off.
    pub fn working(&self) -> bool {
        self.ops.running > 0 || self.zip.as_ref().is_some_and(|z| !matches!(&z.job, Some(Job::Browse(_)) | Some(Job::Take { to: To::Open | To::OpenWith | To::Run(_) | To::Clipboard | To::Drag | To::Enter, .. })))
    }

    /// Anything running that needs regular frames (spinners, progress)?
    pub fn busy(&self) -> bool {
        self.zip.is_some() || self.tabs[self.tab].panes.iter().any(|p| p.busy() || p.view_dirty) || self.drag.is_some()
    }

    pub fn refresh_drives(&mut self) {
        fs::drives::forget_types();
        let old = std::mem::take(&mut self.drives);
        self.drives = fs::drives::list();
        // keep known details for drives that stayed
        for d in &mut self.drives {
            if let Some(o) = old.iter().find(|o| o.letter == d.letter && o.kind == d.kind) { d.label = o.label.clone(); d.space = o.space; }
        }
        fs::drives::fill_details(&self.drives, self.drive_done.clone());
        self.drives_asked = Instant::now();
    }

    /// Preview pane follows the single selected item (debounced by the worker: newest wins).
    pub fn update_preview(&mut self) {
        if !self.settings.preview { self.preview = None; self.sizer = None; return; }
        let p = self.pane();
        let sel = p.selected();
        // a folder's size, unless counting it takes long (network) or would fetch things (OneDrive)
        let folder = match sel[..] {
            [i] if p.shown()[i as usize].is_dir() && p.archive.is_none() && p.loc != Loc::Recycle => Some((p.path_of(i), p.shown()[i as usize].attrs & fs::size::RECALL != 0)),
            _ => None,
        };
        // (after a file operation it is counted anew)
        if self.ops.running > 0 { self.sizer = None; }
        else if self.sizer.as_ref().map(|s| &s.path) != folder.as_ref().map(|f| &f.0) {
            self.sizer = folder.filter(|(p, online)| !online && !fs::is_network(p)).map(|(p, _)| Sizer::start(p, Duration::from_millis(400)));
        }
        let p = self.pane();
        let want = if sel.len() == 1 { { let e = &p.shown()[sel[0] as usize]; Some((p.path_of(sel[0]), fs::kind_of(e), e.is_cloud() && !e.is_dir())) } } else { None };
        match want {
            Some((path, kind, cloud)) => {
                if self.preview.as_ref().is_some_and(|x| x.path == path) { return; }
                self.previewer.request(path.clone(), kind, cloud);
                // instant summary first; "Better summary" asks for the LLM one
                let summary_rx = (kind == Kind::Pdf && !cloud && p.archive.is_none() && crate::index::installed()).then(|| crate::index::summary(path.clone(), false));
                self.preview = Some(PreviewState { path, content: None, tex: None, job: None, summary_rx, summary: None, summary_better: false, summary_failed: false });
            }
            None => self.preview = None,
        }
    }

    // ---------------------------------------------------------------- navigation

    pub fn open_location(&mut self, loc: Loc) {
        self.settings_open = false;
        self.menu = None;
        self.flyout = None;
        self.pane_mut().navigate(loc);
    }

    pub fn new_tab(&mut self, loc: Option<Loc>) {
        let loc = loc.unwrap_or_else(|| self.start_loc());
        let pane = Pane::new(loc, &self.settings);
        self.tabs.insert(self.tab + 1, Tab { panes: vec![pane], active: 0 });
        self.tab += 1;
        self.settings_open = false;
    }

    pub fn close_tab(&mut self, i: usize) -> bool {
        if self.tabs.len() == 1 { return false; }
        let t = self.tabs.remove(i);
        self.closed.push(t.pane().loc.clone());
        if self.closed.len() > 30 { self.closed.remove(0); }
        if self.tab >= self.tabs.len() || self.tab > i { self.tab = self.tab.saturating_sub(1).min(self.tabs.len() - 1); }
        true
    }

    pub fn close_right(&mut self, i: usize) { while self.tabs.len() > i + 1 { self.close_tab(self.tabs.len() - 1); } }

    /// Drag a tab to another place; the tab on screen stays the same one.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from.max(to) >= self.tabs.len() { return; }
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        self.tab = tab_after_move(self.tab, from, to);
    }

    pub fn start_loc(&self) -> Loc { start_loc_of(&self.settings) }

    /// Title bar / taskbar text follows the folder, like Explorer. True when it changed.
    pub fn window_title_dirty(&mut self) -> bool {
        let t = if self.settings_open { "Settings - Cosmos Files".to_string() } else { format!("{} - Cosmos Files", self.pane().loc.title()) };
        if t == self.window_title { return false; }
        self.window_title = t;
        true
    }

    /// The paths of an internal drag whose pointer just left the window (with the button still
    /// down): the runtime turns it into a shell drag.
    /// Files inside an archive are unpacked first; the drag waits for that as long as the button
    /// is held. The flag: they are temporary copies, which may only be copied.
    pub fn drag_out_now(&mut self) -> Option<(Vec<PathBuf>, bool)> {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
        self.drag.as_ref()?;
        unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt).ok()?;
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc).ok()?;
            let mut tl = POINT { x: rc.left, y: rc.top };
            let mut br = POINT { x: rc.right, y: rc.bottom };
            let _ = ClientToScreen(self.hwnd, &mut tl);
            let _ = ClientToScreen(self.hwnd, &mut br);
            let inside = pt.x >= tl.x && pt.x < br.x && pt.y >= tl.y && pt.y < br.y;
            if inside { return None; }
            if GetAsyncKeyState(if self.drag.as_ref().is_some_and(|d| d.right) { 0x02 } else { 0x01 }) >= 0 { self.drag = None; self.drag_let_go(); return None; } // button already up
        }
        // outside this window they would arrive under the bin's internal names
        if self.drag.as_ref().is_some_and(|d| d.paths.iter().any(|p| shell::recycle::is_binned(p))) {
            self.drag = None;
            self.toast("Restore it first, or drag it onto a folder in this window.");
            return None;
        }
        let Some((a, inner)) = self.drag.as_ref().and_then(|d| Some((d.archive.clone()?, inner_paths(d.archive.as_ref()?, &d.paths)))) else {
            return self.drag.take().map(|d| (d.paths, false));
        };
        if let Some(r) = self.drag_ready.as_ref().filter(|r| r.archive == a && r.inner == inner && r.stamp == archive::stamp(&a) && r.files.iter().all(|f| f.exists())) {
            let files = r.files.clone();
            self.drag = None;
            return Some((files, true));
        }
        if self.zip.is_none() { self.take(a, inner, To::Drag); }
        else if !self.dragging_job() { self.drag = None; self.toast(ONE_JOB); }
        None
    }

    fn dragging_job(&self) -> bool { self.zip.as_ref().is_some_and(|z| matches!(z.job, Some(Job::Take { to: To::Drag, .. }))) }

    /// The button was released before the files were unpacked.
    pub fn drag_let_go(&mut self) { if self.dragging_job() { self.toast("Still unpacking. Drag it out again in a moment."); } }

    /// The window is about to close: what should be remembered, in case we don't get to the end.
    pub fn on_close(&mut self) {
        self.remember_folder();
        self.save_settings();
    }

    pub fn on_exit(&mut self) {
        self.live.update(None);
        archive::clean_exit(&shell::clip::get_files(self.hwnd).map(|c| c.0).unwrap_or_default());
    }

    pub fn toggle_dual(&mut self) {
        let s = self.settings.clone();
        let t = self.tab_mut();
        if t.panes.len() == 2 {
            t.panes.remove(1 - t.active);
            t.active = 0;
        } else {
            let loc = t.pane().loc.clone();
            t.panes.push(Pane::new(loc, &s));
            t.active = 1;
        }
    }

    /// Open an item the Explorer way: folders inside, files with their app.
    pub fn open_entry(&mut self, i: u32, new_tab: bool) {
        let p = self.pane();
        let e = &p.shown()[i as usize];
        let path = p.path_of(i);
        if matches!(p.loc, Loc::Recycle) { self.toast("Restore it first to open it."); return; }
        if e.is_dir() || (fs::kind_of(e) == Kind::Archive && p.archive.is_none()) {
            if new_tab { self.new_tab(Some(Loc::Folder(path))); } else { self.open_location(Loc::Folder(path)); }
            return;
        }
        if self.pane().archive.is_some() { self.open_inside(&[path]); return; }
        shell::open(self.hwnd, path);
    }

    // ---------------------------------------------------------------- actions

    pub fn run(&mut self, id: &str) {
        let hwnd = self.hwnd;
        if self.pane().archive.is_some() && self.run_inside(id) { return; }
        match id {
            "copy" | "cut" => {
                let paths = self.pane().selected_paths();
                if paths.is_empty() || matches!(self.pane().loc, Loc::Recycle) { return; }
                if shell::clip::set_files(hwnd, &paths, id == "cut") {
                    self.cut = if id == "cut" { (paths.iter().map(|p| p.to_string_lossy().to_lowercase()).collect(), shell::clip::number()) } else { Default::default() };
                    let n = paths.len();
                    self.toast(format!("{} {n} item{}", if id == "cut" { "Cut" } else { "Copied" }, if n == 1 { "" } else { "s" }));
                }
            }
            "copy_path" => {
                let paths = self.pane().selected_paths();
                let p = if paths.is_empty() { self.pane().loc.path().map(|p| vec![p.to_path_buf()]).unwrap_or_default() } else { paths };
                let text = p.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join("\r\n");
                if shell::clip::set_text(hwnd, &text) { self.toast("Path copied"); }
            }
            "paste" => self.paste(),
            "undo" => self.undo(),
            "redo" => self.redo(),
            "rename" => self.start_rename(),
            "delete" => self.delete(false),
            "delete_perm" => self.delete(true),
            "new_folder" => {
                if let Some(dir) = self.pane().folder().map(Path::to_path_buf) {
                    self.ops.start(hwnd, ops::Kind::NewFolder { dir, name: "New folder".into() }, ops::Tag::User);
                } else { self.toast("Open a folder first."); }
            }
            "invert" => { let p = self.pane_mut(); for &i in &p.view.clone() { p.sel[i as usize] = !p.sel[i as usize]; } }
            "paste_link" => self.paste_link(),
            "checksum" => {
                let Some(p) = self.pane().selected_paths().into_iter().next() else { return };
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if let Some(c) = &self.checksum { c.2.store(true, std::sync::atomic::Ordering::Relaxed); }
                let (tx, rx) = std::sync::mpsc::channel();
                let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let s = stop.clone();
                let _ = std::thread::Builder::new().name("checksum".into()).spawn(move || { let _ = tx.send(fs::checksum::sha256(&p, || s.load(std::sync::atomic::Ordering::Relaxed))); crate::wake(); });
                self.toast(format!("Working out the checksum of {name}…"));
                self.checksum = Some((name, rx, stop));
            }
            "reopen_tab" => match self.closed.pop() { Some(l) => { self.tab = self.tabs.len() - 1; self.new_tab(Some(l)); } None => self.toast("No closed tab to reopen.") },
            "fullscreen" => self.fullscreen = !self.fullscreen,
            "select_all" => { let p = self.pane_mut(); for &i in &p.view.clone() { p.sel[i as usize] = true; } }
            "open" => {
                let sel = self.pane().selected();
                if sel.len() == 1 { self.open_entry(sel[0], false); }
                else if matches!(self.pane().loc, Loc::Recycle) { self.toast("Restore them first to open them."); }
                else {
                    // files with their programs, folders in tabs
                    let (dirs, files): (Vec<u32>, Vec<u32>) = sel.into_iter().take(16).partition(|&i| self.pane().shown()[i as usize].is_dir());
                    for i in files { shell::open(hwnd, self.pane().path_of(i)); }
                    let dirs: Vec<PathBuf> = dirs.into_iter().map(|i| self.pane().path_of(i)).collect();
                    for d in dirs { self.new_tab(Some(Loc::Folder(d))); }
                }
            }
            "properties" => {
                let paths = self.pane().selected_paths();
                let paths = if paths.is_empty() { self.pane().loc.path().map(|p| vec![p.to_path_buf()]).unwrap_or_default() } else { paths };
                if !paths.is_empty() { shell::properties(hwnd, &paths); }
            }
            "context_menu" => {
                let t = self.tab;
                let k = self.tabs[t].active;
                let items = self.pane().selected();
                // at the pointer, or near the top-left of the files when the keyboard asked
                let pos = self.last_pointer.unwrap_or(egui::pos2(420.0, 240.0));
                self.menu = Some(Menu { pos, pane: k, items, opened: Instant::now() });
            }
            "back" => self.pane_mut().go_back(),
            "forward" => self.pane_mut().go_forward(),
            "up" => self.pane_mut().go_up(),
            "home" => self.open_location(Loc::Home),
            "address" => { self.address = Some(self.pane().loc.path().map(|p| p.display().to_string()).unwrap_or_default()); self.focus_address = true; }
            "search" => self.focus_search = true,
            "refresh" => { self.pane_mut().refresh(); if matches!(self.pane().loc, Loc::Home) { self.refresh_drives(); self.load_recent(); } }
            "new_tab" => self.new_tab(None),
            "close_tab" => { let t = self.tab; if !self.close_tab(t) { crate::request_close(); } }
            "next_tab" => self.tab = (self.tab + 1) % self.tabs.len(),
            "prev_tab" => self.tab = (self.tab + self.tabs.len() - 1) % self.tabs.len(),
            "new_window" => shell::new_window(self.pane().loc.path()),
            "dual_pane" => self.toggle_dual(),
            "switch_pane" => { let t = self.tab_mut(); if t.panes.len() == 2 { t.active = 1 - t.active; } }
            "view_details" => self.set_view(ViewMode::Details),
            "view_list" => self.set_view(ViewMode::List),
            "view_icons" => self.set_view(ViewMode::Icons),
            "preview" => { self.settings.preview = !self.settings.preview; self.save_settings(); }
            "hidden" => {
                self.settings.show_hidden = !self.settings.show_hidden;
                for t in &mut self.tabs { for p in &mut t.panes { p.view_dirty = true; } }
                self.save_settings();
                self.toast(if self.settings.show_hidden { "Showing hidden files" } else { "Hiding hidden files" });
            }
            "zoom_in" | "zoom_out" => {
                if self.pane().mode != ViewMode::Icons { self.set_view(ViewMode::Icons); }
                let t = (self.settings.tile * if id == "zoom_in" { 1.2 } else { 1.0 / 1.2 }).clamp(80.0, 300.0);
                self.settings.tile = t;
                self.save_settings();
            }
            "settings" => self.settings_open = !self.settings_open,
            "perf_hud" => self.perf_hud = !self.perf_hud,
            _ => {}
        }
    }

    /// The user picked a view: remembered for this folder only (other folders keep theirs).
    pub fn set_view(&mut self, m: ViewMode) {
        let p = self.pane_mut();
        p.mode = m;
        let Some(dir) = p.loc.path().map(Path::to_path_buf) else { return };
        if p.search.is_some() { return; }
        let v = &mut self.settings.folder_views;
        v.insert(crate::settings::view_key(&dir), m);
        while v.len() > 500 { v.pop_first(); }
        self.save_settings();
    }

    pub fn set_sort(&mut self, s: SortBy) {
        let p = self.pane_mut();
        if let Some(x) = &mut p.search { x.as_found = false; }
        if p.sort == s { p.desc = !p.desc; } else { p.sort = s; p.desc = matches!(s, SortBy::Date | SortBy::Size); }
        p.view_dirty = true;
        let (s, d) = (p.sort, p.desc);
        self.settings.sort = s;
        self.settings.sort_desc = d;
        self.save_settings();
    }

    pub fn set_group(&mut self, g: GroupBy) {
        let p = self.pane_mut();
        p.group = g;
        p.view_dirty = true;
        self.settings.group = g;
        self.save_settings();
    }

    pub fn paste(&mut self) {
        let Some(dst) = self.pane().folder().map(Path::to_path_buf) else { self.toast("Open a folder to paste into."); return };
        let Some((paths, cut)) = shell::clip::get_files(self.hwnd) else { self.toast("Nothing to paste."); return };
        let kind = if cut { ops::Kind::Move { src: paths, dst } } else { ops::Kind::Copy { src: paths, dst } };
        if cut { shell::clip::clear(self.hwnd); }
        self.ops.start(self.hwnd, kind, ops::Tag::User);
    }

    pub fn paste_link(&mut self) {
        let Some(dst) = self.pane().folder().map(Path::to_path_buf) else { self.toast("Open a folder to paste into."); return };
        let Some((src, _)) = shell::clip::get_files(self.hwnd) else { self.toast("Nothing to paste."); return };
        self.ops.start(self.hwnd, ops::Kind::Shortcuts { src, dst }, ops::Tag::User);
    }

    /// Shortcuts to the selected files, next to them.
    pub fn create_shortcuts(&mut self) {
        let src = self.pane().selected_paths();
        let Some(dst) = src.first().and_then(|p| p.parent()).map(Path::to_path_buf) else { return };
        self.ops.start(self.hwnd, ops::Kind::Shortcuts { src, dst }, ops::Tag::User);
    }

    /// Tab in the rename box: this name is done, on to the next file (or the one before).
    pub fn rename_next(&mut self, back: bool) {
        let p = self.pane();
        let Some(at) = p.rename.as_ref().and_then(|r| p.view.iter().position(|&i| i == r.idx)) else { return };
        let next = if back { at.checked_sub(1) } else { Some(at + 1).filter(|&n| n < p.view.len()) };
        let next = next.map(|n| (n, p.view[n]));
        self.commit_rename();
        let p = self.pane_mut();
        if p.rename.is_some() { return; } // not allowed: the box says why
        let Some((pos, i)) = next else { return };
        p.pending_select.clear();
        p.select_only(pos);
        p.scroll_to = Some(pos);
        let text = p.shown()[i as usize].name.to_string();
        p.rename = Some(Rename { idx: i, text, fresh: true, focus: false, error: None });
    }

    /// Copy, move or link into the folder, also into the one they are in already ("Copy here").
    pub fn drop_here(&mut self, src: Vec<PathBuf>, dst: PathBuf, how: How) {
        let kind = match how { How::Copy => ops::Kind::Copy { src, dst }, How::Move => ops::Kind::Move { src, dst }, How::Link => ops::Kind::Shortcuts { src, dst } };
        self.ops.start(self.hwnd, kind, ops::Tag::Drag);
    }

    /// `ask`: dragged with the right button.
    pub fn drop_any(&mut self, paths: Vec<PathBuf>, target: shell::dnd::Target, how: How, ask: bool) {
        match target {
            shell::dnd::Target::Folder(dst) if ask && !paths.is_empty() && !paths.iter().any(|p| shell::recycle::is_binned(p)) => {
                self.menu = None;
                self.flyout = Flyout::new(self.last_pointer.unwrap_or(egui::pos2(420.0, 240.0)), flyout::Kind::Drop { paths, dst });
            }
            t => self.drop_files(paths, t, how),
        }
    }

    /// Files dropped (from another app or from our own drag) onto a folder or the Recycle Bin.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, target: shell::dnd::Target, how: How) {
        if paths.is_empty() { return; }
        // items out of the Recycle Bin get their own names back; "deleting" them again would be for good
        let binned: Vec<(PathBuf, PathBuf)> = paths.iter().filter_map(|p| Some((p.clone(), shell::recycle::original_of(p)?))).collect();
        let kind = match target {
            shell::dnd::Target::RecycleBin if paths.iter().any(|p| shell::recycle::is_binned(p)) => return,
            shell::dnd::Target::Folder(dst) if !binned.is_empty() =>
                ops::Kind::Restore { items: binned.into_iter().filter_map(|(r, o)| { let to = dst.join(o.file_name()?); Some((r, to)) }).collect() },
            shell::dnd::Target::Pin => { for p in paths.into_iter().filter(|p| p.is_dir()) { self.pin(p); } return; }
            shell::dnd::Target::RecycleBin => ops::Kind::Recycle { paths },
            shell::dnd::Target::Folder(dst) if how == How::Link => ops::Kind::Shortcuts { src: paths, dst },
            shell::dnd::Target::Folder(dst) => {
                let paths: Vec<PathBuf> = paths.into_iter().filter(|p| !ops::same_dir(p, &dst) && *p != dst).collect();
                if paths.is_empty() { return; }
                if how == How::Copy { ops::Kind::Copy { src: paths, dst } } else { ops::Kind::Move { src: paths, dst } }
            }
        };
        // drag & drop: when it's done, a toast offers Undo
        self.ops.start(self.hwnd, kind, ops::Tag::Drag);
    }

    pub fn delete(&mut self, permanent: bool) {
        let p = self.pane();
        let paths = p.selected_paths();
        if paths.is_empty() { return; }
        let recycle = matches!(p.loc, Loc::Recycle);
        let n = paths.len();
        if permanent || recycle {
            let what = if n == 1 { format!("\"{}\"", p.shown()[p.selected()[0] as usize].name) } else { format!("these {n} items") };
            self.confirm = Some(Confirm {
                paths,
                title: if n == 1 { "Permanently delete this item?".into() } else { format!("Permanently delete {n} items?") },
                body: format!("{what} will be deleted for good. This can't be undone, and it won't go to the Recycle Bin."),
            });
        } else {
            self.ops.start(self.hwnd, ops::Kind::Recycle { paths }, ops::Tag::User);
        }
    }

    pub fn confirm_delete(&mut self) {
        if let Some(c) = self.confirm.take() { self.ops.start(self.hwnd, ops::Kind::DeletePermanent { paths: c.paths }, ops::Tag::User); }
    }

    pub fn restore(&mut self) {
        let p = self.pane();
        if !matches!(p.loc, Loc::Recycle) { return; }
        let items: Vec<(PathBuf, PathBuf)> = p.selected().into_iter().filter_map(|i| {
            let r = p.path_of(i);
            shell::recycle::original_of(&r).map(|o| (r, o))
        }).collect();
        if !items.is_empty() { self.ops.start(self.hwnd, ops::Kind::Restore { items }, ops::Tag::User); }
    }

    pub fn start_rename(&mut self) {
        let p = self.pane_mut();
        if matches!(p.loc, Loc::Recycle | Loc::Home) { return; }
        let sel = p.selected();
        if sel.len() > 1 { self.start_batch(); return; }
        let p = self.pane_mut();
        let i = match (sel.len(), p.cursor.and_then(|c| p.view.get(c)).copied()) {
            (1, _) => sel[0],
            (_, Some(c)) if sel.contains(&c) => c,
            _ => return,
        };
        let name = p.shown()[i as usize].name.to_string();
        if let Some(pos) = p.view.iter().position(|&x| x == i) { p.scroll_to = Some(pos); }
        p.rename = Some(Rename { idx: i, text: name, fresh: true, focus: false, error: None });
    }

    /// Several items: the box with a name and number, or find and replace.
    fn start_batch(&mut self) {
        let p = self.pane();
        // in the order they are shown: that is how they are numbered
        let sel: Vec<u32> = p.view.iter().copied().filter(|&i| p.sel[i as usize]).collect();
        let folders: HashSet<PathBuf> = sel.iter().filter(|&&i| p.shown()[i as usize].is_dir()).map(|&i| p.path_of(i)).collect();
        let items: Vec<batch::Item> = sel.iter().filter_map(|&i| {
            let path = p.path_of(i);
            // search results can hold a folder and a file in it: the file's path would change under our feet
            if path.ancestors().skip(1).any(|a| folders.contains(a)) { return None; }
            let e = &p.shown()[i as usize];
            Some(batch::Item { dir: path.parent()?.to_path_buf(), name: e.name.to_string(), ext: e.split_name().1.to_string() })
        }).collect();
        if items.is_empty() { return; }
        let there = if p.search.is_some() { HashSet::new() } else { p.entries.iter().map(|e| e.key.to_string()).collect() };
        self.batch = Some(BatchBox {
            items, there, replace: false, name: String::new(), first: "1".into(), find: String::new(), with: String::new(), case: false, rows: Vec::new(), made_for: None, focus: true,
        });
    }

    pub fn commit_batch(&mut self) {
        let Some(b) = self.batch.take() else { return };
        let pairs: Vec<(PathBuf, PathBuf)> = b.items.iter().zip(&b.rows).filter(|(i, r)| i.name != r.new).map(|(i, r)| (i.path(), i.dir.join(&r.new))).collect();
        if !pairs.is_empty() { self.ops.start(self.hwnd, ops::Kind::RenameAll { pairs }, ops::Tag::User); }
    }

    /// Enter in the rename box. Err keeps the box open with the message.
    pub fn commit_rename(&mut self) {
        let hwnd = self.hwnd;
        let show_ext = self.settings.show_ext;
        let p = self.pane_mut();
        let Some(r) = p.rename.take() else { return };
        let e = p.shown()[r.idx as usize].clone();
        let mut new = r.text.trim().to_string();
        // with extensions hidden the box shows the stem only: put the extension back
        if !show_ext && !e.is_dir() && !e.ext().is_empty() && !new.to_lowercase().ends_with(&format!(".{}", e.ext())) {
            new = format!("{new}{}", e.split_name().1);
        }
        if new == *e.name { return; }
        if let Err(msg) = fs::check_name(&new) { p.rename = Some(Rename { error: Some(msg), focus: true, ..r }); return; }
        let path = p.path_of(r.idx);
        p.pending_select = vec![new.to_lowercase()];
        self.ops.start(hwnd, ops::Kind::Rename { path, new_name: new }, ops::Tag::User);
    }

    fn on_op_done(&mut self, d: ops::Done) {
        if let Some(e) = &d.error { self.toast(format!("{} didn't finish: {e}", d.kind.verb())); }
        // what can be undone
        let rec = match &d.kind {
            ops::Kind::Rename { .. } => d.pairs.first().map(|(a, b)| UndoRec::Rename { from: a.clone(), to: b.clone() }),
            ops::Kind::RenameAll { .. } if !d.pairs.is_empty() => Some(UndoRec::RenameAll { pairs: d.pairs.clone() }),
            ops::Kind::Move { .. } | ops::Kind::MoveTo { .. } if !d.undoable.is_empty() => Some(UndoRec::Move { pairs: d.undoable.clone() }),
            ops::Kind::Copy { .. } | ops::Kind::CopyTo { .. } if !d.undoable.is_empty() => Some(UndoRec::Copy { pairs: d.undoable.clone() }),
            ops::Kind::NewFolder { .. } => d.created.first().map(|p| UndoRec::NewFolder { path: p.clone() }),
            ops::Kind::Shortcuts { src, dst } if !d.created.is_empty() => Some(UndoRec::Shortcuts { src: src.clone(), dst: dst.clone(), made: d.created.clone() }),
            ops::Kind::Recycle { .. } if !d.deleted.is_empty() => Some(UndoRec::Recycle { originals: d.deleted.clone(), since: d.started_ft }),
            _ => None,
        };
        match (&d.tag, rec) {
            (ops::Tag::User | ops::Tag::Drag, Some(r)) => {
                let drag = matches!(d.tag, ops::Tag::Drag) && matches!(r, UndoRec::Move { .. } | UndoRec::Copy { .. }) && d.error.is_none() && !d.aborted;
                self.undo.push(r);
                self.redo.clear();
                if drag { self.offer_undo(&d); }
            }
            (ops::Tag::Redo, Some(r)) => self.undo.push(r),
            // (what came out of an archive can't be copied from there again)
            (ops::Tag::Undo(orig), _) if d.error.is_none() && !d.aborted => {
                if !matches!(orig, UndoRec::Copy { pairs } if pairs.iter().any(|p| archive::guess(&p.0).is_some() && !p.0.exists())) { self.redo.push(orig.clone()); }
            }
            _ => {}
        }
        if self.undo.len() > 100 { self.undo.remove(0); }
        // select what was created, start renaming a new folder
        let made: Vec<&PathBuf> = d.pairs.iter().map(|x| &x.1).chain(d.created.iter()).collect();
        if let Some(first) = made.first() {
            let parent = first.parent().map(Path::to_path_buf);
            let keys: Vec<String> = made.iter().filter(|p| p.parent().map(Path::to_path_buf) == parent).map(|p| name_key(p)).collect();
            let new_folder = matches!(d.kind, ops::Kind::NewFolder { .. }) && matches!(d.tag, ops::Tag::User);
            let p = self.pane_mut();
            if p.loc.path().map(Path::to_path_buf) == parent && p.search.is_none() && p.rename.is_none() {
                p.pending_select = keys;
                p.pending_rename = new_folder;
            }
        }
        let moved: &[(PathBuf, PathBuf)] = match &d.kind { ops::Kind::Rename { .. } | ops::Kind::RenameAll { .. } | ops::Kind::Move { .. } | ops::Kind::MoveTo { .. } => &d.pairs, _ => &[] };
        for t in &mut self.tabs { for p in &mut t.panes {
            if p.search.is_some() { p.update_search(&d.deleted, moved); } else if !matches!(p.loc, Loc::Home) { p.refresh(); }
        } }
        if matches!(d.kind, ops::Kind::Recycle { .. } | ops::Kind::DeletePermanent { .. } | ops::Kind::Restore { .. } | ops::Kind::EmptyBin) { self.count_recycle(); }
        if !d.aborted && d.error.is_none() {
            let n = d.pairs.len().max(d.deleted.len()).max(d.created.len());
            let msg = match (&d.kind, &d.tag) {
                (_, ops::Tag::Undo(r)) => Some(format!("Undid the {}", r.label())),
                (ops::Kind::RenameAll { .. }, ops::Tag::User) => Some(format!("Renamed {n} item{} · Ctrl+Z to undo", if n == 1 { "" } else { "s" })),
                (ops::Kind::Recycle { .. }, _) => Some(format!("Moved {n} item{} to the Recycle Bin · Ctrl+Z to undo", if n == 1 { "" } else { "s" })),
                (ops::Kind::DeletePermanent { .. }, _) => Some(format!("Deleted {n} item{} permanently", if n == 1 { "" } else { "s" })),
                (ops::Kind::Restore { .. }, _) => Some(format!("Restored {n} item{}", if n == 1 { "" } else { "s" })),
                _ => None,
            };
            if let Some(m) = msg { self.toast(m); }
        }
    }

    /// "Moved 'GalaxyDesktop' to GalaxyShare · Undo" after a drag & drop (the newest undo record).
    fn offer_undo(&mut self, d: &ops::Done) {
        let Some((src, dst)) = d.pairs.first() else { return };
        let verb = if matches!(d.kind, ops::Kind::Copy { .. }) { "Copied" } else { "Moved" };
        let folder = dst.parent().map(folder_title).unwrap_or_default();
        let what = if d.pairs.len() == 1 { format!("'{}'", src.file_name().unwrap_or_default().to_string_lossy()) } else { format!("{} items", d.pairs.len()) };
        self.toast = None;
        self.undo_toast = Some(UndoToast { text: format!("{verb} {what} to {folder}"), at: Instant::now(), depth: self.undo.len() });
    }

    pub fn undo(&mut self) {
        self.undo_toast = None;
        let Some(r) = self.undo.pop() else { self.toast("Nothing to undo."); return };
        let kind = match &r {
            UndoRec::Rename { from, to } => ops::Kind::Rename { path: to.clone(), new_name: from.file_name().unwrap_or_default().to_string_lossy().into_owned() },
            UndoRec::RenameAll { pairs } => ops::Kind::RenameAll { pairs: pairs.iter().map(|(a, b)| (b.clone(), a.clone())).collect() },
            UndoRec::Move { pairs } => ops::Kind::MoveTo { pairs: pairs.iter().map(|(a, b)| (b.clone(), a.clone())).collect() },
            UndoRec::Copy { pairs } => ops::Kind::Recycle { paths: pairs.iter().map(|x| x.1.clone()).collect() },
            UndoRec::NewFolder { path } => ops::Kind::Recycle { paths: vec![path.clone()] },
            UndoRec::Shortcuts { made, .. } => ops::Kind::Recycle { paths: made.clone() },
            UndoRec::Recycle { originals, since } => {
                let items: Vec<(PathBuf, PathBuf)> = shell::recycle::find_deleted(originals, *since).into_iter().map(|i| (i.r_path, i.original)).collect();
                if items.is_empty() { self.toast("Those items aren't in the Recycle Bin any more."); return; }
                ops::Kind::Restore { items }
            }
        };
        self.ops.start(self.hwnd, kind, ops::Tag::Undo(r));
    }

    pub fn redo(&mut self) {
        let Some(r) = self.redo.pop() else { self.toast("Nothing to redo."); return };
        let kind = match &r {
            UndoRec::Rename { from, to } => ops::Kind::Rename { path: from.clone(), new_name: to.file_name().unwrap_or_default().to_string_lossy().into_owned() },
            UndoRec::RenameAll { pairs } => ops::Kind::RenameAll { pairs: pairs.clone() },
            UndoRec::Move { pairs } => ops::Kind::MoveTo { pairs: pairs.clone() },
            UndoRec::Copy { pairs } => ops::Kind::CopyTo { pairs: pairs.clone() },
            UndoRec::NewFolder { path } => ops::Kind::NewFolder { dir: path.parent().unwrap_or(Path::new("")).to_path_buf(), name: path.file_name().unwrap_or_default().to_string_lossy().into_owned() },
            UndoRec::Shortcuts { src, dst, .. } => ops::Kind::Shortcuts { src: src.clone(), dst: dst.clone() },
            UndoRec::Recycle { originals, .. } => ops::Kind::Recycle { paths: originals.clone() },
        };
        self.ops.start(self.hwnd, kind, ops::Tag::Redo);
    }

    // ---------------------------------------------------------------- zip

    /// Pack the selection next to it, as .zip or .rar (with WinRAR's packer where it is installed, it packs tighter).
    pub fn compress(&mut self, rar: bool) {
        let p = self.pane();
        let paths = p.selected_paths();
        let Some(dir) = paths.first().and_then(|x| x.parent()).map(Path::to_path_buf) else { return };
        if self.zip.is_some() { self.toast(ONE_JOB); return; }
        let base = if paths.len() == 1 {
            let n = paths[0].file_name().unwrap_or_default().to_string_lossy().into_owned();
            if paths[0].is_dir() { n } else { n.rsplit_once('.').map(|x| x.0.to_string()).unwrap_or(n) }
        } else { p.loc.path().map(folder_title).unwrap_or_else(|| "Archive".into()) };
        let dest = fs::unique_name(&dir, &format!("{base}.{}", if rar { "rar" } else { "zip" }));
        let name = file_name(&dest);
        let label = format!("Compressing to {name}");
        if rar {
            self.start_zip(label, dest.clone(), None, move |prog| match fs::rar::packer() {
                Some(exe) => fs::rar::create(&exe, &paths, &dest, prog),
                None => fs::rar_pack::create(&paths, &dest, prog),
            }.map(said).map_err(|e| prefix("Couldn't create the RAR", e)));
        } else {
            self.start_zip(label, dest.clone(), None, move |prog| {
                fs::zip::create(&paths, &dest, prog).map(|_| said(format!("Created {name}"))).map_err(|e| Fail::Text(format!("Couldn't create the ZIP: {e}")))
            });
        }
    }

    pub fn extract(&mut self) {
        let p = self.pane();
        if let Some(a) = p.archive.clone() { self.extract_archive(a); return; }
        let Some(archive) = p.selected_paths().into_iter().find(|x| archive::is_archive(x)) else { return };
        self.extract_archive(archive);
    }

    /// Unpack `archive` into a new folder next to it. One that needs a password asks for it.
    pub fn extract_archive(&mut self, archive: PathBuf) {
        if self.zip.is_some() { self.toast(ONE_JOB); return; }
        let dir = archive::home(&archive);
        let job = Some(Job::All(archive.clone()));
        let dest = fs::unique_name(&dir, &archive::stem(&archive));
        let label = format!("Extracting {}", file_name(&archive));
        if !archive::is_zip(&archive) {
            let password = archive::password(&archive);
            let extract = if archive::is_rar(&archive) { fs::rar::extract } else { fs::unpack::extract };
            self.start_zip(label, dest.clone(), job, move |prog| {
                extract(&archive, &dest, password.as_deref(), prog).map(said).map_err(|e| prefix("Couldn't extract", e))
            });
        } else {
            self.start_zip(label, dest.clone(), job, move |prog| {
                fs::zip::extract(&archive, &dest, prog).map(|n| said(format!("Extracted {n} file{} to {}", if n == 1 { "" } else { "s" }, file_name(&dest))))
                    .map_err(|e| Fail::Text(format!("Couldn't extract: {e}")))
            });
        }
    }

    fn start_zip(&mut self, label: String, dest: PathBuf, job: Option<Job>, f: impl FnOnce(&Arc<fs::zip::Progress>) -> JobResult + Send + 'static) {
        let prog = Arc::new(fs::zip::Progress::default());
        let done = Arc::new(Mutex::new(None));
        let (p2, d2) = (prog.clone(), done.clone());
        let _ = std::thread::Builder::new().name("zip".into()).stack_size(8 << 20).spawn(move || {
            crate::power::background_thread();
            let r = f(&p2);
            *d2.lock().unwrap() = Some(r);
            crate::wake();
        });
        self.zip = Some(ZipJob { label, prog, done, dest, job, started: Instant::now() });
    }

    // ---------------------------------------------------------------- inside an archive

    /// Actions that mean something else inside an archive. True = dealt with here.
    fn run_inside(&mut self, id: &str) -> bool {
        const READ_ONLY: &str = "Files inside an archive can't be changed here.";
        match id {
            "copy" => self.take_selected(To::Clipboard),
            "open" => {
                let p = self.pane();
                let sel = p.selected();
                if sel.len() == 1 { self.open_entry(sel[0], false); return true; }
                let files: Vec<PathBuf> = sel.into_iter().filter(|&i| !p.shown()[i as usize].is_dir()).take(16).map(|i| p.path_of(i)).collect();
                if !files.is_empty() { self.open_inside(&files); }
            }
            "cut" => self.toast(format!("{READ_ONLY} Use Copy instead.")),
            "rename" | "delete" | "delete_perm" => self.toast(format!("{READ_ONLY} Extract it first.")),
            "new_folder" | "paste" => self.toast("Files can't be added to an archive here. Extract it first."),
            "properties" => self.toast("Copy or extract the files first to see their properties."),
            _ => return false,
        }
        true
    }

    /// Open files of the archive on screen with their apps, archives in it like folders.
    fn open_inside(&mut self, files: &[PathBuf]) {
        // started alone in a temp folder, most of these would miss the files next to them
        const PROGRAMS: &[&str] = &["exe", "com", "scr", "bat", "cmd", "msi", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "jar", "appx", "msix"];
        let Some(a) = self.pane().archive.clone() else { return };
        let inner = inner_paths(&a, files);
        let ext = files[0].extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if files.len() == 1 && archive::is_archive(&files[0]) { self.take(a, inner, To::Enter); }
        else if files.len() == 1 && PROGRAMS.contains(&ext.as_str()) {
            let dir = inner[0].parent().map(Path::to_path_buf).unwrap_or_default();
            let name = PathBuf::from(file_name(&files[0]));
            // the unpacked folder has the name of the one in the archive; its root has none
            let prog = if dir.as_os_str().is_empty() { name } else { PathBuf::from(file_name(&dir)).join(name) };
            self.take(a, vec![dir], To::Run(prog));
        }
        else { self.take(a, inner, To::Open); }
    }

    /// Unpack the selection into the folder the archive is in.
    pub fn extract_selected(&mut self) {
        let Some(a) = &self.pane().archive else { return };
        let dir = archive::home(a);
        self.take_selected(To::Folder(dir, false));
    }

    /// Unpack the selection of the archive on screen for `to`.
    pub fn take_selected(&mut self, to: To) {
        let p = self.pane();
        let Some(a) = p.archive.clone() else { return };
        let inner = inner_paths(&a, &p.selected_paths());
        if !inner.is_empty() { self.take(a, inner, to); }
    }

    /// Unpack `inner` from `archive`; `taken` goes on when that is done.
    pub fn take(&mut self, archive: PathBuf, inner: Vec<PathBuf>, to: To) {
        if self.zip.is_some() { self.toast(ONE_JOB); return; }
        let what = match &to { To::Run(p) => file_name(p), _ => names(&inner) };
        let label = match &to { To::Open | To::OpenWith | To::Enter | To::Run(_) => format!("Opening {what}"), To::Clipboard => format!("Copying {what}"), _ => format!("Extracting {what}") };
        let job = Job::Take { archive: archive.clone(), inner: inner.clone(), to: to.clone() };
        let dest = match &to { To::Folder(d, _) => d.clone(), _ => PathBuf::new() };
        self.start_zip(label, dest, Some(job), move |prog| {
            let oops = |e: std::io::Error| Fail::Text(format!("There's no room for temporary files: {e}"));
            let temp = !matches!(to, To::Folder(..));
            let dir = match &to { To::Folder(d, _) => d.clone(), _ => archive::temp(matches!(to, To::Run(_))).map_err(oops)? };
            let r = archive::take(&archive, &inner, &dir, prog);
            if r.is_err() && temp { archive::wipe(&dir); }
            let t = r.map_err(|e| prefix(&format!("Couldn't get {what}"), e))?;
            if to == To::Open || to == To::OpenWith { for f in &t.tops { archive::set_read_only(f, true); } }
            let files = match &to { To::Run(p) => vec![dir.join(p)], _ => t.tops };
            Ok((t.note, files))
        });
    }

    /// Files came out of an archive: do what they were wanted for.
    fn taken(&mut self, archive: PathBuf, inner: Vec<PathBuf>, to: To, files: Vec<PathBuf>, note: String) {
        let from: Vec<PathBuf> = inner.iter().map(|p| archive.join(p)).collect();
        match to {
            To::Folder(dir, _) => {
                let n = files.len();
                let what = if n == 1 { format!("'{}'", file_name(&files[0])) } else { format!("{n} items") };
                self.undo.push(UndoRec::Copy { pairs: files.iter().map(|f| (archive.join(file_name(f)), f.clone())).collect() });
                if self.undo.len() > 100 { self.undo.remove(0); }
                self.redo.clear();
                for t in &mut self.tabs { for p in &mut t.panes {
                    if p.search.is_none() && p.folder() == Some(dir.as_path()) { p.pending_select = files.iter().map(|f| name_key(f)).collect(); p.refresh(); }
                } }
                self.toast = None;
                self.undo_toast = Some(UndoToast { text: format!("Extracted {what} to {}{note}", folder_title(&dir)), at: Instant::now(), depth: self.undo.len() });
            }
            To::Open => { for f in files { shell::open(self.hwnd, f); } self.toast("Opened a read-only copy. To change the file, copy it out of the archive first."); }
            To::OpenWith => if let Some(f) = files.into_iter().next() { shell::open_with(self.hwnd, f); },
            To::Run(_) => for f in files { shell::open(self.hwnd, f); },
            To::Clipboard => {
                let n = files.len();
                if shell::clip::set_files(self.hwnd, &files, false) { self.toast(format!("Copied {n} item{}{note}", if n == 1 { "" } else { "s" })); }
                else { self.toast("The clipboard is in use by another app. Try again."); }
            }
            To::Drag => {
                self.drag_ready = Some(DragReady { stamp: archive::stamp(&archive), archive, inner, files });
                if self.drag.is_none() { self.toast("Ready. Drag it out again."); }
            }
            To::Enter => if let (Some(f), Some(from)) = (files.into_iter().next(), from.into_iter().next()) {
                archive::set_origin(f.clone(), from, archive);
                self.open_location(Loc::Folder(f));
            },
        }
    }

    fn ask_password(&mut self, job: Job, wrong: bool) {
        self.menu = None;
        if wrong { archive::set_password(job.archive(), None); }
        self.password = Some(PasswordBox { job, text: String::new(), wrong, show: false, focus: true });
    }

    /// The password box was answered: go on with what needed it.
    pub fn use_password(&mut self, b: PasswordBox) {
        let a = b.job.archive().to_path_buf();
        archive::set_password(&a, Some(b.text));
        match b.job {
            Job::All(a) => self.extract_archive(a),
            Job::Take { archive, inner, to } => self.take(archive, inner, to),
            Job::Browse(_) => {}
        }
        for t in &mut self.tabs { for p in &mut t.panes { if p.locked && p.archive.as_ref() == Some(&a) { p.refresh(); } } }
    }

    // ---------------------------------------------------------------- sibling apps

    pub fn launch(&mut self, stem: &str, args: Vec<String>) {
        if let Err(e) = shell::launch(stem, &args) { self.toast(e); }
    }

    pub fn pin(&mut self, path: PathBuf) {
        if !self.settings.pinned.contains(&path) { self.settings.pinned.push(path); self.save_settings(); self.toast("Pinned to the sidebar"); }
    }

    pub fn unpin(&mut self, path: &Path) {
        self.settings.pinned.retain(|p| p != path);
        self.save_settings();
    }

    /// Remember the folder for "Open last folder" at startup.
    pub fn remember_folder(&mut self) {
        // for an archive the folder it is in
        let p = self.pane();
        let f = match &p.archive { Some(a) => Some(archive::home(a)), None => p.loc.path().map(Path::to_path_buf) };
        if f.is_some() && f != self.settings.last_folder { self.settings.last_folder = f; }
    }
}

/// Where tab `i` ends up when tab `from` is moved to `to`.
fn tab_after_move(i: usize, from: usize, to: usize) -> usize {
    if i == from { to } else if from < i && i <= to { i - 1 } else if to <= i && i < from { i + 1 } else { i }
}

pub fn start_loc_of(s: &Settings) -> Loc {
    match s.startup {
        crate::settings::Startup::Home => Loc::Home,
        crate::settings::Startup::LastFolder => s.last_folder.clone().map(Loc::Folder).unwrap_or(Loc::Home),
        crate::settings::Startup::Folder => s.startup_folder.clone().map(Loc::Folder).unwrap_or(Loc::Home),
    }
}

pub fn kind_of_path(p: &Path) -> Kind {
    if archive::is_archive(p) { return Kind::Archive; }
    fs::kind_of_ext(&p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp folder: 3 files on top, 8 matching files in a subfolder. Removed on drop.
    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("galaxy-files-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("sub")).unwrap();
            for n in ["cat 1.txt", "cat 2.txt", "dog.txt"] { std::fs::write(d.join(n), n).unwrap(); }
            for n in 0..8 { std::fs::write(d.join("sub").join(format!("cat s{n}.txt")), "x").unwrap(); }
            Dir(d)
        }
    }
    impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    fn settle(p: &mut Pane, s: &Settings) {
        let t = Instant::now();
        loop {
            p.poll();
            p.rebuild_view_if_needed(s);
            if !p.busy() && !p.view_dirty { return; }
            assert!(t.elapsed() < Duration::from_secs(20), "pane never settled");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What drawing does with a pane: every visible row must have its entry, path and selection.
    fn draw(p: &Pane) { for &i in &p.view { let _ = (&p.shown()[i as usize], p.path_of(i), p.sel[i as usize]); } }

    fn pos_of(p: &Pane, name: &str) -> usize { p.view.iter().position(|&i| &*p.shown()[i as usize].name == name).unwrap() }

    fn open(d: &Dir) -> (Pane, Settings) {
        let s = Settings::default();
        let mut p = Pane::new(Loc::Folder(d.0.clone()), &s);
        settle(&mut p, &s);
        (p, s)
    }

    #[test]
    fn search_starts_and_stops_mid_frame() {
        let d = Dir::new("midframe");
        let (mut p, s) = open(&d);
        // Enter in the search box is handled before the files are drawn in the same frame
        p.start_search("cat", false);
        draw(&p);
        settle(&mut p, &s);
        assert_eq!(p.view.len(), 10);
        p.stop_search();
        draw(&p);
        settle(&mut p, &s);
        assert_eq!(p.view.len(), 4);
    }

    #[test]
    fn refresh_while_searching() {
        let d = Dir::new("f5");
        let (mut p, s) = open(&d);
        p.start_search("cat", false);
        settle(&mut p, &s);
        p.move_cursor(9, false, false);
        p.refresh();
        settle(&mut p, &s);
        draw(&p);
        assert_eq!(p.view.len(), 10);
    }

    #[test]
    fn extra_copies_leave_one_of_each() {
        let d = Dir::new("copies");
        for (f, t) in [("a.bin", "same"), ("b.bin", "same"), ("sub/c.bin", "same"), ("x.bin", "other"), ("y.bin", "other")] { std::fs::write(d.0.join(f), t.repeat(9)).unwrap(); }
        let s = Settings::default();
        let mut p = Pane::new(Loc::Folder(d.0.clone()), &s);
        settle(&mut p, &s);
        p.start_scan(Scan::Copies, false);
        settle(&mut p, &s);
        draw(&p);
        p.select_extra();
        let gone = p.selected_paths();
        let all: Vec<PathBuf> = p.view.iter().map(|&i| p.path_of(i)).collect();
        // one of each stays, also with another order on screen
        let same: Vec<_> = all.iter().filter(|f| std::fs::read_to_string(f).unwrap().starts_with("same")).collect();
        assert_eq!(same.len(), 3);
        assert_eq!(same.iter().filter(|f| gone.contains(f)).count(), 2);
        p.search.as_mut().unwrap().as_found = false;
        p.view_dirty = true;
        p.rebuild_view(&s);
        p.select_extra();
        assert_eq!(p.selected_paths().len(), gone.len());
        // after deleting them, none of the rest is extra
        p.update_search(&gone, &[]);
        settle(&mut p, &s);
        assert_eq!(p.extra_size().0, 0);
        p.stop_search();
        settle(&mut p, &s);
        draw(&p);
    }

    #[test]
    fn rename_follows_its_file_when_the_folder_changes() {
        let d = Dir::new("rename");
        let (mut p, s) = open(&d);
        let i = p.view[pos_of(&p, "dog.txt")];
        p.rename = Some(Rename { idx: i, text: "wolf.txt".into(), fresh: false, focus: false, error: None });
        for n in 0..5 { std::fs::write(d.0.join(format!("aaa {n}.txt")), "x").unwrap(); }
        p.refresh();
        settle(&mut p, &s);
        let r = p.rename.as_ref().expect("still renaming");
        assert_eq!(p.path_of(r.idx).file_name().unwrap(), "dog.txt");
        assert_eq!(r.text, "wolf.txt");
        std::fs::remove_file(d.0.join("dog.txt")).unwrap();
        p.refresh();
        settle(&mut p, &s);
        assert!(p.rename.is_none(), "the file is gone");
    }

    #[test]
    fn search_results_follow_our_own_changes() {
        let d = Dir::new("results");
        let (mut p, s) = open(&d);
        p.start_search("cat", false);
        settle(&mut p, &s);
        p.move_cursor(pos_of(&p, "cat 2.txt"), false, false);
        p.update_search(&[d.0.join("cat 1.txt")], &[(d.0.join("cat 2.txt"), d.0.join("cat two.txt"))]);
        draw(&p);
        settle(&mut p, &s);
        assert_eq!(p.view.len(), 9);
        assert_eq!(p.selected_paths(), [d.0.join("cat two.txt")]);
        // a deleted folder takes the results inside it along
        p.update_search(&[d.0.join("sub")], &[]);
        settle(&mut p, &s);
        assert_eq!(p.view.len(), 1);
    }

    #[test]
    fn places_survive_a_shorter_list() {
        let d = Dir::new("anchor");
        for n in 0..30 { std::fs::write(d.0.join(format!("file {n:02}.txt")), "x").unwrap(); }
        let (mut p, s) = open(&d);
        // the last file is selected, then the filter leaves only three: Shift+Up used to crash here
        p.select_only(p.view.len() - 1);
        assert_eq!(p.selected_paths(), [d.0.join("file 29.txt")]);
        p.filter = "cat".into();
        p.view_dirty = true;
        settle(&mut p, &s);
        assert_eq!(p.sel_count(), 0, "a file that isn't shown must not stay selected");
        p.move_cursor(0, true, false);
        assert_eq!(p.sel_count(), 1);
        p.filter.clear();
        p.view_dirty = true;
        settle(&mut p, &s);
        // files disappear below the anchor
        p.select_only(p.view.len() - 1);
        for n in 10..30 { std::fs::remove_file(d.0.join(format!("file {n:02}.txt"))).unwrap(); }
        p.refresh();
        settle(&mut p, &s);
        p.move_cursor(p.view.len() - 1, true, false);
        draw(&p);
        // a name that never turns up while the list gets shorter
        p.select_only(p.view.len() - 1);
        p.pending_select = vec!["nobody".into()];
        p.filter = "dog".into();
        p.view_dirty = true;
        settle(&mut p, &s);
        assert!(p.cursor.is_none_or(|c| c < p.view.len()));
    }

    #[test]
    fn a_change_during_a_refresh_isnt_lost() {
        let d = Dir::new("again");
        let (mut p, s) = open(&d);
        p.refresh();
        std::fs::write(d.0.join("late.txt"), "x").unwrap();
        for _ in 0..5 { p.refresh(); }
        settle(&mut p, &s);
        assert_eq!(p.view.iter().filter(|&&i| &*p.shown()[i as usize].name == "late.txt").count(), 1);
        assert!(!p.again);
    }

    #[test]
    fn same_name_twice_in_the_bin() {
        let item = |r: &str| shell::recycle::Item { original: r"C:\x\a.txt".into(), r_path: PathBuf::from(r"C:\$Recycle.Bin\S-1").join(r), size: 1, deleted: 1, is_dir: false };
        let (dirs, entries) = shell::recycle::entries(&[item("$R1.txt"), item("$R2.txt")]);
        let s = Settings::default();
        let mut p = Pane::new(Loc::Home, &s);
        (p.loc, p.dirs, p.entries, p.sel, p.view_dirty) = (Loc::Recycle, dirs, entries, vec![false, true], true);
        p.rebuild_view(&s);
        let keep = p.selected_names();
        p.clear_sel();
        p.pending_select = keep;
        p.rebuild_view(&s);
        assert_eq!(p.selected_paths(), [PathBuf::from(r"C:\$Recycle.Bin\S-1\$R2.txt")]);
    }

    #[test]
    fn moving_a_tab_keeps_the_active_one() {
        for n in 1..6 { for from in 0..n { for to in 0..n { for i in 0..n {
            let mut v: Vec<usize> = (0..n).collect();
            let t = v.remove(from);
            v.insert(to, t);
            assert_eq!(v[tab_after_move(i, from, to)], i);
        } } } }
    }
}
