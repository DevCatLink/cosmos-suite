//! Cosmos AI home: the claude.ai accounts on this phone. Two sections (Accounts · Settings).
//! Every account opens in its own process with its own WebView data (separate sign-in); this
//! screen only manages them. Nothing here talks to claude.ai.

use std::path::PathBuf;

use egui::{pos2, vec2, Color32, CornerRadius, Rect, RichText, Sense, Ui, UiBuilder};
use galaxykit::icons::{self, Icon};
use galaxykit::jvm::ui_call;
use galaxykit::text::{self, Kind};
use galaxykit::theme::*;
use galaxykit::widgets::*;
use galaxykit::{Kit, MenuItem};
use serde::{Deserialize, Serialize};
use serde_json::json;

const MAX: usize = 5;
const COLORS: [[u8; 3]; 6] = [[0x3E, 0x91, 0xFF], [0x4C, 0xD9, 0x7B], [0xFF, 0x8A, 0x65], [0xB3, 0x88, 0xFF], [0xFF, 0xC8, 0x57], [0xFF, 0x6B, 0x9A]];

#[derive(Serialize, Deserialize, Clone)]
struct Account { slot: usize, name: String, color: [u8; 3] }

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Data { remember_tabs: bool, accounts: Vec<Account> }

impl Default for Data { fn default() -> Self { Data { remember_tabs: true, accounts: Vec::new() } } }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page { Accounts, Edit, Settings, More, Debug, About }

pub struct App {
    kit: Kit,
    files: PathBuf,
    d: Data,
    page: Page,
    back: Vec<Page>,
    /// Account being added/renamed: (slot, name, colour, is new).
    edit: Option<(usize, String, [u8; 3], bool)>,
    /// Shared text or a claude.ai link waiting for an account choice.
    incoming: Option<serde_json::Value>,
    menu_slot: Option<usize>,
}

impl App {
    pub fn new(files: PathBuf) -> App {
        let d = std::fs::read(files.join("chat.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut a = App { kit: Kit::default(), files, d, page: Page::Accounts, back: Vec::new(), edit: None, incoming: None, menu_slot: None };
        let l = ui_call("launch", json!({}));
        if l.get("text").is_some() || l.get("url").is_some() { a.receive(l); }
        a
    }

    fn persist(&self) {
        let p = self.files.join("chat.json");
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec(&self.d).unwrap_or_default()).is_ok() { let _ = std::fs::rename(tmp, p); }
    }

    fn go(&mut self, p: Page) { if self.page != p { self.back.push(self.page); self.page = p; } }
    fn go_back(&mut self) { self.page = self.back.pop().unwrap_or(Page::Accounts); }

    fn color(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }

    fn receive(&mut self, v: serde_json::Value) {
        if self.d.accounts.len() == 1 { let a = self.d.accounts[0].clone(); self.open(&a, true, Some(v)); }
        else { self.incoming = Some(v); self.page = Page::Accounts; }
    }

    fn open(&mut self, a: &Account, new_tab: bool, incoming: Option<serde_json::Value>) {
        let argb = 0xFF00_0000u32 | (a.color[0] as u32) << 16 | (a.color[1] as u32) << 8 | a.color[2] as u32;
        let mut args = json!({ "slot": a.slot, "name": a.name, "color": argb, "new_tab": new_tab });
        if let Some(v) = incoming {
            if let Some(t) = v["text"].as_str() { args["clip"] = json!(t); args["new_tab"] = json!(true); self.kit.toast("Text copied · paste it into the new chat"); }
            if let Some(u) = v["url"].as_str() { args["url"] = json!(u); }
        }
        ui_call("open_account", args);
    }

    fn free_slot(&self) -> Option<usize> { (0..MAX).find(|s| !self.d.accounts.iter().any(|a| a.slot == *s)) }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 1.0] }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        for ev in self.kit.begin(&ctx) {
            if ev["ev"] == "incoming" { self.receive(ev); }
        }
        if self.kit.back(&ctx) {
            if self.page == Page::Accounts && self.incoming.is_some() { self.incoming = None; }
            else if self.page == Page::Accounts { ui_call("finish", json!({})); } else { self.go_back(); }
        }
        let sc = self.kit.screen(&ctx);
        let content = self.kit.content(&ctx);
        let show_nav = !sc.cover && !matches!(self.page, Page::Edit) && !self.kit.text.is_active();
        let nav_h = if show_nav { 64.0 } else { 0.0 };
        let main = Rect::from_min_max(content.min, pos2(content.right(), content.bottom() - nav_h));
        ui.scope_builder(UiBuilder::new().max_rect(main.shrink2(vec2(14.0, 6.0))), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                column(ui, 720.0, |ui| match self.page {
                    Page::Accounts => self.accounts(ui, sc.cover),
                    Page::Edit => self.edit_page(ui),
                    Page::Settings => self.settings(ui),
                    Page::More => self.more(ui),
                    Page::Debug => self.debug(ui),
                    Page::About => self.about(ui),
                });
                ui.add_space(16.0);
            });
        });
        if show_nav {
            let bar = Rect::from_min_max(pos2(content.left() + 8.0, main.bottom()), pos2(content.right() - 8.0, content.bottom()));
            ui.scope_builder(UiBuilder::new().max_rect(bar), |ui| {
                let active = if self.page == Page::Accounts { 0 } else { 1 };
                if let Some(i) = nav_bar(ui, &[(Icon::Chat, "Accounts"), (Icon::Gear, "Settings")], active) {
                    self.back.clear();
                    self.page = if i == 0 { Page::Accounts } else { Page::Settings };
                }
            });
        }
        let o = self.kit.end(&ctx);
        if let (Some((_, id)), Some(slot)) = (o.menu, self.menu_slot) {
            if let Some(a) = self.d.accounts.iter().find(|a| a.slot == slot).cloned() {
                match id.as_str() {
                    "tab" => self.open(&a, true, None),
                    "rename" => { self.edit = Some((a.slot, a.name.clone(), a.color, false)); self.go(Page::Edit); }
                    "remove" => self.kit.confirm("remove", &format!("Remove \"{}\"?", a.name), "Signs this account out on this phone and deletes its tabs and data. Your chats stay in your claude.ai account.", "Remove", true),
                    _ => {}
                }
            }
        }
        if let Some(("remove", true)) = o.dialog.as_ref().map(|(t, ok)| (t.as_str(), *ok)) {
            if let Some(slot) = self.menu_slot.take() {
                ui_call("clear_account", json!({ "slot": slot }));
                self.d.accounts.retain(|a| a.slot != slot);
                self.persist();
            }
        }
    }
}

