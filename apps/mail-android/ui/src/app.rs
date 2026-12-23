//! Cosmos Mail screens. Three sections (Inbox · Folders · Settings); reader and compose are full
//! pages. Unified inbox by default. Wide screens (≥ 600 pt): list left, message right. Cover screen:
//! the newest messages only.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Ui, UiBuilder};
use galaxykit::icons::{self, Icon};
use galaxykit::jvm::ui_call;
use galaxykit::theme::*;
use galaxykit::widgets::*;
use galaxykit::{Kit, MenuItem};
use mailengine::account::Account;
use mailengine::store::{FolderInfo, Head, Store};
use mailengine::util;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::compose::{self, Compose, PickedFile};
use crate::reader::{self, Parsed};
use crate::setup::{self, Setup};
use crate::worker::{Cmd, Ev, Workers};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page { Inbox, Folders, Settings, More, Accounts, Setup, Debug, About, Reader, Compose }

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Settings { notify: bool, wifi_only: bool, minutes: u32, remote_images: bool }

impl Default for Settings { fn default() -> Self { Settings { notify: true, wifi_only: true, minutes: 30, remote_images: false } } }

#[derive(Clone, PartialEq, Eq, Debug)]
enum Scope { Unified, Folder(usize, String) }

#[derive(Clone)]
struct Row { acct: usize, folder: String, h: Head }

impl Row {
    /// The same message (its flags may differ).
    fn is(&self, o: &Row) -> bool { self.acct == o.acct && self.folder == o.folder && self.h.uid == o.h.uid }
}

struct Open { acct: usize, folder: String, h: Head, parsed: Option<Parsed>, error: String, show_quote: bool }

pub struct App {
    kit: Kit,
    files: PathBuf,
    store: Store,
    accounts: Vec<Account>,
    workers: Workers,
    s: Settings,
    scope: Scope,
    rows: Vec<Row>,
    page: Page,
    back: Vec<Page>,
    open: Option<Open>,
    compose: Option<Compose>,
    /// Left while still being sent, or refused after that: comes back when the server says no.
    away: Vec<Compose>,
    /// Waits for the answer to "Discard the message you're writing?".
    next_compose: Option<Compose>,
    /// Folders and their unread counts, per account.
    folders: Vec<Vec<(FolderInfo, usize)>>,
    setup: Option<Setup>,
    busy: HashSet<String>,
    errors: HashMap<String, String>,
    laptop: bool,
    metered: bool,
    notif_ok: bool,
    menu_row: Option<Row>,
    remove_acct: Option<usize>,
}

impl App {
    pub fn new(files: PathBuf) -> App {
        let _ = std::fs::remove_dir_all(files.join("tmp")); // left over from last time
        let store = Store::new(&files);
        let accounts = store.accounts();
        let s: Settings = mailengine::store::read_json(&files.join("settings.json")).unwrap_or_default();
        let mut a = App {
            kit: Kit::default(), workers: Workers::new(files.clone()), files, store, accounts, s, scope: Scope::Unified, rows: Vec::new(),
            page: Page::Inbox, back: Vec::new(), open: None, compose: None, away: Vec::new(), next_compose: None, folders: Vec::new(), setup: None, busy: HashSet::new(), errors: HashMap::new(),
            laptop: ui_call("link_installed", json!({}))["ok"].as_bool().unwrap_or(false),
            metered: ui_call("metered", json!({}))["metered"].as_bool().unwrap_or(true),
            notif_ok: ui_call("notif_perm", json!({}))["ok"].as_bool().unwrap_or(false), menu_row: None, remove_acct: None,
        };
        a.workers.ensure(&a.accounts);
        a.sync_all();
        a.rebuild();
        a.schedule();
        let l = ui_call("launch", json!({}));
        if let Some(url) = l["mailto"].as_str() { a.mailto(url); }
        if l["open"].is_object() { a.open_by(&l["open"]); }
        if a.accounts.is_empty() { a.setup = Some(Setup::new()); a.page = Page::Setup; }
        a
    }

    fn save(&self) { mailengine::store::write_json(&self.files.join("settings.json"), &self.s); }

    fn schedule(&self) {
        ui_call("schedule", json!({ "enabled": self.s.notify && !self.accounts.is_empty(), "minutes": self.s.minutes, "unmetered": self.s.wifi_only }));
    }

    fn sync_all(&self) {
        let prefetch = !self.metered;
        self.workers.all(|| Cmd::Sync { folder: "INBOX".into(), prefetch });
        if let Scope::Folder(a, f) = &self.scope {
            if f != "INBOX" { if let Some(acc) = self.accounts.get(*a) { self.workers.send(&acc.id, Cmd::Sync { folder: f.clone(), prefetch }); } }
        }
    }

    fn rebuild(&mut self) {
        self.folders = self.accounts.iter().map(|a| self.store.folders(&a.id).into_iter().map(|f| {
            let unread = self.store.folder(&a.id, &f.name).msgs.iter().filter(|m| !m.seen).count();
            (f, unread)
        }).collect()).collect();
        let mut rows = Vec::new();
        match &self.scope {
            Scope::Unified => for (i, a) in self.accounts.iter().enumerate() {
                rows.extend(self.store.folder(&a.id, "INBOX").msgs.into_iter().map(|h| Row { acct: i, folder: "INBOX".into(), h }));
            },
            Scope::Folder(i, f) => if let Some(a) = self.accounts.get(*i) {
                rows.extend(self.store.folder(&a.id, f).msgs.into_iter().map(|h| Row { acct: *i, folder: f.clone(), h }));
            },
        }
        rows.sort_by(|a, b| b.h.date.cmp(&a.h.date));
        self.rows = rows;
        if let Some(o) = &mut self.open {
            if let Some(r) = self.rows.iter().find(|r| r.acct == o.acct && r.folder == o.folder && r.h.uid == o.h.uid) { o.h = r.h.clone(); }
        }
    }

