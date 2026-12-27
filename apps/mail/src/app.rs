//! Application state and user-level actions (shared by buttons, swipes, shortcuts and the tray).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;

use crate::keymap::Keymap;
use crate::mail::account::{Account, OAuthClients, GOOGLE_SECRET_TARGET};
use crate::mail::store::{Db, FolderRow, Msg, Scope};
use crate::mail::sync::{Engine, Event, Status, SyncConfig};
use crate::mail::{creds, mime, oauth, util};
use crate::sys::{self, Siblings};
use crate::ui::{compose::Compose, reader::Open, settings::SettingsState};

/// Window material, like Windows 11's own apps (suite-wide, in suite.json).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Backdrop { #[default] Solid, Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.62, Backdrop::Acrylic => 0.5 } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum RemoteImages { #[default] Ask, Always, Never }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Swipe { Archive, Delete, ReadUnread, Flag, Nothing }

impl Swipe {
    pub const ALL: [Swipe; 5] = [Swipe::Archive, Swipe::Delete, Swipe::ReadUnread, Swipe::Flag, Swipe::Nothing];
    pub fn name(self) -> &'static str {
        match self { Swipe::Archive => "Archive", Swipe::Delete => "Delete", Swipe::ReadUnread => "Read / unread", Swipe::Flag => "Flag", Swipe::Nothing => "Nothing" }
    }
}

/// %LOCALAPPDATA%\GalaxyStudio\Mail\settings.json — never contains passwords or tokens.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub accounts: Vec<Account>,
    pub google_client_id: String,
    pub microsoft_client_id: String,
    pub interval_min: u32,
    pub push: bool,
    pub initial: u32,
    pub prefetch: u32,
    pub cache_mb: u32,
    pub notify: bool,
    pub notify_preview: bool,
    pub notify_sound: bool,
    /// Closing the window keeps Cosmos Mail in the tray (push + notifications keep working).
    pub tray: bool,
    pub remote_images: RemoteImages,
    pub trusted_senders: BTreeSet<String>,
    pub conversations: bool,
    pub mark_read_on_open: bool,
    pub swipe_left: Swipe,
    pub swipe_right: Swipe,
    pub keys: BTreeMap<String, Vec<String>>,
    pub list_width: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            accounts: Vec::new(), google_client_id: String::new(), microsoft_client_id: String::new(),
            interval_min: 15, push: true, initial: 1000, prefetch: 40, cache_mb: 512,
            notify: true, notify_preview: true, notify_sound: true, tray: true,
            remote_images: RemoteImages::Ask, trusted_senders: BTreeSet::new(), conversations: true, mark_read_on_open: true,
            swipe_left: Swipe::Delete, swipe_right: Swipe::Archive, keys: BTreeMap::new(), list_width: 420.0,
        }
    }
}

impl Settings {
    fn path() -> PathBuf { crate::mail::data_dir().join("settings.json") }
    /// Err = the file is there but can't be read: starting without it would lose the accounts at the next save.
    pub fn load() -> Result<Self, String> {
        let path = Self::path();
        let v = match sys::read_json(&path) {
            Ok(None) => return Ok(Self::default()),
            Ok(Some(v)) => v,
            Err(false) => return Err(format!("The settings can't be read right now:\n{}", path.display())),
            Err(true) => serde_json::Value::Null,
        };
        if let Ok(s) = serde_json::from_value(v.clone()) { return Ok(s); }
        // damaged: keep the file for a look, and every single setting that still makes sense
        crate::log::write("settings.json is damaged, saved as settings.damaged.json");
        let _ = std::fs::rename(&path, path.with_extension("damaged.json"));
        let mut good = serde_json::Map::new();
        for (k, x) in v.as_object().into_iter().flatten() {
            let one = serde_json::Value::Object([(k.clone(), x.clone())].into_iter().collect());
            if serde_json::from_value::<Settings>(one).is_ok() { good.insert(k.clone(), x.clone()); }
        }
        let s: Settings = serde_json::from_value(serde_json::Value::Object(good)).unwrap_or_default();
        s.save();
        Ok(s)
    }
    pub fn save(&self) {
        let r = serde_json::to_vec_pretty(self).map_err(std::io::Error::from).and_then(|b| sys::replace_file(&Self::path(), &b));
        if let Err(e) = r { crate::log::write(&format!("settings not saved: {e}")); }
    }
    pub fn sync_config(&self) -> SyncConfig {
        SyncConfig { interval_min: self.interval_min, push: self.push, initial: self.initial, prefetch: self.prefetch, cache_mb: self.cache_mb }
    }
    pub fn clients(&self) -> OAuthClients {
        OAuthClients {
            google: oauth::Client { id: self.google_client_id.clone(), secret: creds::load(GOOGLE_SECRET_TARGET) },
            microsoft: oauth::Client { id: self.microsoft_client_id.clone(), secret: None },
        }
    }
}

fn suite_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("suite.json")
}

