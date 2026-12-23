//! Cosmos Link screens. Layout adapts to width/height in points:
//! - cover: Z Flip FlexWindow (≈ 360 × 400 pt): status + four big quick actions, nothing else;
//! - phone: single column with a One UI bottom bar (Home / Transfers / Settings);
//! - wide (≥ 600 pt, landscape main screen): Home on the left, the other page on the right.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::text::{LayoutJob, TextWrapping};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, TextFormat, Ui};
use linkshared::*;
use serde_json::json;

use crate::android::{ui_call, REFRESH};
use crate::client::Client;
use crate::icons::{self, Icon};
use crate::theme::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page { Home, Transfers, Settings, More, Pair, Files, Apps, Calendars, Debug }

#[derive(Default, Clone)]
struct Perms { notifications: bool, nearby: bool, camera: bool, calendar: bool, listener: bool, doze_exempt: bool }

pub struct App {
    client: Client,
    page: Page,
    /// Right pane in wide mode.
    side: Page,
    back: Vec<Page>,
    insets: [f32; 4],
    perms: Perms,
    code: String,
    target: Option<Found>,
    toast: Option<(String, Instant)>,
    seen_seq: u64,
    confirm_unpair: bool,
    files_path: String,
}

impl App {
    pub fn new(client: Client) -> App {
        App { client, page: Page::Home, side: Page::Transfers, back: Vec::new(), insets: [0.0; 4], perms: Perms::default(),
              code: String::new(), target: None, toast: None, seen_seq: 0, confirm_unpair: false, files_path: String::new() }
    }

    fn go(&mut self, p: Page) {
        if self.page != p { self.back.push(self.page); self.page = p; }
    }

    fn go_back(&mut self) -> bool {
        match self.back.pop() { Some(p) => { self.page = p; true } None => false }
    }

    fn refresh_android(&mut self, ppp: f32) {
        let i = ui_call("insets", json!({}));
        let f = |k: &str| i[k].as_f64().unwrap_or(0.0) as f32 / ppp;
        self.insets = [f("left"), f("top"), f("right"), f("bottom")];
        let p = ui_call("perms", json!({}));
        let b = |k: &str| p[k].as_bool().unwrap_or(false);
        self.perms = Perms { notifications: b("notifications"), nearby: b("nearby"), camera: b("camera"),
                             calendar: b("calendar"), listener: b("listener"), doze_exempt: b("doze_exempt") };
    }

    fn set(&self, st: &UiState, f: impl FnOnce(&mut Settings)) {
        let mut s = st.settings.clone();
        f(&mut s);
        self.client.send(Cmd::SetSettings { settings: s });
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 1.0] }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if REFRESH.swap(false, Ordering::AcqRel) { self.refresh_android(ctx.pixels_per_point()); }
        let (st, connected_to_core) = self.client.snapshot();

        if st.message_seq != self.seen_seq {
            self.seen_seq = st.message_seq;
            if let Some(m) = &st.message { self.toast = Some((m.clone(), Instant::now())); }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::BrowserBack)) && !self.go_back() {
            if self.page != Page::Home { self.page = Page::Home; } else { ui_call("finish", json!({})); }
        }

        let screen = ctx.content_rect();
        let [l, t, r, b] = self.insets;
        let (w, h) = (screen.width() - l - r, screen.height() - t - b);
        let cover = h < 520.0 || w < 330.0;
        let wide = w >= 600.0 && !cover;
        let paired = !matches!(st.link, Link::Unpaired | Link::Pairing) || st.peer.is_some();
        let m = |v: f32| v.round().clamp(0.0, 127.0) as i8;

        if paired && !cover {
            let nav_frame = egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: m(l + 12.0), right: m(r + 12.0), top: 6, bottom: m(b + 6.0) });
            egui::Panel::bottom("nav").frame(nav_frame).show(ui, |ui| self.nav_bar(ui, wide));
        }
        let frame = egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: m(l + 16.0), right: m(r + 16.0), top: m(t + 10.0), bottom: m(if paired && !cover { 4.0 } else { b + 10.0 }) });
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            if !connected_to_core {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| { ui.spinner(); ui.label(RichText::new("Starting Cosmos Link…").color(MUTED)); });
                return;
            }
            if !paired && self.page != Page::Pair { self.page = Page::Pair; self.back.clear(); }
            if cover { return self.cover(ui, &st); }
            if wide && matches!(self.page, Page::Home | Page::Transfers | Page::Settings) {
                let half = (ui.available_width() - 16.0) / 2.0;
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(vec2(half, ui.available_height()), |ui| self.scroll(ui, "left", |s, ui| s.home(ui, &st)));
                    ui.add_space(16.0);
                    let side = if self.page == Page::Home { self.side } else { self.page };
                    ui.allocate_ui(vec2(half, ui.available_height()), |ui| self.scroll(ui, "right", |s, ui| s.page(ui, &st, side)));
                });
            } else {
                let p = self.page;
                self.scroll(ui, "main", |s, ui| s.page(ui, &st, p));
            }
        });
        self.toast_overlay(&ctx);
    }
}

// ====================================================================== pages