    fn go(&mut self, p: Page) { if self.page != p { self.back.push(self.page); self.page = p; } }

    fn go_back(&mut self) {
        if self.page == Page::Compose { return self.leave_compose(); }
        self.page = self.back.pop().unwrap_or(Page::Inbox);
        if self.page != Page::Reader && self.page != Page::Inbox { self.open = None; }
    }

    fn leave_compose(&mut self) {
        self.kit.text.end();
        if self.compose.as_ref().is_some_and(|c| c.sending) {
            self.away.extend(self.compose.take());
            self.page = self.back.pop().unwrap_or(Page::Inbox);
        } else if self.compose.as_ref().is_some_and(|c| c.has_content()) {
            self.kit.confirm("discard", "Discard this message?", "It isn't saved anywhere.", "Discard", true);
        } else { self.compose = None; self.page = self.back.pop().unwrap_or(Page::Inbox); }
    }

    fn section(&self) -> usize {
        match self.page { Page::Inbox | Page::Reader | Page::Compose => 0, Page::Folders => 1, _ => 2 }
    }

    fn acct_id(&self, i: usize) -> String { self.accounts.get(i).map(|a| a.id.clone()).unwrap_or_default() }

    fn open_row(&mut self, r: Row) {
        let id = self.acct_id(r.acct);
        let parsed = self.store.body(&id, &r.folder, r.h.uid).map(|b| Parsed::new(&b));
        if parsed.is_none() { self.workers.send(&id, Cmd::Body { folder: r.folder.clone(), uid: r.h.uid }); }
        let unread = !r.h.seen;
        if unread { self.workers.send(&id, Cmd::Flag { folder: r.folder.clone(), uid: r.h.uid, flag: "\\Seen", on: true }); }
        // shown as read right away; the worker confirms with the server
        if let Some(x) = self.rows.iter_mut().find(|x| x.acct == r.acct && x.folder == r.folder && x.h.uid == r.h.uid) { x.h.seen = true; }
        self.open = Some(Open { acct: r.acct, folder: r.folder, h: Head { seen: true, ..r.h }, parsed, error: String::new(), show_quote: false });
        if self.page != Page::Reader { self.go(Page::Reader); }
    }

    fn open_by(&mut self, v: &serde_json::Value) {
        let (id, folder, uid) = (v["acct"].as_str().unwrap_or(""), v["folder"].as_str().unwrap_or("INBOX"), v["uid"].as_u64().unwrap_or(0) as u32);
        let Some(acct) = self.accounts.iter().position(|a| a.id == id) else { return };
        if let Some(h) = self.store.folder(id, folder).msgs.into_iter().find(|h| h.uid == uid) {
            // a message being written stays below: Back leads to it again
            if self.page != Page::Compose { self.page = Page::Inbox; self.back.clear(); }
            self.kit.text.end();
            self.open_row(Row { acct, folder: folder.into(), h });
        }
    }

    fn mailto(&mut self, url: &str) {
        if self.accounts.is_empty() { return; }
        self.new_compose(Compose::from_mailto(0, self.accounts.first(), url));
    }

    fn new_compose(&mut self, c: Compose) {
        self.kit.text.end();
        match self.compose.take() {
            Some(old) if old.sending => self.away.push(old),
            Some(old) if old.has_content() => {
                self.compose = Some(old);
                self.next_compose = Some(c);
                return self.kit.confirm("replace", "Discard the message you're writing?", "It isn't saved anywhere.", "Discard", true);
            }
            _ => {}
        }
        self.compose = Some(c);
        self.go(Page::Compose);
    }

    fn folder_of_role(&self, acct: usize, role: &str) -> Option<String> {
        self.folders.get(acct)?.iter().find(|f| f.0.role == role).map(|f| f.0.name.clone())
    }

    fn act_on(&mut self, r: &Row, what: &str) {
        let id = self.acct_id(r.acct);
        let (folder, uid) = (r.folder.clone(), r.h.uid);
        match what {
            "read" => { self.workers.send(&id, Cmd::Flag { folder, uid, flag: "\\Seen", on: !r.h.seen }); }
            "star" => { self.workers.send(&id, Cmd::Flag { folder, uid, flag: "\\Flagged", on: !r.h.flagged }); }
            "archive" => match self.folder_of_role(r.acct, "archive").or_else(|| self.folder_of_role(r.acct, "all")) {
                Some(dest) if dest != folder => { self.workers.send(&id, Cmd::Move { folder, uid, dest }); self.close_if_open(r); self.kit.toast("Archived"); }
                _ => self.kit.toast("This account has no Archive folder"),
            },
            "delete" => {
                let trash = self.folder_of_role(r.acct, "trash");
                let why = if trash.as_ref() == Some(&folder) { "It's already in the Trash." }
                    else if trash.is_none() && self.folders.get(r.acct).is_some_and(|f| !f.is_empty()) { "This account has no Trash folder." } else { "" };
                if !why.is_empty() {
                    self.menu_row = Some(r.clone());
                    self.kit.confirm("delete_forever", "Delete for good?", why, "Delete", true);
                    return;
                }
                self.workers.send(&id, Cmd::Delete { folder, uid, forever: false });
                self.close_if_open(r);
                self.kit.toast("Moved to Trash");
            }
            _ => {}
        }
        // show the change right away; the worker confirms with the server
        let shown = self.open.as_mut().filter(|o| o.acct == r.acct && o.folder == r.folder && o.h.uid == r.h.uid).map(|o| &mut o.h);
        for h in self.rows.iter_mut().filter(|x| x.is(r)).map(|x| &mut x.h).chain(shown) {
            match what { "read" => h.seen = !r.h.seen, "star" => h.flagged = !r.h.flagged, _ => {} }
        }
        if matches!(what, "archive" | "delete") { self.rows.retain(|x| !x.is(r)); }
    }