/// Suite-wide look: `%LOCALAPPDATA%\GalaxyStudio\suite.json` = {"backdrop", "palette"}. None = not readable right now.
pub fn load_look() -> Option<(Backdrop, usize)> {
    let v = sys::read_json(&suite_path()).ok()?.unwrap_or_default();
    let backdrop = v.get("backdrop").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
    let palette = v.get("palette").and_then(|p| p.as_str()).and_then(|n| crate::ui::PALETTE_NAMES.iter().position(|x| *x == n)).unwrap_or(crate::ui::DEFAULT_PALETTE);
    Some((backdrop, palette))
}

pub fn save_look(b: Backdrop, palette: usize) {
    let p = suite_path();
    // the other apps keep their settings in here, too: better not save than lose those
    let mut v = match sys::read_json(&p) { Ok(v) => v.unwrap_or_default(), Err(true) => serde_json::Value::Null, Err(false) => return };
    if !v.is_object() { v = serde_json::json!({}); }
    v["backdrop"] = serde_json::json!(b.name());
    v["palette"] = serde_json::json!(crate::ui::PALETTE_NAMES[palette.min(crate::ui::PALETTE_NAMES.len() - 1)]);
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = sys::replace_file(&p, &b); }
}

/// One line of the message list: a conversation (or a single message with conversations off).
#[derive(Clone)]
pub struct Row {
    pub key: String,
    pub latest: Msg,
    /// Messages of this conversation in the current view (newest first).
    pub ids: Vec<i64>,
    pub unread: usize,
    pub flagged: bool,
    pub attach: bool,
    /// "Anna, me, Tom" for conversations.
    pub people: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ListFilter { #[default] All, Unread, Flagged }

pub enum ToastAction { Undo { ops: Vec<i64>, ids: Vec<i64> }, Reveal(PathBuf), Outbox }

pub struct Toast { pub text: String, pub at: Instant, pub action: Option<(String, ToastAction)> }

pub enum Confirm { DeleteForever(Vec<Msg>), RemoveAccount(String), /** The folder's name and what is deleted. */ EmptyFolder(String, Vec<Msg>) }

pub struct App {
    /// Cosmos Update: chip, Updates card, install on exit.
    pub upd: galaxy_update::ui::Updater,
    pub hwnd: HWND,
    pub s: Settings,
    pub keymap: Keymap,
    pub db: Db,
    pub engine: Engine,
    pub images: crate::images::Loader,
    pub backdrop: Backdrop,
    pub palette: usize,
    pub translucent_ok: bool,
    pub scope: Scope,
    pub filter: ListFilter,
    pub folders: Vec<FolderRow>,
    pub counts: HashMap<i64, (u32, u32)>,
    pub outbox: (usize, usize),
    pub show_outbox: bool,
    pub rows: Vec<Row>,
    /// Bumped on every reload of `rows`; the cached list layout follows it.
    pub rows_stamp: u64,
    pub layout: crate::ui::list::Layout,
    pub list_dirty: bool,
    pub folders_dirty: bool,
    pub list_limit: usize,
    pub search: String,
    pub search_on: bool,
    pub server_hits: Option<Vec<i64>>,
    pub search_token: u64,
    /// Mailboxes that haven't answered the server search yet.
    pub server_searching: usize,
    pub selected: HashSet<String>,
    /// Row key with keyboard focus (also the open conversation).
    pub cursor: Option<String>,
    /// Its place in the list. The row itself may have left it (read, with "Unread" shown): the next one is there now.
    cursor_at: Option<usize>,
    /// What the rows were read for.
    rows_of: (Scope, ListFilter, bool),
    pub open: Option<Open>,
    pub compose: Option<Box<Compose>>,
    pub settings: Option<SettingsState>,
    pub toast: Option<Toast>,
    pub confirm: Option<Confirm>,
    pub move_ids: Option<Vec<Msg>>,
    pub siblings: Siblings,
    pub perf_hud: bool,
    pub perf: Option<crate::perf::Perf>,
    pub hud: (f32, f32, f32),
    pub metered: bool,
    pub focus_search: bool,
    pub narrow: bool,
    pub drawer_docked: bool,
    pub drawer: bool,
    pub visible: bool,
    pub quit: bool,
    /// Tray icon right-click: our menu at the window's bottom corner.
    pub tray_menu: bool,
    pub hide_request: bool,
    /// When to send moved mails off (after the undo time), and for which accounts.
    pub kick_at: Option<(Instant, BTreeSet<String>)>,
    pub key_listen: Option<&'static str>,
    pub status: HashMap<String, Status>,
    pub open_started: Option<(Instant, i64, bool)>,
    pub expanded_more: HashSet<String>,
    /// (folder, uid): row ids are given out again after a mail is gone.
    notified: HashSet<(i64, u32)>,
}

impl App {
    pub fn new(hwnd: HWND, wake: Arc<dyn Fn() + Send + Sync>, perf: Option<crate::perf::Perf>) -> Result<App, String> {
        let s = Settings::load()?;
        let (db, reset) = Db::open_or_reset(&crate::mail::store::db_path())?;
        let w2 = wake.clone();
        let mut engine = Engine::new(s.sync_config(), s.clients(), move || w2());
        let metered = sys::metered();
        engine.shared.metered.store(metered, std::sync::atomic::Ordering::Relaxed);
        engine.set_accounts(&s.accounts);
        let (backdrop, palette) = load_look().unwrap_or_default();
        let keymap = Keymap::from_overrides(&s.keys);
        let mut app = App {
            hwnd, keymap, db, engine, images: crate::images::Loader::new(wake), backdrop, palette, translucent_ok: false,
            scope: Scope::Unified, filter: ListFilter::All, folders: Vec::new(), counts: HashMap::new(),
            outbox: (0, 0), show_outbox: false, rows: Vec::new(), rows_stamp: 0, layout: Default::default(), list_dirty: true, folders_dirty: true, list_limit: 2000,
            search: String::new(), search_on: false, server_hits: None, search_token: 0, server_searching: 0,
            selected: HashSet::new(), cursor: None, cursor_at: None, rows_of: (Scope::Unified, ListFilter::All, false), open: None, compose: None, settings: None, toast: None, confirm: None, move_ids: None,
            siblings: Siblings::detect(), perf_hud: false, perf, hud: (0.0, 0.0, 0.0), metered, focus_search: false, narrow: false, drawer_docked: true, drawer: false,
            upd: galaxy_update::ui::Updater::new("Mail", env!("CARGO_PKG_VERSION")),
            visible: true, quit: false, tray_menu: false, hide_request: false, kick_at: None, key_listen: None, status: HashMap::new(), open_started: None,
            expanded_more: HashSet::new(), notified: HashSet::new(), s,
        };
        if app.s.accounts.is_empty() { app.settings = Some(SettingsState::add_account()); }
        if reset { app.toast("The downloaded mail was damaged and is being fetched again."); }
        Ok(app)
    }

    pub fn save_settings(&mut self) {
        self.s.keys = self.keymap.overrides();
        self.s.save();
    }

    /// Settings that the engine uses changed (sync, accounts, sign-in apps).
    pub fn apply_engine_settings(&mut self, restart: bool) {
        *self.engine.shared.cfg.write().unwrap() = self.s.sync_config();
        *self.engine.shared.clients.write().unwrap() = self.s.clients();
        if restart { self.engine.restart(&self.s.accounts); } else { self.engine.set_accounts(&self.s.accounts); }
        self.save_settings();
        self.folders_dirty = true;
        self.list_dirty = true;
    }

    pub fn toast(&mut self, text: impl Into<String>) { self.toast = Some(Toast { text: text.into(), at: Instant::now(), action: None }); }
    pub fn toast_action(&mut self, text: impl Into<String>, label: &str, a: ToastAction) {
        self.toast = Some(Toast { text: text.into(), at: Instant::now(), action: Some((label.into(), a)) });
    }

    pub fn account(&self, id: &str) -> Option<&Account> { self.s.accounts.iter().find(|a| a.id == id) }

    pub fn account_color(&self, id: &str) -> egui::Color32 {
        self.account(id).map(|a| egui::Color32::from_rgb(a.color[0], a.color[1], a.color[2])).unwrap_or(crate::ui::accent())
    }

    pub fn folder(&self, id: i64) -> Option<&FolderRow> { self.folders.iter().find(|f| f.id == id) }

    pub fn role_folder(&self, account: &str, role: &str) -> Option<&FolderRow> {
        self.folders.iter().filter(|f| f.account == account && f.role == role).min_by_key(|f| f.path.len())
    }

    /// The folder a scope shows when it is a single folder.
    pub fn scope_folder(&self) -> Option<&FolderRow> { if let Scope::Folder(id) = self.scope { self.folder(id) } else { None } }

    pub fn scope_title(&self) -> String {
        if self.show_outbox { return "Outbox".into(); }
        match self.scope {
            Scope::Unified => if self.s.accounts.len() > 1 { "All inboxes".into() } else { "Inbox".into() },
            Scope::Flagged => "Flagged".into(),
            Scope::Folder(id) => self.folder(id).map(folder_label).unwrap_or_else(|| "Folder".into()),
        }
    }

    pub fn total_unread(&self) -> u32 {
        self.folders.iter().filter(|f| f.role == "inbox").map(|f| self.counts.get(&f.id).map(|c| c.0).unwrap_or(0)).sum()
    }

    /// The text in the search box changed: answers to the old one don't count any more.
    pub fn search_changed(&mut self) {
        self.search_on = !self.search.trim().is_empty();
        self.server_hits = None;
        self.server_searching = 0;
        self.search_token += 1;
        self.list_dirty = true;
    }

    pub fn set_scope(&mut self, s: Scope) {
        self.scope = s;
        self.show_outbox = false;
        self.selected.clear();
        self.search.clear();
        self.search_changed();
        self.list_limit = 2000;
        self.drawer = false;
        if let Scope::Folder(id) = s
            && let Some(f) = self.folder(id).cloned() { self.engine.sync_folder(&f); }
    }

    // ---------------------------------------------------------------- engine events

    /// Drain engine events (also runs while the window is hidden, for notifications).
    pub fn pump(&mut self) {
        while let Ok(e) = self.engine.events.try_recv() {
            match e {
                Event::Changed => { self.list_dirty = true; self.folders_dirty = true; }
                Event::Body(id) => { if let Some(o) = &mut self.open { o.body_ready(id, &self.db); } }
                Event::BodyFailed(id, err) => { if let Some(o) = &mut self.open { o.body_failed(id, err); } }
                Event::NewMail(ids) => self.notify_new(ids),
                Event::Search { token, ids, error } => {
                    if token == self.search_token {
                        // (one answer per account)
                        self.server_searching = self.server_searching.saturating_sub(1);
                        match error {
                            Some(e) => self.toast(format!("Server search failed: {e}")),
                            None => self.server_hits.get_or_insert_default().extend(ids),
                        }
                        self.list_dirty = true;
                    }
                }
                Event::Notice(t) => self.toast(t),
                Event::Sent { subject, warnings } => {
                    if warnings.is_empty() { self.toast(format!("Sent: {}", if subject.is_empty() { "(no subject)" } else { &subject })); }
                    else { self.toast(format!("Sent, but some recipients were refused:\n{}", warnings.join("\n"))); }
                }
                Event::SendFailed { subject, error, permanent } => {
                    let what = if permanent { "Couldn't send" } else { "Not sent yet (will retry)" };
                    self.toast_action(format!("{what}: {subject}\n{error}"), "Outbox", ToastAction::Outbox);
                }
            }
        }
        // network/power changes noticed by other threads
        if crate::NET_CHANGED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.metered = sys::metered();
            self.engine.shared.metered.store(self.metered, std::sync::atomic::Ordering::Relaxed);
            self.engine.network_changed();
        }
        self.engine.shared.saver.store(crate::power::status().saver, std::sync::atomic::Ordering::Relaxed);
        if self.folders_dirty {
            self.folders_dirty = false;
            self.folders = self.db.folders();
            self.counts = self.db.counts();
            self.outbox = self.db.outbox_count();
            self.update_tray();
        }
        crate::notify::badge(self.hwnd, self.total_unread());
        if self.kick_at.as_ref().is_some_and(|k| Instant::now() >= k.0) {
            for a in self.kick_at.take().map(|k| k.1).unwrap_or_default() { self.engine.ops_changed(&a); }
        }
        self.status = self.engine.shared.status.lock().unwrap().clone();
    }

    pub fn update_tray(&self) {
        let unread = self.total_unread();
        let tip = if unread == 0 { "Cosmos Mail".to_string() } else { format!("Cosmos Mail — {unread} unread") };
        crate::notify::tray(self.hwnd, self.s.tray || !self.visible, &tip);
    }

    fn notify_new(&mut self, ids: Vec<i64>) {
        self.list_dirty = true;
        self.folders_dirty = true;
        if !self.s.notify { return; }
        let fresh: Vec<Msg> = ids.into_iter().filter_map(|id| self.db.msg(id)).filter(|m| self.notified.insert((m.folder, m.uid))).collect();
        let msgs: Vec<Msg> = fresh.into_iter()
            .filter(|m| self.account(&m.account).is_some_and(|a| a.notify)).collect();
        if msgs.is_empty() { return; }
        // the user is looking at the window: the list already shows it
        let focused = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == self.hwnd && self.visible;
        if focused { return; }
        if msgs.len() <= 3 {
            for m in &msgs {
                let from = if m.from_name.is_empty() { m.from_addr.clone() } else { m.from_name.clone() };
                let mut lines = vec![if m.subject.is_empty() { "(no subject)".to_string() } else { m.subject.clone() }];
                if self.s.notify_preview && !m.snippet.is_empty() { lines.push(m.snippet.clone()); }
                if !self.s.notify_preview { lines = vec!["New message".into()]; }
                crate::notify::toast(self.hwnd, &from, &lines, &format!("galaxymail:open?id={}", m.id), self.s.notify_sound);
            }
        } else {
            let names: Vec<String> = msgs.iter().take(3).map(|m| if m.from_name.is_empty() { m.from_addr.clone() } else { m.from_name.clone() }).collect();
            crate::notify::toast(self.hwnd, &format!("{} new messages", msgs.len()), &[names.join(", ")], "galaxymail:inbox", self.s.notify_sound);
        }
    }

    // ---------------------------------------------------------------- list

    pub fn reload_list(&mut self) {
        let t0 = Instant::now();
        self.list_dirty = false;
        let searching = self.search_on && !self.search.trim().is_empty();
        let msgs: Vec<Msg> = if searching {
            let scope = self.scope_folder().map(|f| f.id);
            let mut v = self.db.search(&self.search, scope, 500);
            if let Some(hits) = &self.server_hits {
                let have: HashSet<i64> = v.iter().map(|m| m.id).collect();
                v.extend(hits.iter().filter(|id| !have.contains(id)).filter_map(|id| self.db.msg(*id)));
                v.sort_by_key(|m| std::cmp::Reverse(m.date));
            }
            v
        } else {
            self.db.list(self.scope, self.filter == ListFilter::Unread, self.filter == ListFilter::Flagged, self.list_limit)
        };
        let group = self.s.conversations && !searching;
        let mut rows: Vec<Row> = Vec::with_capacity(msgs.len());
        let mut index: HashMap<String, usize> = HashMap::new();
        for m in msgs {
            let key = if group { format!("{}|{}", m.account, m.thread) } else { format!("m{}", m.id) };
            match index.get(&key) {
                Some(&i) => {
                    let r = &mut rows[i];
                    r.ids.push(m.id);
                    r.unread += !m.seen as usize;
                    r.flagged |= m.flagged;
                    r.attach |= m.attach;
                    let name = first_name(&m);
                    if r.people.split(", ").count() < 4 && !r.people.split(", ").any(|p| p == name) { r.people = format!("{name}, {}", r.people); }
                }
                None => {
                    index.insert(key.clone(), rows.len());
                    rows.push(Row { key, ids: vec![m.id], unread: !m.seen as usize, flagged: m.flagged, attach: m.attach, people: first_name(&m), latest: m });
                }
            }
        }
        let place = |rows: &[Row]| self.cursor.as_ref().and_then(|k| rows.iter().position(|r| &r.key == k));
        let view = (self.scope, self.filter, searching);
        let kept = if view == self.rows_of { place(&self.rows).or(self.cursor_at) } else { None };
        self.cursor_at = place(&rows).or(kept);
        self.rows_of = view;
        self.rows = rows;
        self.rows_stamp += 1;
        let keys: HashSet<&String> = self.rows.iter().map(|r| &r.key).collect();
        self.selected.retain(|k| keys.contains(k));
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        let n = self.rows.len();
        self.hud.1 = ms;
        if let Some(p) = &mut self.perf { p.list(ms, n); }
        if let Some(o) = &mut self.open { o.refresh_meta(&self.db); }
    }

    pub fn row(&self, key: &str) -> Option<&Row> { self.rows.iter().find(|r| r.key == key) }

    /// The row `d` steps from the cursor. If the cursor's row has left the list, the one after it took its place.
    pub fn step_to(&self, d: i32) -> Option<String> {
        let last = self.rows.len().checked_sub(1)? as i32;
        let here = self.cursor.as_ref().and_then(|k| self.rows.iter().position(|r| &r.key == k));
        Some(self.rows[step_index(here, self.cursor_at, d).clamp(0, last) as usize].key.clone())
    }

    /// Open a conversation in the reading pane.
    pub fn open_row(&mut self, key: &str) {
        let Some(row) = self.row(key).cloned() else { return };
        self.cursor = Some(key.to_string());
        let msgs = if self.s.conversations && !self.search_on {
            let folder = row.latest.folder;
            let mut v = self.db.thread(&row.latest.account, &row.latest.thread, folder);
            if v.is_empty() { v.push(row.latest.clone()); }
            v
        } else { vec![row.latest.clone()] };
        self.open_started = Some((Instant::now(), row.latest.id, false));
        self.cursor_at = self.rows.iter().position(|r| r.key == key);
        let open = Open::new(key.to_string(), row.ids.clone(), msgs, self);
        // timing ends when the first frame showing the body is painted (see main.rs)
        if let Some(s) = &mut self.open_started { s.2 = open.msgs.last().is_some_and(|m| m.body.is_none()); }
        self.open = Some(open);
        if self.s.mark_read_on_open {
            let unread: Vec<Msg> = self.open.as_ref().unwrap().msgs.iter().filter(|m| !m.msg.seen).map(|m| m.msg.clone()).collect();
            if !unread.is_empty() { self.set_seen(&unread, true); }
        }
    }

    /// Open a message by id (toast click, galaxymail:open?id=).
    pub fn open_message(&mut self, id: i64) {
        let Some(m) = self.db.msg(id) else { return };
        if let Some(f) = self.folder(m.folder).cloned() {
            self.set_scope(if f.role == "inbox" { Scope::Unified } else { Scope::Folder(f.id) });
        }
        self.reload_list();
        let key = self.rows.iter().find(|r| r.ids.contains(&id)).map(|r| r.key.clone());
        if let Some(k) = key { self.open_row(&k); }
    }

    /// Messages an action applies to: the selection, else the open conversation (in this view).
    pub fn targets(&self) -> Vec<Msg> {
        let keys: Vec<String> = if !self.selected.is_empty() { self.selected.iter().cloned().collect() }
            else if let Some(o) = &self.open { vec![o.key.clone()] } else { Vec::new() };
        let mut out = Vec::new();
        for k in keys {
            match self.row(&k) {
                Some(r) => out.extend(r.ids.iter().filter_map(|id| self.db.msg(*id))),
                // Read, with "Unread" shown: its row is gone. The reading pane also shows mails of the conversation
                // from other folders (your own answers), so take only what the row stood for.
                None => if let Some(o) = self.open.as_ref().filter(|o| o.key == k) { out.extend(o.ids.iter().filter_map(|id| self.db.msg(*id))); },
            }
        }
        out
    }

    // ---------------------------------------------------------------- actions

    fn group(msgs: &[Msg]) -> BTreeMap<(String, i64), Vec<Msg>> {
        let mut g: BTreeMap<(String, i64), Vec<Msg>> = BTreeMap::new();
        for m in msgs { g.entry((m.account.clone(), m.folder)).or_default().push(m.clone()); }
        g
    }

    pub fn set_seen(&mut self, msgs: &[Msg], seen: bool) {
        let ids: Vec<i64> = msgs.iter().filter(|m| m.seen != seen).map(|m| m.id).collect();
        if ids.is_empty() { return; }
        self.db.set_seen(&ids, seen);
        self.queue_flags(msgs.iter().filter(|m| m.seen != seen), "\\Seen", seen);
    }

    pub fn set_flagged(&mut self, msgs: &[Msg], on: bool) {
        let ids: Vec<i64> = msgs.iter().map(|m| m.id).collect();
        self.db.set_flagged(&ids, on);
        self.queue_flags(msgs.iter(), "\\Flagged", on);
    }

    fn queue_flags<'a>(&mut self, msgs: impl Iterator<Item = &'a Msg>, flag: &str, on: bool) {
        let v: Vec<Msg> = msgs.cloned().collect();
        let mut accounts = BTreeSet::new();
        for ((acct, folder), ms) in Self::group(&v) {
            let Some(f) = self.folder(folder) else { continue };
            let uids: Vec<u32> = ms.iter().map(|m| m.uid).collect();
            let (add, remove) = if on { (flag, "") } else { ("", flag) };
            self.db.push_op(&acct, "flags", serde_json::json!({"folder": f.path, "uids": uids, "add": add, "remove": remove}), None, 0);
            accounts.insert(acct);
        }
        for a in accounts { self.engine.ops_changed(&a); }
        self.list_dirty = true;
        self.folders_dirty = true;
        if let Some(o) = &mut self.open { o.refresh_meta(&self.db); }
    }