impl App {
    fn scroll(&mut self, ui: &mut Ui, id: &str, f: impl FnOnce(&mut Self, &mut Ui)) {
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| { f(self, ui); ui.add_space(12.0); });
    }

    fn page(&mut self, ui: &mut Ui, st: &UiState, p: Page) {
        match p {
            Page::Home => self.home(ui, st),
            Page::Transfers => self.transfers(ui, st),
            Page::Settings => self.settings(ui, st),
            Page::More => self.more(ui, st),
            Page::Pair => self.pair(ui, st),
            Page::Files => self.files(ui, st),
            Page::Apps => self.apps(ui, st),
            Page::Calendars => self.calendars(ui, st),
            Page::Debug => self.debug(ui, st),
        }
    }

    fn header(&mut self, ui: &mut Ui, title: &str, back: bool) {
        ui.horizontal(|ui| {
            if back && icon_button(ui, Icon::Back, 44.0).clicked() && !self.go_back() { self.page = Page::Home; }
            ui.label(RichText::new(title).size(28.0).strong());
        });
        ui.add_space(6.0);
    }

    fn status_line(st: &UiState) -> (String, Color32) {
        let name = st.peer.as_ref().map(|p| p.name.as_str()).unwrap_or("your laptop");
        match st.link {
            Link::Connected if st.transport == Transport::Hotspot => ("Connected over your hotspot · no mobile data used for transfers".into(), GOOD),
            Link::Connected => ("Connected".into(), GOOD),
            Link::Connecting => (format!("Connecting to {name}…"), MUTED),
            Link::Searching => (format!("Looking for {name}…"), MUTED),
            Link::Pairing => ("Pairing…".into(), ACCENT_TEXT),
            Link::NoNetwork => ("Waiting for Wi-Fi".into(), MUTED),
            Link::Offline => ("Not connected · reconnects on Wi-Fi".into(), MUTED),
            Link::Unpaired => ("Not paired".into(), MUTED),
        }
    }

    fn laptop_card(&mut self, ui: &mut Ui, st: &UiState, compact: bool) {
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (status, col) = Self::status_line(st);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(14), ACCENT_BG);
                icons::paint(ui.painter(), r.shrink(9.0), Icon::Laptop, ACCENT_TEXT);
                ui.vertical(|ui| {
                    let name = st.peer.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| "Your laptop".into());
                    ui.label(RichText::new(name).size(20.0).strong());
                    if let Some(p) = &st.peer {
                        if let Some(pct) = p.battery {
                            ui.horizontal(|ui| {
                                let (br, _) = ui.allocate_exact_size(vec2(30.0, 15.0), Sense::hover());
                                icons::battery(ui.painter(), br, pct, p.charging.unwrap_or(false));
                                let ch = if p.charging == Some(true) { " · charging" } else { "" };
                                ui.label(RichText::new(format!("{pct}%{ch}")).color(MUTED).size(15.0));
                            });
                        } else if !compact && !p.model.is_empty() {
                            ui.label(RichText::new(&p.model).color(MUTED).size(15.0));
                        }
                    }
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.5, col);
                ui.add(egui::Label::new(RichText::new(status).color(if col == GOOD { TEXT } else { MUTED }).size(15.0)).wrap());
            });
            if st.power_save && !compact {
                ui.label(RichText::new("Power saving is on: only files and notifications sync").color(MUTED).size(14.0));
            }
        });
    }

    fn ringing(&mut self, ui: &mut Ui, st: &UiState) {
        if !st.ringing { return; }
        if big_button(ui, "Stop ringing", WARN, Color32::BLACK).clicked() { self.client.send(Cmd::RingStop); }
        ui.add_space(6.0);
    }

    fn actions(&mut self, ui: &mut Ui, st: &UiState, cover: bool) {
        let ok = st.link == Link::Connected;
        let w = (ui.available_width() - 10.0) / 2.0;
        let h = if cover { ((ui.available_height() - 10.0) / 2.0).clamp(70.0, 130.0) } else { 104.0 };
        let mut clicked = None;
        ui.horizontal(|ui| {
            if tile(ui, vec2(w, h), Icon::Send, "Send files", true).clicked() { clicked = Some(0); }
            if tile(ui, vec2(w, h), Icon::Clipboard, "Send clipboard", ok).clicked() { clicked = Some(1); }
        });
        ui.horizontal(|ui| {
            if tile(ui, vec2(w, h), Icon::Bell, "Find laptop", ok).clicked() { clicked = Some(2); }
            if tile(ui, vec2(w, h), Icon::Folder, "Files on laptop", ok).clicked() { clicked = Some(3); }
        });
        match clicked {
            Some(0) => { ui_call("pick", json!({})); }
            Some(1) => {
                // Our activity has focus, so Android lets us read the clipboard here.
                let text = ui_call("read_clip", json!({}))["text"].as_str().unwrap_or_default().to_string();
                self.client.send(Cmd::SendClip { text });
            }
            Some(2) => self.client.send(Cmd::FindLaptop),
            Some(3) => {
                self.files_path.clear();
                self.client.send(Cmd::Browse { path: String::new() });
                self.go(Page::Files);
            }
            _ => {}
        }
    }

    fn cover(&mut self, ui: &mut Ui, st: &UiState) {
        let (status, col) = Self::status_line(st);
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.5, col);
            let name = st.peer.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| "Cosmos Link".into());
            let batt = st.peer.as_ref().and_then(|p| p.battery).map(|b| format!(" · {b}%")).unwrap_or_default();
            ui.label(RichText::new(format!("{name}{batt}")).strong());
        });
        if st.link != Link::Connected {
            ui.add(egui::Label::new(RichText::new(status).color(MUTED).size(14.0)).wrap());
        }
        if st.link == Link::Unpaired || st.peer.is_none() {
            ui.add_space(8.0);
            ui.add(egui::Label::new("Open Cosmos Link on the main screen to pair with your laptop.").wrap());
            return;
        }
        self.ringing(ui, st);
        self.actions(ui, st, true);
    }

    fn home(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Cosmos Link", false);
        self.ringing(ui, st);
        if !self.perms.notifications { warn_row(ui, "Allow notifications to see transfer progress", "notifications"); }
        self.laptop_card(ui, st, false);
        ui.add_space(4.0);
        self.actions(ui, st, false);
        if let Some(mp) = st.laptop_media.clone() {
            ui.add_space(4.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Playing on your laptop").color(MUTED).size(14.0));
                ui.label(RichText::new(if mp.title.is_empty() { "Media" } else { &mp.title }).strong());
                if !mp.artist.is_empty() { ui.label(RichText::new(&mp.artist).color(MUTED)); }
                ui.horizontal(|ui| {
                    if icon_button(ui, Icon::Prev, 52.0).clicked() { self.client.send(Cmd::MediaCmd { cmd: "prev".into() }); }
                    let (ic, cmd) = if mp.playing { (Icon::Pause, "pause") } else { (Icon::Play, "play") };
                    if icon_button(ui, ic, 52.0).clicked() { self.client.send(Cmd::MediaCmd { cmd: cmd.into() }); }
                    if icon_button(ui, Icon::Next, 52.0).clicked() { self.client.send(Cmd::MediaCmd { cmd: "next".into() }); }
                });
            });
        }
        let active: Vec<&Transfer> = st.transfers.iter().filter(|t| matches!(t.state, TState::Active | TState::Waiting)).take(3).collect();
        if !active.is_empty() {
            section(ui, "Transfers");
            for t in active { self.transfer_row(ui, t); }
        }
    }

    fn transfers(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Transfers", false);
        if st.transfers.is_empty() {
            ui.label(RichText::new("Files you send or receive show up here. Received files are saved to Download/Galaxy Share.").color(MUTED));
            return;
        }
        for t in &st.transfers { self.transfer_row(ui, t); }
        if st.transfers.iter().any(|t| !matches!(t.state, TState::Active | TState::Waiting)) {
            ui.add_space(6.0);
            if flat_button(ui, "Clear finished").clicked() { self.client.send(Cmd::ClearTransfers); }
        }
    }

    fn transfer_row(&mut self, ui: &mut Ui, t: &Transfer) {
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(vec2(w, 76.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(R_ITEM), if resp.is_pointer_button_down_on() { HOVER } else { CARD });
        let ic = Rect::from_min_size(r.min + vec2(14.0, 18.0), vec2(40.0, 40.0));
        p.rect_filled(ic, CornerRadius::same(12), INNER);
        icons::paint(p, ic.shrink(9.0), if t.incoming { Icon::File } else { Icon::Send }, ACCENT_TEXT);
        let tx = r.left() + 66.0;
        let action_w = 84.0;
        text1(p, pos2(tx, r.top() + 14.0), &t.name, 16.5, TEXT, r.right() - tx - action_w);
        let sub = match (&t.note, t.state) {
            // relay-server transfers say where they are ("Waiting on relay server · …")
            (Some(n), TState::Waiting | TState::Done) if !n.is_empty() => n.clone(),
            (Some(n), TState::Active) if !n.is_empty() => format!("{n} · {} of {}", size(t.done), size(t.size)),
            _ => match t.state {
                TState::Active => format!("{} of {} · {}/s", size(t.done), size(t.size), size(t.rate)),
                TState::Waiting => if t.incoming { "Waiting".into() } else { "Waiting for your laptop".into() },
                TState::Done => if t.incoming { "Saved to Download/Galaxy Share".into() } else { "Sent".into() },
                TState::Failed => t.error.clone().unwrap_or_else(|| "Failed".into()),
                TState::Cancelled => "Cancelled".into(),
            },
        };
        text1(p, pos2(tx, r.top() + 38.0), &sub, 14.0, if t.state == TState::Failed { WARN } else { MUTED }, r.right() - tx - action_w);
        if matches!(t.state, TState::Active | TState::Waiting) {
            let bar = Rect::from_min_size(pos2(tx, r.bottom() - 14.0), vec2(r.right() - tx - action_w, 4.0));
            p.rect_filled(bar, CornerRadius::same(2), INNER);
            let f = if t.size == 0 { 0.0 } else { t.done as f32 / t.size as f32 };
            p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * f.clamp(0.0, 1.0), 4.0)), CornerRadius::same(2), ACCENT);
        }
        let btn = Rect::from_min_size(pos2(r.right() - action_w, r.top() + 18.0), vec2(action_w - 12.0, 40.0));
        let label = match t.state { TState::Active | TState::Waiting => Some("Cancel"), TState::Done if t.uri.is_some() => Some("Open"), _ => None };
        if let Some(label) = label {
            let b = ui.interact(btn, ui.scope_id().with(("xfer", &t.id)), Sense::click());
            ui.painter().rect_filled(btn, CornerRadius::same(20), if b.is_pointer_button_down_on() { HOVER } else { ACCENT_BG });
            ui.painter().text(btn.center(), Align2::CENTER_CENTER, label, FontId::proportional(15.0), ACCENT_TEXT);
            if b.clicked() {
                if label == "Cancel" { self.client.send(Cmd::Cancel { id: t.id.clone() }); }
                else if let Some(u) = &t.uri { ui_call("open", json!({ "uri": u, "mime": t.mime })); }
            }
        }
        ui.add_space(2.0);
    }

    fn files(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Files on laptop", true);
        if st.link != Link::Connected { ui.label(RichText::new("Not connected to your laptop.").color(MUTED)); return; }
        let Some(l) = &st.listing else { ui.spinner(); return; };
        if !l.path.is_empty() {
            ui.label(RichText::new(&l.path).color(MUTED).size(14.0));
            if nav_row(ui, Icon::Back, "Up", "").clicked() {
                let up = parent(&l.path);
                self.client.send(Cmd::Browse { path: up });
            }
        }
        if l.loading { ui.spinner(); return; }
        if l.entries.is_empty() {
            ui.label(RichText::new(if l.path.is_empty() {
                "No shared folders yet. On the laptop: Cosmos Share → Settings → Folders shared with the phone."
            } else { "This folder is empty." }).color(MUTED));
        }
        for e in &l.entries {
            let full = if l.path.is_empty() { e.name.clone() } else { format!("{}/{}", l.path.trim_end_matches(['/', '\\']), e.name) };
            if e.dir {
                if nav_row(ui, Icon::Folder, &e.name, "").clicked() { self.client.send(Cmd::Browse { path: full }); }
            } else if nav_row(ui, Icon::File, &e.name, &format!("{} · tap to download", size(e.size))).clicked() {
                self.client.send(Cmd::Get { path: full });
            }
        }
    }

    fn pair(&mut self, ui: &mut Ui, st: &UiState) {
        let repair = st.peer.is_some();
        self.header(ui, if repair { "Pair a laptop" } else { "Welcome to Cosmos Link" }, repair);
        ui.add(egui::Label::new(RichText::new("On the laptop, open Cosmos Share → Pair phone.").color(MUTED)).wrap());
        ui.add_space(8.0);
        if let Some(status) = &st.pair_status {
            let mut dismiss = false;
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                if st.pair_error {
                    ui.label(RichText::new("Pairing didn't work").strong().color(WARN));
                    ui.add(egui::Label::new(RichText::new(status)).wrap());
                    if big_button(ui, "Try again", ACCENT, Color32::WHITE).clicked() { dismiss = true; }
                } else {
                    ui.horizontal(|ui| { ui.spinner(); ui.add(egui::Label::new(status.as_str()).wrap()); });
                }
            });
            if dismiss { self.client.send(Cmd::PairDismiss); }
            if !st.pair_error || !dismiss { return; }
        }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                icons::paint(ui.painter(), r, Icon::Qr, ACCENT_TEXT);
                ui.label(RichText::new("Scan the QR code").strong());
            });
            ui.add(egui::Label::new(RichText::new("The camera only reads the code.").color(MUTED).size(14.0)).wrap());
            if big_button(ui, "Scan QR code", ACCENT, Color32::WHITE).clicked() { ui_call("scan", json!({})); }
        });
        ui.add_space(4.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Or type the 6-digit code").strong());
            match self.target.clone() {
                None => {
                    if st.found.is_empty() {
                        ui.add(egui::Label::new(RichText::new("Find your laptop on this Wi-Fi first.").color(MUTED).size(14.0)).wrap());
                    }
                    for f in &st.found {
                        if nav_row(ui, Icon::Laptop, &f.name, &f.host).clicked() { self.target = Some(f.clone()); self.code.clear(); }
                    }
                    if flat_button(ui, "Search for laptops").clicked() {
                        if !self.perms.nearby { ui_call("request", json!({ "perm": "nearby" })); }
                        self.client.send(Cmd::Discover);
                    }
                }
                Some(f) => {
                    ui.label(RichText::new(format!("Code shown on {}", f.name)).color(MUTED).size(14.0));
                    code_boxes(ui, &self.code);
                    if let Some(k) = keypad(ui) {
                        match k {
                            'x' => { self.code.pop(); }
                            c if self.code.len() < 6 => self.code.push(c),
                            _ => {}
                        }
                    }
                    ui.horizontal(|ui| {
                        if flat_button(ui, "Back").clicked() { self.target = None; }
                        if self.code.len() == 6 && big_button(ui, "Pair", ACCENT, Color32::WHITE).clicked() {
                            self.client.send(Cmd::PairCode { host: f.host.clone(), id: f.id.clone(), code: self.code.clone() });
                            self.code.clear();
                            self.target = None;
                        }
                    });
                }
            }
        });
    }

    /// Three switches and "More settings": everything else is one tap further.
    fn settings(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Settings", false);
        let s = st.settings.clone();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut v = s.clip_sync;
            if switch_row(ui, "Clipboard", "Text copied on the laptop appears here", &mut v) {
                self.set(st, |x| x.clip_sync = v);
            }
            let mut v = s.notif_fwd;
            if switch_row(ui, "Notifications on laptop", "Read and reply on your laptop", &mut v) {
                if v && !self.perms.listener { ui_call("listener_settings", json!({})); }
                self.set(st, |x| x.notif_fwd = v);
            }
            if s.notif_fwd {
                if !self.perms.listener { warn_row(ui, "Allow notification access", "listener_settings"); }
                if nav_row(ui, Icon::Bell, "Choose apps", &format!("{} apps", st.apps.iter().filter(|a| a.forwarded).count())).clicked() { self.go(Page::Apps); }
            }
            let mut v = s.cal_sync;
            if switch_row(ui, "Calendar on laptop", "Your phone calendars, editable on the laptop", &mut v) {
                if v && !self.perms.calendar { ui_call("request", json!({ "perm": "calendar" })); }
                self.set(st, |x| x.cal_sync = v);
            }
            if s.cal_sync {
                if !self.perms.calendar { warn_row(ui, "Allow calendar access", "calendar"); }
                if nav_row(ui, Icon::File, "Choose calendars", &format!("{}", s.cal_ids.len())).clicked() { self.go(Page::Calendars); }
            }
        });
        ui.add_space(4.0);
        // Cosmos Relay: one switch + one status line (set up from the laptop).
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut v = s.relay;
            if switch_row(ui, "Relay server", &st.relay.line, &mut v) { self.set(st, |x| x.relay = v); }
            if s.relay && st.relay.available {
                let mut m = s.relay_mobile;
                if switch_row(ui, "Also use mobile data", "Off: only on Wi-Fi", &mut m) { self.set(st, |x| x.relay_mobile = m); }
            }
        });
        ui.add_space(4.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Gear, "More settings", "").clicked() { self.go(Page::More); }
        });
    }

    fn more(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "More settings", true);
        let s = st.settings.clone();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut v = s.media;
            if switch_row(ui, "Media controls", "Control music between phone and laptop", &mut v) { self.set(st, |x| x.media = v); }
            let mut v = s.battery;
            if switch_row(ui, "Phone battery on laptop", "Sent only when the level changes", &mut v) { self.set(st, |x| x.battery = v); }
            let mut v = s.keep_doze;
            if switch_row(ui, "Stay connected while asleep", "Uses more battery. Off is recommended.", &mut v) {
                if v && !self.perms.doze_exempt { ui_call("doze_request", json!({})); }
                if !v && self.perms.doze_exempt { ui_call("doze_settings", json!({})); }
                self.set(st, |x| x.keep_doze = v);
            }
        });
        section(ui, "Permissions");
        self.permissions(ui);
        section(ui, "Laptop");
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let name = st.peer.as_ref().map(|p| p.name.clone()).unwrap_or_default();
            ui.label(RichText::new(name).strong());
            ui.label(RichText::new(format!("This phone: {} · key {}", s.device_name, short(&st.phone_fp))).color(MUTED).size(13.0));
            if self.confirm_unpair {
                ui.add(egui::Label::new("Unpair? You'll need the code again to reconnect.").wrap());
                ui.horizontal(|ui| {
                    if flat_button(ui, "Keep").clicked() { self.confirm_unpair = false; }
                    if big_button(ui, "Unpair", WARN, Color32::BLACK).clicked() { self.client.send(Cmd::Unpair); self.confirm_unpair = false; }
                });
            } else {
                ui.horizontal(|ui| {
                    if flat_button(ui, "Pair another laptop").clicked() { self.go(Page::Pair); }
                    if flat_button(ui, "Unpair").clicked() { self.confirm_unpair = true; }
                });
            }
        });
        section(ui, "About");
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Gear, "Battery & memory", "").clicked() { self.go(Page::Debug); }
            if nav_row(ui, Icon::Folder, "Received files", "Download/Galaxy Share").clicked() { ui_call("downloads", json!({})); }
            if nav_row(ui, Icon::Phone, "App info", "").clicked() { ui_call("app_settings", json!({})); }
        });
    }

    /// Each permission with why we need it, asked only when the user taps.
    fn permissions(&mut self, ui: &mut Ui) {
        let p = self.perms.clone();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            perm_row(ui, "Notifications", "Show transfer progress", p.notifications, "notifications");
            perm_row(ui, "Nearby Wi-Fi devices", "Find your laptop on Wi-Fi", p.nearby, "nearby");
            perm_row(ui, "Camera", "Scan the pairing code", p.camera, "camera");
            perm_row(ui, "Calendar", "Only for Calendar on laptop", p.calendar, "calendar");
            perm_row(ui, "Notification access", "Greyed out? App info → ⋮ → Allow restricted settings", p.listener, "listener_settings");
        });
    }

    fn apps(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Apps on the laptop", true);
        ui.add(egui::Label::new(RichText::new("Banking and sign-in apps start off.").color(MUTED).size(14.0)).wrap());
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            for a in &st.apps {
                let mut on = a.forwarded;
                let desc = if a.sensitive { "Banking or sign-in app" } else { "" };
                if switch_row(ui, &a.label, desc, &mut on) {
                    let pkg = a.pkg.clone();
                    let sensitive = a.sensitive;
                    self.set(st, |s| {
                        s.notif_excluded.retain(|p| *p != pkg);
                        s.notif_allowed.retain(|p| *p != pkg);
                        if !on { s.notif_excluded.push(pkg.clone()); } else if sensitive { s.notif_allowed.push(pkg.clone()); }
                    });
                }
            }
        });
    }

    fn calendars(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Calendars", true);
        if st.calendars.is_empty() {
            ui.add(egui::Label::new(RichText::new(if self.perms.calendar { "No calendars found yet." } else { "Allow calendar access to choose calendars." }).color(MUTED)).wrap());
            if !self.perms.calendar && flat_button(ui, "Allow calendar access").clicked() { ui_call("request", json!({ "perm": "calendar" })); }
            return;
        }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            for c in &st.calendars {
                let account = if c.account_type == "com.osp.app.signin" { "Samsung account".to_string() } else { c.account.clone() };
                let desc = if c.writable { account } else { format!("{account} · read-only") };
                let mut on = c.synced;
                let color = Color32::from_rgb((c.color >> 16) as u8, (c.color >> 8) as u8, c.color as u8);
                let resp = ui.horizontal(|ui| {
                    let (d, _) = ui.allocate_exact_size(vec2(12.0, 24.0), Sense::hover());
                    ui.painter().circle_filled(d.center(), 6.0, color);
                    switch_row(ui, &c.name, &desc, &mut on)
                }).inner;
                if resp {
                    let id = c.id.clone();
                    self.set(st, |s| { s.cal_ids.retain(|x| *x != id); if on { s.cal_ids.push(id.clone()); } });
                }
            }
        });
    }

    fn debug(&mut self, ui: &mut Ui, st: &UiState) {
        self.header(ui, "Battery & memory", true);
        let s = &st.stats;
        let rows = [
            ("Service uptime", dur(s.uptime_s)),
            ("Service memory (PSS)", format!("{:.1} MB", s.pss_kb as f64 / 1024.0)),
            ("Core wakeups", format!("{} ({:.2}/min)", s.wakeups, s.wakeups as f64 / (s.uptime_s.max(60) as f64 / 60.0))),
            ("Android events handled", s.java_events.to_string()),
            ("Sent", size(s.bytes_sent)),
            ("Received", size(s.bytes_recv)),
            ("Connections", s.connects.to_string()),
            ("Notifications sent", format!("{} ({} merged in batches)", s.notifs_sent, s.notifs_batched)),
            ("Wakelock time (transfers only)", dur(s.wakelock_ms / 1000)),
            ("Power saving", if st.power_save { "on".into() } else { "off".into() }),
            ("Network", match (st.wifi, st.hotspot) { (true, true) => "Wi-Fi + hotspot".into(), (true, false) => "Wi-Fi".into(), (false, true) => "Hotspot".into(), _ => "none (no attempts)".into() }),
        ];
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (k, v) in rows {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).color(MUTED).size(15.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(v).size(15.0)));
                });
            }
        });
        ui.add(egui::Label::new(RichText::new("Target: service under 25 MB, almost no wakeups while idle.").color(MUTED).size(13.0)).wrap());
        section(ui, "Connection log");
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if st.log.is_empty() { ui.label(RichText::new("Nothing yet").color(MUTED)); }
            for line in st.log.iter().rev().take(40) {
                ui.add(egui::Label::new(RichText::new(line).size(13.0).color(MUTED)).wrap());
            }
        });
        if flat_button(ui, "Share log").clicked() {
            let text = st.log.join("\n");
            ui_call("share_text", json!({ "text": text }));
        }
    }

    fn nav_bar(&mut self, ui: &mut Ui, wide: bool) {
        let items = [(Page::Home, Icon::Laptop, "Home"), (Page::Transfers, Icon::Transfers, "Transfers"), (Page::Settings, Icon::Gear, "Settings")];
        let w = ui.available_width() / items.len() as f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (p, ic, label) in items {
                // Sub-pages (More settings, apps, calendars …) belong to their section.
                let section = match self.page { Page::More | Page::Apps | Page::Calendars | Page::Debug => Page::Settings, Page::Files => Page::Home, x => x };
                let active = if wide && self.page == Page::Home { p == Page::Home || p == self.side } else { section == p };
                let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
                let pill = Rect::from_center_size(r.center() - vec2(0.0, 10.0), vec2(56.0, 30.0));
                if active { ui.painter().rect_filled(pill, CornerRadius::same(15), ACCENT_BG); }
                let col = if active { ACCENT_TEXT } else { MUTED };
                icons::paint(ui.painter(), Rect::from_center_size(pill.center(), vec2(22.0, 22.0)), ic, col);
                ui.painter().text(pos2(r.center().x, r.bottom() - 9.0), Align2::CENTER_CENTER, label, FontId::proportional(13.0), col);
                if resp.clicked() {
                    self.back.clear();
                    if wide && p != Page::Home { self.side = p; self.page = Page::Home; } else { self.page = p; }
                }
            }
        });
    }

    fn toast_overlay(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = self.toast.clone() else { return };
        let left = Duration::from_secs(3).saturating_sub(at.elapsed());
        if left.is_zero() { self.toast = None; return; }
        ctx.request_repaint_after(left);
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Foreground).interactable(false)
            .fixed_pos(pos2(screen.left() + 24.0, screen.bottom() - self.insets[3] - 140.0))
            .show(ctx, |ui| {
                egui::Frame::new().fill(INNER).corner_radius(CornerRadius::same(20)).inner_margin(egui::Margin::symmetric(18, 12)).show(ui, |ui| {
                    ui.set_max_width(screen.width() - 48.0);
                    ui.add(egui::Label::new(RichText::new(msg).size(15.0)).wrap());
                });
            });
    }
}