    fn close_if_open(&mut self, r: &Row) {
        if self.open.as_ref().is_some_and(|o| o.acct == r.acct && o.folder == r.folder && o.h.uid == r.h.uid) {
            self.open = None;
            if self.page == Page::Reader { self.page = self.back.pop().unwrap_or(Page::Inbox); }
        }
    }

    /// Puts a file into Download/Galaxy Mail; its content URI.
    fn save_download(&self, name: &str, mime: &str, data: &[u8]) -> Option<String> {
        let dir = self.files.join("tmp");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(util::rand_id(6));
        std::fs::write(&path, data).ok()?;
        ui_call("save_download", json!({ "name": name, "mime": mime, "path": path.to_string_lossy() }))["uri"].as_str().map(String::from)
    }

    fn save_attachment(&mut self, a: &reader::Att, then_open: bool) {
        match self.save_download(&a.name, &a.ctype, &a.data) {
            Some(uri) if then_open => { ui_call("open_uri", json!({ "uri": uri, "mime": a.ctype })); }
            Some(_) => self.kit.toast("Saved to Download/Galaxy Mail"),
            None => self.kit.toast("Couldn't save the attachment"),
        }
    }

    fn handle_events(&mut self) {
        let mut changed = false;
        for e in self.workers.take() {
            match e {
                Ev::Changed { acct } => { changed = true; self.errors.remove(&acct); }
                Ev::Busy { acct, on } => { if on { self.busy.insert(acct); } else { self.busy.remove(&acct); } }
                Ev::Body { acct, folder, uid, raw } => {
                    if let Some(o) = &mut self.open {
                        if self.accounts.get(o.acct).is_some_and(|a| a.id == acct) && o.folder == folder && o.h.uid == uid {
                            match raw { Ok(b) if !b.is_empty() => o.parsed = Some(Parsed::new(&b)), Ok(_) => {}, Err(e) => o.error = e }
                        }
                    }
                    changed = true;
                }
                Ev::Error { acct, msg, auth } => {
                    let who = self.accounts.iter().find(|a| a.id == acct).map(|a| a.email.clone()).unwrap_or_default();
                    if auth || !self.errors.contains_key(&acct) { self.kit.toast(&format!("{who}: {msg}")); }
                    self.errors.insert(acct, msg);
                    changed = true; // what was shown right away didn't happen
                }
                Ev::Sent { id, ok, msg } => {
                    self.kit.toast(&msg);
                    let mut reply = None;
                    if let Some(i) = self.away.iter().position(|c| c.id == id) {
                        if ok { reply = self.away.remove(i).reply; } else { self.away[i].sending = false; }
                    } else if let Some(c) = self.compose.as_mut().filter(|c| c.id == id) {
                        c.sending = false;
                        if ok {
                            reply = self.compose.take().and_then(|c| c.reply);
                            if self.page == Page::Compose { self.page = self.back.pop().unwrap_or(Page::Inbox); }
                        }
                    }
                    if let Some((acct, folder, uid)) = reply { self.workers.send(&acct, Cmd::Flag { folder, uid, flag: "\\Answered", on: true }); }
                }
            }
        }
        if changed { self.rebuild(); }
        // refused after the user had left it: back to writing, nothing gets lost
        if self.compose.is_none() {
            if let Some(i) = self.away.iter().position(|c| !c.sending) {
                self.compose = Some(self.away.remove(i));
                self.go(Page::Compose);
            }
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 1.0] }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        for ev in self.kit.begin(&ctx) {
            match ev["ev"].as_str() {
                Some("resumed") => {
                    self.metered = ui_call("metered", json!({}))["metered"].as_bool().unwrap_or(true);
                    self.laptop = ui_call("link_installed", json!({}))["ok"].as_bool().unwrap_or(false);
                    self.workers.set_foreground(true);
                    self.sync_all();
                }
                Some("paused") => self.workers.set_foreground(false),
                Some("network") => {
                    self.metered = ui_call("metered", json!({}))["metered"].as_bool().unwrap_or(true);
                    self.workers.network_changed();
                    self.sync_all();
                }
                Some("perms") => self.notif_ok = ui_call("notif_perm", json!({}))["ok"].as_bool().unwrap_or(false),
                Some("open_msg") => self.open_by(&ev),
                Some("mailto") => if let Some(u) = ev["url"].as_str() { self.mailto(u) },
                Some("picked") => if let Some(c) = &mut self.compose {
                    for f in ev["files"].as_array().into_iter().flatten() {
                        c.atts.push(PickedFile { uri: f["uri"].as_str().unwrap_or_default().into(), name: f["name"].as_str().unwrap_or("file").into(),
                                                 size: f["size"].as_u64().unwrap_or(0), mime: f["mime"].as_str().unwrap_or("application/octet-stream").into(), data: None });
                    }
                },
                _ => {}
            }
        }
        self.handle_events();
        if self.kit.back(&ctx) {
            if self.page == Page::Inbox && self.scope != Scope::Unified { self.scope = Scope::Unified; self.rebuild(); }
            else if self.page == Page::Inbox && self.back.is_empty() { ui_call("finish", json!({})); }
            else if self.page == Page::Setup && self.setup.as_ref().is_some_and(|s| s.preset.is_some()) { if let Some(s) = &mut self.setup { s.cancel(); } }
            else { self.go_back(); }
        }