    pub fn toggle_read(&mut self) {
        let t = self.targets();
        let any_unread = t.iter().any(|m| !m.seen);
        self.set_seen(&t, any_unread);
    }

    pub fn toggle_flag(&mut self) {
        let t = self.targets();
        let any = t.iter().any(|m| m.flagged);
        self.set_flagged(&t, !any);
    }

    /// Destination folder path for a role in an account (Gmail archives into "All Mail").
    fn dest_path(&self, account: &str, role: &str) -> String {
        let gmail = self.account(account).is_some_and(|a| a.is_gmail());
        let role = if role == "archive" && gmail { "all" } else { role };
        self.role_folder(account, role).map(|f| f.path.clone()).unwrap_or_else(|| match role {
            "archive" => "Archive".into(), "junk" => "Junk".into(), "trash" => "Trash".into(), _ => "INBOX".into(),
        })
    }

    /// Move messages (optimistic: hidden at once, sent to the server after the Undo window).
    pub fn move_msgs(&mut self, msgs: Vec<Msg>, dest: &dyn Fn(&App, &str) -> String, verb: &str) {
        if msgs.is_empty() { return; }
        let mut ops = Vec::new();
        let mut ids = Vec::new();
        let mut accounts = BTreeSet::new();
        for ((acct, folder), ms) in Self::group(&msgs) {
            let Some(f) = self.folder(folder).cloned() else { continue };
            let dest = dest(self, &acct);
            if dest == f.path { continue; }
            let uids: Vec<u32> = ms.iter().map(|m| m.uid).collect();
            let op = self.db.push_op(&acct, "move", serde_json::json!({"folder": f.path, "uids": uids, "dest": dest}), None, UNDO_SECS + 1);
            if op == 0 { self.toast("Couldn't save this change: is the disk full?"); continue; }
            ops.push(op);
            ids.extend(ms.iter().map(|m| m.id));
            accounts.insert(acct);
        }
        if ids.is_empty() { return; }
        self.after_remove(&ids);
        // (mails moved a moment ago in another account still wait for their turn)
        accounts.extend(self.kick_at.take().map(|k| k.1).unwrap_or_default());
        self.kick_at = Some((Instant::now() + std::time::Duration::from_millis(UNDO_SECS as u64 * 1000 + 1300), accounts));
        let n = ids.len();
        self.toast_action(format!("{n} {}{verb}", if n == 1 { "message " } else { "messages " }), "Undo", ToastAction::Undo { ops, ids });
    }