// ====================================================================== widgets

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).color(ACCENT_TEXT).size(15.0).strong());
}

/// Single-line text, ellipsised at `max_w`.
fn text1(p: &egui::Painter, pos: egui::Pos2, s: &str, size: f32, color: Color32, max_w: f32) {
    let mut job = LayoutJob::single_section(s.to_string(), TextFormat::simple(FontId::proportional(size), color));
    job.wrap = TextWrapping::truncate_at_width(max_w.max(10.0));
    let g = p.layout_job(job);
    p.galley(pos, g, color);
}

fn tile(ui: &mut Ui, size: egui::Vec2, icon: Icon, label: &str, enabled: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let down = enabled && resp.is_pointer_button_down_on();
    p.rect_filled(r, CornerRadius::same(R_CARD), if down { HOVER } else { CARD });
    let col = if enabled { ACCENT_TEXT } else { MUTED.gamma_multiply(0.6) };
    let ic = Rect::from_min_size(r.min + vec2(16.0, 16.0), vec2(36.0, 36.0));
    p.rect_filled(ic, CornerRadius::same(12), if enabled { ACCENT_BG } else { INNER });
    icons::paint(p, ic.shrink(8.0), icon, col);
    text1(p, pos2(r.left() + 16.0, r.bottom() - 34.0), label, 16.5, if enabled { TEXT } else { MUTED }, r.width() - 24.0);
    resp
}