        let sc = self.kit.screen(&ctx);
        let content = self.kit.content(&ctx);
        let full_page = matches!(self.page, Page::Compose | Page::Setup) || (self.page == Page::Reader && !sc.wide);
        let show_nav = !sc.cover && !full_page && !self.kit.text.is_active();
        let nav_h = if show_nav { 64.0 } else { 0.0 };
        let main = Rect::from_min_max(content.min, pos2(content.right(), content.bottom() - nav_h));
        self.area(ui, main.shrink2(vec2(14.0, 6.0)), |s, ui| s.page(ui, sc.wide, sc.cover));
        if show_nav {
            let bar = Rect::from_min_max(pos2(content.left() + 8.0, main.bottom()), pos2(content.right() - 8.0, content.bottom()));
            self.area(ui, bar, |s, ui| {
                let items = [(Icon::Inbox, "Inbox"), (Icon::Folder, "Folders"), (Icon::Gear, "Settings")];
                if let Some(i) = nav_bar(ui, &items, s.section()) {
                    s.back.clear();
                    s.page = [Page::Inbox, Page::Folders, Page::Settings][i];
                    if i == 0 { s.open = None; }
                    if i == 1 { s.workers.all(|| Cmd::Folders); } // fresh folder list
                }
            });
            // Compose button above the bar on list pages
            if matches!(self.page, Page::Inbox) && !self.accounts.is_empty() {
                let r = Rect::from_min_size(pos2(main.right() - 150.0, main.bottom() - 70.0), vec2(136.0, 56.0));
                let resp = ui.interact(r, ui.scope_id().with("fab"), Sense::click());
                ui.painter().rect_filled(r, CornerRadius::same(28), if resp.is_pointer_button_down_on() { ACCENT.gamma_multiply(0.85) } else { ACCENT });
                icons::paint(ui.painter(), Rect::from_min_size(pos2(r.left() + 18.0, r.center().y - 11.0), vec2(22.0, 22.0)), Icon::Pencil, Color32::WHITE);
                ui.painter().text(pos2(r.left() + 50.0, r.center().y), Align2::LEFT_CENTER, "Compose", FontId::proportional(16.5), Color32::WHITE);
                if resp.clicked() && self.compose.as_ref().is_some_and(|c| c.has_content()) { self.go(Page::Compose); } // still open below
                else if resp.clicked() {
                    let acct = match &self.scope { Scope::Folder(a, _) => *a, _ => 0 };
                    self.new_compose(Compose::new(acct, self.accounts.get(acct)));
                }
            }
        }

        let o = self.kit.end(&ctx);
        if let Some((tag, id)) = o.menu { self.on_menu(&tag, &id); }
        if let Some((tag, ok)) = o.dialog {
            match (tag.as_str(), ok) {
                ("discard", true) => { self.compose = None; self.page = self.back.pop().unwrap_or(Page::Inbox); }
                ("replace", yes) => {
                    let next = self.next_compose.take();
                    if yes && next.is_some() { self.compose = next; }
                    self.go(Page::Compose);
                }
                ("delete_forever", true) => if let Some(r) = self.menu_row.take() {
                    let id = self.acct_id(r.acct);
                    self.workers.send(&id, Cmd::Delete { folder: r.folder.clone(), uid: r.h.uid, forever: true });
                    self.close_if_open(&r);
                    self.rows.retain(|x| !x.is(&r));
                },
                ("remove_acct", true) => if let Some(i) = self.remove_acct.take() {
                    let a = self.accounts.remove(i);
                    self.store.save_accounts(&self.accounts);
                    self.workers.ensure(&self.accounts); // stops its worker first
                    ui_call("secret_del", json!({ "id": a.id }));
                    self.store.remove_account(&a.id);
                    self.errors.remove(&a.id);
                    self.busy.remove(&a.id);
                    for c in self.compose.iter_mut().chain(&mut self.away) { if c.acct > i { c.acct -= 1; } else if c.acct == i { c.acct = 0; } }
                    self.scope = Scope::Unified;
                    self.open = None;
                    self.rebuild();
                    self.schedule();
                },
                _ => {}
            }
        }
    }
}

// ====================================================================== pages