    /// Hide moved/deleted messages and move the reading pane to the next conversation.
    fn after_remove(&mut self, ids: &[i64]) {
        self.db.hide(ids);
        let ids: HashSet<&i64> = ids.iter().collect();
        let open_gone = self.open.as_ref().is_some_and(|o| self.row(&o.key).map_or(&o.ids, |r| &r.ids).iter().all(|id| ids.contains(id)));
        let next = self.open.as_ref().and_then(|o| {
            let (i, after) = match self.rows.iter().position(|r| r.key == o.key) {
                Some(i) => (i, i + 1),
                None => { let i = self.cursor_at?.min(self.rows.len()); (i, i) }
            };
            self.rows[after..].iter().chain(self.rows[..i].iter().rev()).find(|r| !r.ids.iter().all(|id| ids.contains(id))).map(|r| r.key.clone())
        });
        self.selected.clear();
        self.reload_list();
        self.folders_dirty = true;
        if open_gone {
            self.open = None;
            if !self.narrow && let Some(k) = next { self.open_row(&k); }
        }
    }

    pub fn undo(&mut self, ops: Vec<i64>, ids: Vec<i64>) {
        for o in ops { self.db.op_done(o); }
        self.db.unhide(&ids);
        self.list_dirty = true;
        self.folders_dirty = true;
        self.toast("Undone");
    }