impl App {
    fn accounts(&mut self, ui: &mut Ui, cover: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Cosmos AI").size(if cover { 22.0 } else { 28.0 }).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !cover && self.kit.update.ready() && chip(ui, "Update ready").clicked() { self.go(Page::More); }
            });
        });
        if !cover { muted(ui, "claude.ai with separate accounts. Each one keeps its own sign-in."); }
        ui.add_space(8.0);
        if self.incoming.is_some() {
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(vec2(w, 46.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(R_ITEM), ACCENT_BG);
            text1(ui.painter(), pos2(r.left() + 14.0, r.center().y - 10.0), "Open in which account?", 15.5, ACCENT_TEXT, w - 28.0);
            ui.add_space(6.0);
        }
        if self.d.accounts.is_empty() {
            empty(ui, Icon::Chat, "No account yet", "Add one, then sign in to claude.ai on the page that opens.");
        }
        let mut open = None;
        let mut menu = None;
        for a in &self.d.accounts {
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(w, if cover { 60.0 } else { 76.0 }), Sense::click());
            let p = ui.painter();
            p.rect_filled(r, CornerRadius::same(R_CARD), if resp.is_pointer_button_down_on() { HOVER } else { CARD });
            let c = pos2(r.left() + 34.0, r.center().y);
            p.circle_filled(c, 18.0, Self::color(a.color).gamma_multiply(0.35));
            icons::paint(p, Rect::from_center_size(c, vec2(20.0, 20.0)), Icon::Person, Self::color(a.color));
            text1(p, pos2(r.left() + 64.0, r.center().y - if cover { 11.0 } else { 20.0 }), &a.name, 18.0, TEXT, w - 130.0);
            if !cover { text1(p, pos2(r.left() + 64.0, r.center().y + 4.0), "Tap to open", 14.0, MUTED, w - 130.0); }
            let more = Rect::from_min_size(pos2(r.right() - 56.0, r.center().y - 24.0), vec2(48.0, 48.0));
            let mr = ui.interact(more, ui.scope_id().with(("more", a.slot)), Sense::click());
            icons::paint(ui.painter(), more.shrink(14.0), Icon::More, MUTED);
            if mr.clicked() { menu = Some((a.slot, more.left_bottom())); }
            else if resp.clicked() { open = Some(a.clone()); }
            ui.add_space(8.0);
        }
        if let Some(a) = open { let inc = self.incoming.take(); self.open(&a, false, inc); }
        if let Some((slot, at)) = menu {
            self.menu_slot = Some(slot);
            self.kit.menu("acct", at, vec![
                MenuItem::new("tab", "New tab", Icon::Plus),
                MenuItem::new("rename", "Rename", Icon::Pencil),
                MenuItem::new("remove", "Remove from this phone", Icon::Trash).danger(),
            ]);
        }
        if !cover {
            ui.add_space(6.0);
            match self.free_slot() {
                Some(slot) => if primary(ui, "Add account").clicked() {
                    let n = self.d.accounts.len();
                    self.edit = Some((slot, format!("Account {}", n + 1), COLORS[n % COLORS.len()], true));
                    self.go(Page::Edit);
                },
                None => muted(ui, "Up to 5 accounts."),
            }
        }
    }

    fn edit_page(&mut self, ui: &mut Ui) {
        let Some((slot, mut name, mut color, new)) = self.edit.take() else { self.page = Page::Accounts; return };
        if header(ui, if new { "New account" } else { "Rename" }, true) { self.kit.text.end(); self.go_back(); return; }
        muted(ui, "A name for this account, like \"Personal\" or \"Work\".");
        ui.add_space(6.0);
        let r = text::field(ui, &mut self.kit.text, "name", &mut name, Kind::Text, "Name", "done");
        if r.action.is_some() { self.kit.text.end(); }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            for c in COLORS {
                let (r, resp) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::click());
                ui.painter().circle_filled(r.center(), 17.0, Self::color(c));
                if c == color { ui.painter().circle_stroke(r.center(), 22.0, egui::Stroke::new(2.5, TEXT)); }
                if resp.clicked() { color = c; }
            }
        });
        ui.add_space(14.0);
        if primary(ui, if new { "Continue to sign in" } else { "Save" }).clicked() {
            self.kit.text.end();
            let name = if name.trim().is_empty() { format!("Account {}", slot + 1) } else { name.trim().to_string() };
            let a = Account { slot, name, color };
            match self.d.accounts.iter_mut().find(|x| x.slot == slot) { Some(x) => *x = a.clone(), None => self.d.accounts.push(a.clone()) }
            self.persist();
            self.page = Page::Accounts;
            self.back.clear();
            if new { let inc = self.incoming.take(); self.open(&a, false, inc); }
            return;
        }
        if new { muted(ui, "Sign in on the claude.ai page. If it sends you an e-mail link: copy the link, then ⋮ → Open sign-in link from clipboard."); }
        self.edit = Some((slot, name, color, new));
    }

    fn settings(&mut self, ui: &mut Ui) {
        let _ = header(ui, "Settings", false);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if switch_row(ui, "Remember open tabs", "Reopen your chats next time", &mut self.d.remember_tabs) { self.persist(); }
        });
        ui.add_space(6.0);
        muted(ui, "To save battery and memory, an account you haven't looked at for 10 minutes is closed. Its tabs come back when you open it.");
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Gear, "More settings", "Updates, battery & memory, about").clicked() { self.go(Page::More); }
        });
    }

    fn more(&mut self, ui: &mut Ui) {
        if header(ui, "More settings", true) { self.go_back(); return; }
        let u = self.kit.update.clone();
        galaxykit::update::card(ui, &u, &mut self.kit.text, &mut self.kit.update_server);
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Battery, "Battery & memory", "What Cosmos AI uses").clicked() { self.go(Page::Debug); }
            if nav_row(ui, Icon::Info, "About Cosmos AI", "Unofficial client").clicked() { self.go(Page::About); }
        });
    }

    fn debug(&mut self, ui: &mut Ui) {
        if header(ui, "Battery & memory", true) { self.go_back(); return; }
        let run = ui_call("running", json!({}));
        let mut rows = vec![("Accounts".to_string(), self.d.accounts.len().to_string())];
        let list = run.as_array().cloned().unwrap_or_default();
        if list.is_empty() { rows.push(("Account processes running".into(), "none".into())); }
        for r in list {
            let slot = r["slot"].as_u64().unwrap_or(0) as usize;
            let name = self.d.accounts.iter().find(|a| a.slot == slot).map(|a| a.name.clone()).unwrap_or(format!("Account {}", slot + 1));
            let hidden = r["hidden_ms"].as_u64().unwrap_or(0);
            let state = if hidden > 0 { format!("hidden {} (closes at 10 min)", dur(hidden / 1000)) } else { "on screen".into() };
            rows.push((name, format!("{:.0} MB · {state}", r["pss_kb"].as_f64().unwrap_or(0.0) / 1024.0)));
        }
        rows.push(("Background work".into(), "none".into()));
        galaxykit::debug::screen(ui, &rows, "Target: only the account on screen keeps running; WebView pages pause while hidden. (Each page also has a WebView renderer process, counted by Android separately.)");
    }

    fn about(&mut self, ui: &mut Ui) {
        if header(ui, "About", true) { self.go_back(); return; }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Cosmos AI").size(22.0).strong());
            ui.label(RichText::new(format!("Version {} · Cosmos Suite for phone", self.kit.update.current)).color(MUTED));
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new("Unofficial client. Cosmos AI is not made by or affiliated with Anthropic. It shows the claude.ai website in separate browser profiles, one per account.").size(15.5)).wrap());
            ui.add_space(4.0);
            muted(ui, "It never reads, stores or changes anything on claude.ai pages. Your sign-in stays in each account's own WebView storage on this phone. Links to other websites open in your browser.");
        });
    }
}