fn icon_button(ui: &mut Ui, icon: Icon, s: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(s, s), Sense::click());
    if resp.is_pointer_button_down_on() { ui.painter().circle_filled(r.center(), s / 2.0, HOVER); }
    icons::paint(ui.painter(), r.shrink(s * 0.25), icon, TEXT);
    resp
}

fn big_button(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w.min(420.0), 54.0), Sense::click());
    let fill = if resp.is_pointer_button_down_on() { fill.gamma_multiply(0.8) } else { fill };
    ui.painter().rect_filled(r, CornerRadius::same(27), fill);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(17.0), fg);
    resp
}

fn flat_button(ui: &mut Ui, text: &str) -> egui::Response {
    let galley_w = text.chars().count() as f32 * 9.0 + 36.0;
    let (r, resp) = ui.allocate_exact_size(vec2(galley_w.max(96.0), 48.0), Sense::click());
    ui.painter().rect_filled(r, CornerRadius::same(24), if resp.is_pointer_button_down_on() { HOVER } else { INNER });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(16.0), ACCENT_TEXT);
    resp
}

fn nav_row(ui: &mut Ui, icon: Icon, title: &str, sub: &str) -> egui::Response {
    let w = ui.available_width();
    let h = if sub.is_empty() { ROW } else { 64.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let p = ui.painter();
    if resp.is_pointer_button_down_on() { p.rect_filled(r, CornerRadius::same(R_ITEM), HOVER); }
    icons::paint(p, Rect::from_min_size(pos2(r.left() + 6.0, r.center().y - 13.0), vec2(26.0, 26.0)), icon, ACCENT_TEXT);
    let tx = r.left() + 44.0;
    if sub.is_empty() {
        text1(p, pos2(tx, r.center().y - 11.0), title, 17.0, TEXT, r.right() - tx - 30.0);
    } else {
        text1(p, pos2(tx, r.top() + 10.0), title, 17.0, TEXT, r.right() - tx - 30.0);
        text1(p, pos2(tx, r.top() + 35.0), sub, 14.0, MUTED, r.right() - tx - 30.0);
    }
    icons::paint(p, Rect::from_min_size(pos2(r.right() - 26.0, r.center().y - 9.0), vec2(18.0, 18.0)), Icon::Chevron, MUTED);
    resp
}

/// One UI switch row; returns true when toggled.
fn switch_row(ui: &mut Ui, title: &str, desc: &str, on: &mut bool) -> bool {
    let w = ui.available_width();
    let text_w = w - 70.0;
    let font = FontId::proportional(14.0);
    let desc_g = (!desc.is_empty()).then(|| ui.painter().layout(desc.to_string(), font, MUTED, text_w));
    let h = 30.0 + desc_g.as_ref().map(|g| g.size().y + 6.0).unwrap_or(0.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, h.max(ROW)), Sense::click());
    let p = ui.painter();
    text1(p, pos2(r.left(), r.top() + 6.0), title, 17.0, TEXT, text_w);
    if let Some(g) = desc_g { p.galley(pos2(r.left(), r.top() + 32.0), g, MUTED); }
    let track = Rect::from_center_size(pos2(r.right() - 28.0, r.top() + 18.0), vec2(50.0, 28.0));
    let t = ui.ctx().animate_bool(resp.id, *on);
    p.rect_filled(track, CornerRadius::same(14), Color32::from(egui::lerp(egui::Rgba::from(INNER)..=egui::Rgba::from(ACCENT), t)));
    let x = egui::lerp(track.left() + 14.0..=track.right() - 14.0, t);
    p.circle_filled(pos2(x, track.center().y), 10.0, Color32::WHITE);
    ui.add_space(4.0);
    if resp.clicked() { *on = !*on; true } else { false }
}