    pub fn archive(&mut self) {
        let t: Vec<Msg> = self.targets().into_iter().filter(|m| self.folder(m.folder).is_some_and(|f| !matches!(f.role.as_str(), "archive" | "all"))).collect();
        self.move_msgs(t, &|app, a| app.dest_path(a, "archive"), "archived");
    }

    pub fn spam(&mut self) {
        let t = self.targets();
        let in_junk = t.iter().all(|m| self.folder(m.folder).is_some_and(|f| f.role == "junk"));
        if in_junk { self.move_msgs(t, &|app, a| app.dest_path(a, "inbox"), "moved to Inbox"); }
        else { self.move_msgs(t, &|app, a| app.dest_path(a, "junk"), "marked as spam"); }
    }

    pub fn delete(&mut self) {
        let t = self.targets();
        let (forever, trash): (Vec<Msg>, Vec<Msg>) = t.into_iter().partition(|m| self.folder(m.folder).is_some_and(|f| f.role == "trash" || f.role == "junk"));
        if !trash.is_empty() { self.move_msgs(trash, &|app, a| app.dest_path(a, "trash"), "deleted"); }
        if !forever.is_empty() { self.confirm = Some(Confirm::DeleteForever(forever)); }
    }

    pub fn delete_forever(&mut self, msgs: Vec<Msg>) {
        let mut accounts = BTreeSet::new();
        let ids: Vec<i64> = msgs.iter().map(|m| m.id).collect();
        for ((acct, folder), ms) in Self::group(&msgs) {
            let Some(f) = self.folder(folder).cloned() else { continue };
            let op = self.db.push_op(&acct, "expunge", serde_json::json!({"folder": f.path, "uids": ms.iter().map(|m| m.uid).collect::<Vec<_>>()}), None, 0);
            if op == 0 { self.toast("Couldn't save this change: is the disk full?"); return; }
            accounts.insert(acct);
        }
        self.after_remove(&ids);
        for a in accounts { self.engine.ops_changed(&a); }
        self.toast(format!("{} deleted forever", ids.len()));
    }