impl App {
    fn area(&mut self, ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Self, &mut Ui)) {
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| { ui.set_clip_rect(r); f(self, ui) });
    }

    fn scroll(&mut self, ui: &mut Ui, id: &str, f: impl FnOnce(&mut Self, &mut Ui)) {
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
            column(ui, 720.0, |ui| f(self, ui));
            ui.add_space(90.0);
        });
    }

    fn page(&mut self, ui: &mut Ui, wide: bool, cover: bool) {
        if cover && !matches!(self.page, Page::Reader | Page::Setup) { return self.scroll(ui, "cover", |s, ui| s.list(ui, true)); }
        match self.page {
            Page::Inbox | Page::Reader if wide => {
                let full = ui.available_rect_before_wrap();
                let lw = 380.0_f32.min(full.width() * 0.42);
                let l = Rect::from_min_size(full.min, vec2(lw, full.height()));
                let r = Rect::from_min_max(pos2(l.right() + 18.0, full.top()), full.max);
                ui.scope_builder(UiBuilder::new().max_rect(l), |ui| self.scroll(ui, "list", |s, ui| s.list(ui, false)));
                ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                    if self.open.is_some() { self.scroll(ui, "reader", |s, ui| s.reader(ui, false)); }
                    else { empty(ui, Icon::Mail, "No message selected", "Pick one on the left."); }
                });
            }
            Page::Inbox => self.scroll(ui, "list", |s, ui| s.list(ui, false)),
            Page::Reader => self.scroll(ui, "reader", |s, ui| s.reader(ui, true)),
            Page::Folders => self.scroll(ui, "folders", |s, ui| s.folders(ui)),
            Page::Settings => self.scroll(ui, "settings", |s, ui| s.settings(ui)),
            Page::More => self.scroll(ui, "more", |s, ui| s.more(ui)),
            Page::Accounts => self.scroll(ui, "accounts", |s, ui| s.accounts_page(ui)),
            Page::Debug => self.scroll(ui, "debug", |s, ui| s.debug(ui)),
            Page::About => self.scroll(ui, "about", |s, ui| s.about(ui)),
            Page::Setup => self.scroll(ui, "setup", |s, ui| s.setup_page(ui)),
            Page::Compose => self.scroll(ui, "compose", |s, ui| s.compose_page(ui)),
        }
    }

    fn list(&mut self, ui: &mut Ui, cover: bool) {
        let (title, sub) = match &self.scope {
            Scope::Unified => ("Inbox".to_string(), if self.accounts.len() > 1 { "All accounts".to_string() } else { self.accounts.first().map(|a| a.email.clone()).unwrap_or_default() }),
            Scope::Folder(a, f) => (self.folders.get(*a).into_iter().flatten().find(|x| &x.0.name == f).map(|x| x.0.label()).unwrap_or_else(|| f.clone()),
                                    self.accounts.get(*a).map(|a| a.email.clone()).unwrap_or_default()),
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(&title).size(if cover { 22.0 } else { 28.0 }).strong());
                if !cover && !sub.is_empty() { ui.label(RichText::new(&sub).color(MUTED).size(14.0)); }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.busy.is_empty() { ui.spinner(); } else if !cover && icon_button(ui, Icon::Refresh, 44.0).clicked() { self.sync_all(); }
                if !cover && self.kit.update.ready() && chip(ui, "Update ready").clicked() { self.go(Page::More); }
            });
        });
        if self.metered && !cover { ui.label(RichText::new("Using mobile data · messages load when you open them").color(MUTED).size(13.0)); }
        for (acct, e) in &self.errors {
            if let Some(a) = self.accounts.iter().find(|a| &a.id == acct) {
                ui.add(egui::Label::new(RichText::new(format!("{}: {e}", a.email)).color(WARN).size(13.5)).wrap());
            }
        }
        ui.add_space(4.0);
        if self.rows.is_empty() {
            if self.accounts.is_empty() {
                empty(ui, Icon::Mail, "No account yet", "Add your e-mail account to start.");
                ui.vertical_centered(|ui| if primary(ui, "Add account").clicked() { self.setup = Some(Setup::new()); self.go(Page::Setup); });
            } else { empty(ui, Icon::Inbox, "Nothing here", if self.busy.is_empty() { "No messages in this folder." } else { "Loading…" }); }
            return;
        }
        let multi = self.accounts.len() > 1 && self.scope == Scope::Unified;
        let mut tapped = None;
        let mut menu = None;
        let mut last_day = String::new();
        let rows = if cover { &self.rows[..self.rows.len().min(30)] } else { &self.rows[..] };
        for (i, r) in rows.iter().enumerate() {
            if !cover {
                let day = util::day_section(r.h.date);
                if day != last_day {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&day).color(ACCENT_TEXT).size(14.0));
                    last_day = day;
                }
            }
            let w = ui.available_width();
            let h = if cover { 58.0 } else if r.h.snippet.is_empty() { 66.0 } else { 86.0 };
            let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
            if !ui.is_rect_visible(rect) { continue; }
            let selected = self.open.as_ref().is_some_and(|o| o.acct == r.acct && o.folder == r.folder && o.h.uid == r.h.uid);
            let p = ui.painter();
            if selected || resp.is_pointer_button_down_on() { p.rect_filled(rect.expand2(vec2(6.0, 0.0)), CornerRadius::same(R_ITEM), if selected { ACCENT_BG } else { HOVER }); }
            let col = self.accounts.get(r.acct).map(|a| Color32::from_rgb(a.color[0], a.color[1], a.color[2])).unwrap_or(ACCENT);
            let av = Rect::from_min_size(pos2(rect.left(), rect.top() + 10.0), vec2(40.0, 40.0));
            p.circle_filled(av.center(), 20.0, if multi { col.gamma_multiply(0.35) } else { INNER });
            let initial = r.h.sender().chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            p.text(av.center(), Align2::CENTER_CENTER, initial, FontId::proportional(18.0), TEXT);
            let tx = av.right() + 12.0;
            let date = util::short_date(r.h.date);
            let dg = p.layout_no_wrap(date, FontId::proportional(13.0), if r.h.seen { MUTED } else { ACCENT_TEXT });
            let dw = dg.size().x;
            p.galley(pos2(rect.right() - dw, rect.top() + 12.0), dg, MUTED);
            let name_col = if r.h.seen { TEXT.gamma_multiply(0.85) } else { Color32::WHITE };
            text1(p, pos2(tx, rect.top() + 9.0), r.h.sender(), 16.5, name_col, rect.right() - tx - dw - 12.0);
            let mut sy = rect.top() + 33.0;
            let subj = if r.h.subject.is_empty() { "(no subject)".to_string() } else { r.h.subject.clone() };
            text1(p, pos2(tx, sy), &subj, 15.0, if r.h.seen { MUTED } else { TEXT }, rect.right() - tx - 24.0);
            if !r.h.snippet.is_empty() && !cover {
                sy += 22.0;
                text1(p, pos2(tx, sy), &r.h.snippet, 14.0, MUTED, rect.right() - tx - 8.0);
            }
            if !r.h.seen { p.circle_filled(pos2(rect.right() - 6.0, rect.top() + 42.0), 4.5, ACCENT); }
            if r.h.flagged { icons::paint(p, Rect::from_min_size(pos2(rect.right() - 22.0, rect.top() + 33.0), vec2(16.0, 16.0)), Icon::Star, WARN); }
            else if r.h.attach { icons::paint(p, Rect::from_min_size(pos2(rect.right() - 22.0, rect.top() + 33.0), vec2(16.0, 16.0)), Icon::Attach, MUTED); }
            if resp.long_touched() || resp.secondary_clicked() { menu = Some((i, resp.rect.center())); }
            else if resp.clicked() { tapped = Some(i); }
        }
        if let Some(i) = tapped { let r = self.rows[i].clone(); self.open_row(r); }
        if let Some((i, at)) = menu {
            let r = self.rows[i].clone();
            self.kit.menu("row", at, vec![
                MenuItem::new("read", if r.h.seen { "Mark as unread" } else { "Mark as read" }, Icon::Mail),
                MenuItem::new("star", if r.h.flagged { "Remove star" } else { "Star" }, Icon::Star),
                MenuItem::new("archive", "Archive", Icon::Archive),
                MenuItem::new("delete", "Delete", Icon::Trash).danger(),
            ]);
            self.menu_row = Some(r);
        }
    }

    fn reader(&mut self, ui: &mut Ui, back: bool) {
        let Some(o) = &self.open else { return };
        let (acct, folder, h) = (o.acct, o.folder.clone(), o.h.clone());
        let row = Row { acct, folder: folder.clone(), h: h.clone() };
        let mut act = None;
        ui.horizontal(|ui| {
            if back && icon_button(ui, Icon::Back, 44.0).clicked() { act = Some("back"); }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let m = icon_button(ui, Icon::More, 44.0);
                if m.clicked() { act = Some("menu"); self.kit.menu("reader", m.rect.left_bottom(), vec![
                    MenuItem::new("read", "Mark as unread", Icon::Mail),
                    MenuItem::new("star", if h.flagged { "Remove star" } else { "Star" }, Icon::Star),
                    MenuItem::new("move", "Move to…", Icon::Folder),
                    MenuItem::new("original", "Show original formatting", Icon::Globe),
                ]); }
                if icon_button_col(ui, Icon::Trash, 44.0, DANGER).clicked() { act = Some("delete"); }
                if icon_button(ui, Icon::Archive, 44.0).clicked() { act = Some("archive"); }
            });
        });
        match act {
            Some("back") => { self.go_back(); return; }
            Some("delete") => { self.act_on(&row, "delete"); return; }
            Some("archive") => { self.act_on(&row, "archive"); return; }
            Some("menu") => self.menu_row = Some(row.clone()),
            _ => {}
        }
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(if h.subject.is_empty() { "(no subject)" } else { &h.subject }).size(23.0).strong()).wrap());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let (av, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
            ui.painter().circle_filled(av.center(), 21.0, INNER);
            let initial = h.sender().chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            ui.painter().text(av.center(), Align2::CENTER_CENTER, initial, FontId::proportional(18.0), TEXT);
            ui.vertical(|ui| {
                ui.label(RichText::new(h.sender()).size(16.5));
                ui.label(RichText::new(format!("{} · {}", h.from_addr, util::long_date(h.date))).color(MUTED).size(13.0));
            });
        });
        let Some(o) = &mut self.open else { return };
        if let Some(p) = &o.parsed {
            if !p.to.is_empty() { ui.label(RichText::new(format!("To {}", p.to)).color(MUTED).size(13.0)); }
            if !p.cc.is_empty() { ui.label(RichText::new(format!("Cc {}", p.cc)).color(MUTED).size(13.0)); }
        }
        ui.add_space(12.0);
        let mut link = None;
        let mut att_act = None;
        match &o.parsed {
            Some(p) => {
                link = reader::body(ui, &p.doc, &mut o.show_quote);
                if p.doc.remote_images > 0 { muted(ui, &format!("{} remote images not loaded (privacy). More → Show original formatting.", p.doc.remote_images)); }
                if !p.atts.is_empty() { section(ui, "Attachments"); }
                for (i, a) in p.atts.iter().enumerate() {
                    let (save, open) = reader::attachment(ui, i, a);
                    if save { att_act = Some((i, false)); } else if open { att_act = Some((i, true)); }
                }
            }
            None if !o.error.is_empty() => { ui.label(RichText::new(&o.error).color(WARN)); }
            None => { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Loading message…").color(MUTED)); }); }
        }
        if let Some(l) = link { ui_call("open_url", json!({ "href": l })); }
        if let Some((i, open)) = att_act {
            if let Some(a) = self.open.as_ref().and_then(|o| o.parsed.as_ref()).and_then(|p| p.atts.get(i)) {
                let a = reader::Att { name: a.name.clone(), ctype: a.ctype.clone(), size: a.size, data: a.data.clone() };
                self.save_attachment(&a, open);
            }
        }
        ui.add_space(16.0);
        if self.open.as_ref().is_some_and(|o| o.parsed.is_some()) {
            let mut kind = None;
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 20.0) / 3.0;
                if action_button(ui, Icon::Reply, "Reply", w).clicked() { kind = Some("reply"); }
                if action_button(ui, Icon::Person, "Reply all", w).clicked() { kind = Some("all"); }
                if action_button(ui, Icon::Send, "Forward", w).clicked() { kind = Some("forward"); }
            });
            if let (Some(k), Some(o)) = (kind, &self.open) {
                if let (Some(a), Some(p)) = (self.accounts.get(o.acct), &o.parsed) {
                    let c = Compose::respond(o.acct, a, &o.folder, &o.h, p, k);
                    self.new_compose(c);
                }
            }
        }
    }

    fn on_menu(&mut self, tag: &str, id: &str) {
        match tag {
            "row" | "reader" => {
                let Some(r) = self.menu_row.clone() else { return };
                match id {
                    "move" => {
                        let items: Vec<MenuItem> = self.folders.get(r.acct).into_iter().flatten().map(|f| &f.0).filter(|f| f.name != r.folder).take(12)
                            .map(|f| MenuItem::new(f.name.clone(), f.label(), Icon::Folder)).collect();
                        self.kit.menu("move", egui::pos2(10_000.0, 140.0), items);
                    }
                    "original" => if let Some(html) = self.open.as_ref().and_then(|o| o.parsed.as_ref()).map(|p| p.html.clone().unwrap_or_else(|| format!("<pre style=\"white-space:pre-wrap\">{}</pre>", p.text.replace('&', "&amp;").replace('<', "&lt;")))) {
                        let dir = self.files.join("tmp");
                        let _ = std::fs::create_dir_all(&dir);
                        let path = dir.join("view.html");
                        if std::fs::write(&path, html).is_ok() { ui_call("html", json!({ "path": path.to_string_lossy(), "images": self.s.remote_images })); }
                    },
                    other => { self.act_on(&r, other); }
                }
            }
            "move" => if let Some(r) = self.menu_row.clone() {
                let id_s = self.acct_id(r.acct);
                self.workers.send(&id_s, Cmd::Move { folder: r.folder.clone(), uid: r.h.uid, dest: id.to_string() });
                self.close_if_open(&r);
                self.rows.retain(|x| !x.is(&r));
                self.kit.toast("Moved");
            },
            "from" => if let Some(c) = &mut self.compose { if let Ok(i) = id.parse() { c.acct = i; } },
            _ => {}
        }
    }

    fn folders(&mut self, ui: &mut Ui) {
        let _ = header(ui, "Folders", false);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Inbox, "All inboxes", "").clicked() { self.scope = Scope::Unified; self.rebuild(); self.page = Page::Inbox; }
        });
        let mut pick = None;
        for (i, a) in self.accounts.iter().enumerate() {
            section(ui, &a.email);
            let folders = self.folders.get(i).map(Vec::as_slice).unwrap_or_default();
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                if folders.is_empty() { muted(ui, "Loading folders…"); }
                for (f, unread) in folders {
                    let ic = match f.role.as_str() { "inbox" => Icon::Inbox, "sent" => Icon::Send, "trash" => Icon::Trash, "archive" | "all" => Icon::Archive, "drafts" => Icon::Pencil, "starred" => Icon::Star, _ => Icon::Folder };
                    let sub = if *unread > 0 && f.role != "trash" && f.role != "junk" { format!("{unread} unread") } else { String::new() };
                    if nav_row(ui, ic, &f.label(), &sub).clicked() { pick = Some((i, f.name.clone())); }
                }
            });
        }
        if let Some((i, f)) = pick {
            let id = self.acct_id(i);
            self.workers.send(&id, Cmd::Sync { folder: f.clone(), prefetch: !self.metered });
            self.scope = Scope::Folder(i, f);
            self.rebuild();
            self.back.clear();
            self.page = Page::Inbox;
        }
    }

    fn compose_page(&mut self, ui: &mut Ui) {
        let Some(mut c) = self.compose.take() else { self.page = Page::Inbox; return };
        let act = c.ui(ui, &mut self.kit, &self.accounts, self.laptop);
        match act {
            compose::Act::Back => { self.compose = Some(c); self.leave_compose(); return; }
            compose::Act::Attach => { ui_call("pick_files", json!({})); }
            compose::Act::PickAccount(at) => {
                let items = self.accounts.iter().enumerate().map(|(i, a)| MenuItem::new(i.to_string(), a.email.clone(), Icon::Person)).collect();
                self.kit.menu("from", at, items);
            }
            compose::Act::Send => match c.outgoing() {
                Ok(o) => {
                    self.kit.text.end();
                    c.sending = self.workers.send(&self.acct_id(c.acct), Cmd::Send(Box::new(o)));
                    if !c.sending { self.kit.toast("Pick an account to send from"); }
                }
                Err(e) => self.kit.toast(&e),
            },
            compose::Act::Laptop => {
                // Cosmos Link sends files by content URI: attachments of a forwarded message need one first
                let mut saved = false;
                for a in &mut c.atts {
                    let Some(d) = &a.data else { continue };
                    match self.save_download(&a.name, &a.mime, d) {
                        Some(uri) => { a.uri = uri; a.data = None; saved = true; }
                        None => { self.kit.toast("Couldn't pass on the attachments"); self.compose = Some(c); return; }
                    }
                }
                let url = c.laptop_url();
                if c.atts.is_empty() { ui_call("link_url", json!({ "href": url })); }
                else { ui_call("link_send", json!({ "uris": c.atts.iter().map(|a| a.uri.clone()).collect::<Vec<_>>(), "open": false, "url_after": url })); }
                self.kit.toast(if saved { "Continuing on your laptop. Attachments are in Download/Galaxy Mail" } else { "Continuing on your laptop" });
                self.page = self.back.pop().unwrap_or(Page::Inbox);
                return;
            }
            compose::Act::None => {}
        }
        self.compose = Some(c);
    }

    fn setup_page(&mut self, ui: &mut Ui) {
        let Some(mut st) = self.setup.take() else { self.page = Page::Inbox; return };
        match st.ui(ui, &mut self.kit) {
            setup::Act::Back => { if !self.accounts.is_empty() { self.page = self.back.pop().unwrap_or(Page::Settings); } else { self.setup = Some(st); } return; }
            setup::Act::Done(a, pw) => {
                ui_call("secret_set", json!({ "id": a.id, "value": pw }));
                if crate::worker::password(&a.id).as_deref() != Some(pw.as_str()) {
                    st.error = "Android couldn't store the password safely, so the account wasn't added. Please try again.".into();
                    st.password = pw;
                    self.setup = Some(st);
                    return;
                }
                self.kit.toast(&format!("{} added", a.email));
                self.accounts.push(a);
                self.store.save_accounts(&self.accounts);
                self.workers.ensure(&self.accounts);
                self.sync_all();
                self.schedule();
                if self.s.notify && !self.notif_ok { ui_call("notif_request", json!({})); }
                self.back.clear();
                self.page = Page::Inbox;
                return;
            }
            setup::Act::None => {}
        }
        self.setup = Some(st);
    }

    fn settings(&mut self, ui: &mut Ui) {
        let _ = header(ui, "Settings", false);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut sched = false;
            if switch_row(ui, "New mail notifications", "Checks every 30 minutes or less often, while the app is closed", &mut self.s.notify) {
                sched = true;
                if self.s.notify && !self.notif_ok { ui_call("notif_request", json!({})); }
            }
            if switch_row(ui, "Check only on Wi-Fi", "Saves mobile data and battery", &mut self.s.wifi_only) { sched = true; }
            let mut changed = sched;
            changed |= switch_row(ui, "Images in original formatting", "Loads pictures from the internet (senders can see you opened it)", &mut self.s.remote_images);
            if changed { self.save(); }
            if sched { self.schedule(); }
        });
        if self.s.notify && !self.notif_ok {
            ui.add_space(6.0);
            if flat_button(ui, "Allow notifications").clicked() { ui_call("notif_request", json!({})); }
        }
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Person, "Accounts", &format!("{} account(s)", self.accounts.len())).clicked() { self.go(Page::Accounts); }
            if nav_row(ui, Icon::Gear, "More settings", "Check interval, updates, about").clicked() { self.go(Page::More); }
        });
    }

    fn accounts_page(&mut self, ui: &mut Ui) {
        if header(ui, "Accounts", true) { self.go_back(); return; }
        let mut remove = None;
        for (i, a) in self.accounts.iter().enumerate() {
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(&a.email).size(17.0));
                ui.label(RichText::new(format!("{} · {}", mailengine::account::preset(&a.provider).label, a.imap_host)).color(MUTED).size(13.5));
                if let Some(e) = self.errors.get(&a.id) { ui.add(egui::Label::new(RichText::new(e).color(WARN).size(13.5)).wrap()); }
                ui.add_space(4.0);
                if flat_button(ui, "Remove from this phone").clicked() { remove = Some(i); }
            });
            ui.add_space(8.0);
        }
        if let Some(i) = remove {
            self.remove_acct = Some(i);
            self.kit.confirm("remove_acct", "Remove this account?", "Mail stays on the server. The app password is deleted from this phone.", "Remove", true);
        }
        if primary(ui, "Add account").clicked() { self.setup = Some(Setup::new()); self.go(Page::Setup); }
    }

    fn more(&mut self, ui: &mut Ui) {
        if header(ui, "More settings", true) { self.go_back(); return; }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Check for new mail").size(17.0));
            muted(ui, "While the app is open, new mail arrives instantly.");
            for (m, label) in [(30, "Every 30 minutes"), (60, "Every hour"), (120, "Every 2 hours")] {
                if radio_row(ui, label, "", self.s.minutes == m).clicked() { self.s.minutes = m; self.save(); self.schedule(); }
            }
        });
        ui.add_space(10.0);
        let u = self.kit.update.clone();
        galaxykit::update::card(ui, &u, &mut self.kit.text, &mut self.kit.update_server);
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Battery, "Battery & memory", "What Cosmos Mail uses").clicked() { self.go(Page::Debug); }
            if nav_row(ui, Icon::Info, "About Cosmos Mail", "").clicked() { self.go(Page::About); }
        });
    }

    fn debug(&mut self, ui: &mut Ui) {
        if header(ui, "Battery & memory", true) { self.go_back(); return; }
        let st = self.workers.stats.lock().unwrap().clone();
        let j = ui_call("job_stats", json!({}));
        let last = j["last"].as_i64().unwrap_or(0);
        let rows = vec![
            ("Background checks".to_string(), format!("{} · every {} min{}", j["runs"].as_u64().unwrap_or(0), self.s.minutes, if self.s.wifi_only { ", Wi-Fi" } else { "" })),
            ("Last background check".to_string(), if last > 0 { format!("{} · {} ms", ago(last, now_ms()), j["last_ms"].as_u64().unwrap_or(0)) } else { "never".into() }),
            ("Syncs while open".to_string(), st.syncs.to_string()),
            ("Push wakeups (IDLE)".to_string(), st.idle_wakeups.to_string()),
            ("Server connections".to_string(), st.connects.to_string()),
            ("Messages downloaded".to_string(), st.bodies.to_string()),
            ("Mail stored on phone".to_string(), size(self.store.bytes_used())),
            ("Network".to_string(), if self.metered { "mobile data / metered".into() } else { "Wi-Fi".into() }),
        ];
        galaxykit::debug::screen(ui, &rows, "Target: no connection while closed except the scheduled check; IDLE only while the app is on screen.");
    }

    fn about(&mut self, ui: &mut Ui) {
        if header(ui, "About", true) { self.go_back(); return; }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Cosmos Mail").size(22.0).strong());
            ui.label(RichText::new(format!("Version {} · Cosmos Suite for phone", self.kit.update.current)).color(MUTED));
            ui.add_space(8.0);
            muted(ui, "App passwords are encrypted with a key kept in Android's Keystore. Mail is shown without remote images unless you ask for them.");
            muted(ui, "Continue on laptop hands your draft to Cosmos Mail on the laptop through Cosmos Link.");
        });
    }
}