fn perm_row(ui: &mut Ui, title: &str, why: &str, granted: bool, op: &str) {
    let w = ui.available_width();
    let g = ui.painter().layout(why.to_string(), FontId::proportional(14.0), MUTED, w - 110.0);
    let h = (32.0 + g.size().y + 8.0).max(ROW);
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter();
    text1(p, pos2(r.left(), r.top() + 6.0), title, 17.0, TEXT, w - 110.0);
    p.galley(pos2(r.left(), r.top() + 32.0), g, MUTED);
    let btn = Rect::from_min_size(pos2(r.right() - 96.0, r.top() + 6.0), vec2(96.0, 40.0));
    if granted {
        icons::paint(ui.painter(), Rect::from_center_size(btn.center(), vec2(24.0, 24.0)), Icon::Check, GOOD);
    } else {
        let b = ui.interact(btn, ui.scope_id().with(("perm", op)), Sense::click());
        ui.painter().rect_filled(btn, CornerRadius::same(20), if b.is_pointer_button_down_on() { HOVER } else { ACCENT_BG });
        ui.painter().text(btn.center(), Align2::CENTER_CENTER, "Allow", FontId::proportional(15.0), ACCENT_TEXT);
        if b.clicked() {
            if op == "listener_settings" { ui_call("listener_settings", json!({})); } else { ui_call("request", json!({ "perm": op })); }
        }
    }
}