    pub fn move_to(&mut self, msgs: Vec<Msg>, dest_folder: &FolderRow) {
        let msgs: Vec<Msg> = msgs.into_iter().filter(|m| m.account == dest_folder.account).collect();
        let path = dest_folder.path.clone();
        let label = folder_label(dest_folder);
        self.move_msgs(msgs, &move |_, _| path.clone(), &format!("moved to {label}"));
    }

    pub fn sync_now(&mut self) {
        // a manual sync also retries accounts whose sign-in failed
        for s in self.engine.shared.status.lock().unwrap().values_mut() { s.auth_failed = false; }
        self.engine.sync_all();
        if let Some(f) = self.scope_folder().cloned() { self.engine.sync_folder(&f); }
        self.toast(if self.metered { "Syncing (headers only on phone data)…" } else { "Syncing…" });
    }

    pub fn server_search(&mut self) {
        let q = self.search.trim().to_string();
        if q.is_empty() { return; }
        self.search_token += 1;
        let folders: Vec<FolderRow> = match self.scope {
            Scope::Folder(id) => self.folder(id).cloned().into_iter().collect(),
            _ => self.folders.iter().filter(|f| f.role == "inbox").cloned().collect(),
        };
        self.server_hits = None;
        self.server_searching = folders.iter().filter(|f| self.engine.search(f, &q, self.search_token)).count();
    }

    // ---------------------------------------------------------------- compose

    pub fn new_compose(&mut self, c: Compose) {
        if !self.close_compose() { return; }
        self.compose = Some(Box::new(c));
        if self.narrow { self.open = None; }
    }

    /// Put what is being written into Drafts. False = it couldn't be saved and stays open.
    pub fn close_compose(&mut self) -> bool { self.compose.take().is_none_or(|c| c.close_to_drafts(self)) }

    pub fn default_account(&self) -> usize {
        // the account of the folder you're in, else the first
        let acct = self.scope_folder().map(|f| f.account.clone()).or_else(|| self.open.as_ref().and_then(|o| o.msgs.last().map(|m| m.msg.account.clone())));
        acct.and_then(|a| self.s.accounts.iter().position(|x| x.id == a)).unwrap_or(0)
    }

    /// Command line / forwarded arguments: mailto:, --compose [--to a] [--subject s] [--attach f]…,
    /// galaxymail:open?id=N, or plain file paths (Send to → Cosmos Mail).
    pub fn handle_args(&mut self, args: &[String]) {
        let mut compose = false;
        let mut attach = Vec::new();
        let (mut to, mut subject, mut body) = (String::new(), String::new(), String::new());
        let (mut cc, mut bcc) = (String::new(), String::new());
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            let next = || args.get(i + 1).cloned().unwrap_or_default();
            match a.as_str() {
                "--compose" => compose = true,
                "--attach" => { attach.push(PathBuf::from(next())); compose = true; i += 1; }
                "--to" => { to = next(); compose = true; i += 1; }
                "--subject" => { subject = next(); compose = true; i += 1; }
                "--body" => { body = next(); compose = true; i += 1; }
                "--background" | "--perf" => {}
                s if s.to_ascii_lowercase().starts_with("mailto:") => {
                    if let Some(m) = mime::parse_mailto(s) { to = m.to; cc = m.cc; bcc = m.bcc; subject = m.subject; body = m.body; compose = true; }
                }
                s if s.starts_with("galaxymail:") => {
                    let q = s.split_once('?').map(|x| x.1).unwrap_or("");
                    if let Some(id) = util::parse_query(q).iter().find(|(k, _)| k == "id").and_then(|(_, v)| v.parse().ok()) { self.open_message(id); }
                    else if s.starts_with("galaxymail:inbox") { self.set_scope(Scope::Unified); }
                }
                s if !s.starts_with("--") && std::path::Path::new(s).is_file() => { attach.push(PathBuf::from(s)); compose = true; }
                _ => {}
            }
            i += 1;
        }
        if compose {
            if self.s.accounts.is_empty() { self.toast("Add an e-mail account first."); self.settings = Some(SettingsState::add_account()); return; }
            let mut c = Compose::new(self, self.default_account());
            c.to = to; c.cc = cc; c.bcc = bcc; c.show_cc = !c.cc.is_empty() || !c.bcc.is_empty();
            if !subject.is_empty() { c.subject = subject; }
            if !body.is_empty() { c.body = format!("{body}{}", c.body); }
            for p in attach { c.attach_path(p); }
            self.new_compose(c);
        }
    }
}