fn warn_row(ui: &mut Ui, text: &str, op: &str) {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 48.0), Sense::click());
    ui.painter().rect_filled(r, CornerRadius::same(R_ITEM), ACCENT_BG);
    text1(ui.painter(), pos2(r.left() + 14.0, r.center().y - 10.0), text, 15.0, ACCENT_TEXT, w - 28.0);
    if resp.clicked() {
        if op == "listener_settings" { ui_call(op, json!({})); } else { ui_call("request", json!({ "perm": op })); }
    }
}

fn code_boxes(ui: &mut Ui, code: &str) {
    let w = ui.available_width().min(380.0);
    let bw = (w - 5.0 * 8.0) / 6.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, bw * 1.2), Sense::hover());
    for i in 0..6 {
        let b = Rect::from_min_size(pos2(r.left() + i as f32 * (bw + 8.0), r.top()), vec2(bw, bw * 1.2));
        let cur = i == code.len();
        ui.painter().rect(b, CornerRadius::same(12), INNER, if cur { Stroke::new(2.0, ACCENT) } else { Stroke::NONE }, egui::StrokeKind::Inside);
        if let Some(c) = code.chars().nth(i) {
            ui.painter().text(b.center(), Align2::CENTER_CENTER, c, FontId::proportional(26.0), TEXT);
        }
    }
}