/// How long "Undo" is offered after moving or deleting mails.
pub const UNDO_SECS: i64 = 6;

/// Friendly folder names (special folders get their usual names).
pub fn folder_label(f: &FolderRow) -> String {
    match f.role.as_str() {
        "inbox" => "Inbox".into(), "sent" => "Sent".into(), "drafts" => "Drafts".into(), "trash" => "Trash".into(),
        "junk" => "Spam".into(), "archive" => "Archive".into(), "all" => "All mail".into(), "starred" => "Starred".into(), "important" => "Important".into(),
        _ => f.leaf().to_string(),
    }
}

pub fn first_name(m: &Msg) -> String {
    if !m.from_name.is_empty() { m.from_name.split_whitespace().next().unwrap_or(&m.from_name).to_string() } else { m.from_addr.split('@').next().unwrap_or("").to_string() }
}

fn step_index(here: Option<usize>, was_at: Option<usize>, d: i32) -> i32 {
    match (here, was_at) {
        (Some(i), _) => i as i32 + d,
        (None, Some(i)) => i as i32 + if d > 0 { d - 1 } else { d },
        (None, None) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::step_index;

    #[test]
    fn a_row_that_left_the_list_is_not_skipped_over() {
        assert_eq!((step_index(Some(3), Some(3), 1), step_index(Some(3), Some(3), -1)), (4, 2));
        // row 3 was read and is gone: the old row 4 is at 3 now
        assert_eq!((step_index(None, Some(3), 1), step_index(None, Some(3), -1)), (3, 2));
        assert_eq!(step_index(None, None, 1), 0);
    }
}