/// Numeric keypad (no soft keyboard needed). Returns a digit or 'x' for delete.
fn keypad(ui: &mut Ui) -> Option<char> {
    let keys = ["123", "456", "789", " 0x"];
    let w = ui.available_width().min(380.0);
    let kw = (w - 2.0 * 8.0) / 3.0;
    let mut out = None;
    for row in keys {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for k in row.chars() {
                let (r, resp) = ui.allocate_exact_size(vec2(kw, 54.0), if k == ' ' { Sense::hover() } else { Sense::click() });
                if k == ' ' { continue; }
                ui.painter().rect_filled(r, CornerRadius::same(18), if resp.is_pointer_button_down_on() { HOVER } else { INNER });
                if k == 'x' { icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)), Icon::Close, TEXT); }
                else { ui.painter().text(r.center(), Align2::CENTER_CENTER, k, FontId::proportional(24.0), TEXT); }
                if resp.clicked() { out = Some(k); }
            }
        });
    }
    out
}

fn size(b: u64) -> String {
    let b = b as f64;
    if b < 1024.0 { format!("{b:.0} B") } else if b < 1048576.0 { format!("{:.0} KB", b / 1024.0) }
    else if b < 1073741824.0 { format!("{:.1} MB", b / 1048576.0) } else { format!("{:.2} GB", b / 1073741824.0) }
}

fn dur(s: u64) -> String {
    if s < 3600 { format!("{} min", s / 60) } else if s < 86400 { format!("{} h {} min", s / 3600, s % 3600 / 60) } else { format!("{} d {} h", s / 86400, s % 86400 / 3600) }
}

fn short(fp: &str) -> String { fp.chars().take(8).collect() }

fn parent(path: &str) -> String {
    let p = path.trim_end_matches(['/', '\\']);
    match p.rfind(['/', '\\']) { Some(i) => p[..i].to_string(), None => String::new() }
}
