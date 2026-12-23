//! egui pieces every Cosmos app shows (feature `egui`, egui 0.38.1), drawn from `Controller`:
//! - `Updater::chip`          "Update ready – Restart to update" pill for the top bar
//! - `Updater::settings_card` the Updates card (Check now, automatic, channel, roll back, Server settings)
//! - `Updater::on_exit`       installs the staged update after the app has closed

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};

pub use crate::controller::Exit;
use crate::controller::Controller;
use crate::manifest::Release;

// Cosmos Studio palette (SUITE.md: TRUE BLACK + BLUE)
const CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x1A);
const INNER: Color32 = Color32::from_rgb(0x24, 0x24, 0x28);
const LINE: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x30);
const ACCENT: Color32 = Color32::from_rgb(0x3E, 0x91, 0xFF);
const ACCENT_TEXT: Color32 = Color32::from_rgb(0xA9, 0xCC, 0xFF);
const ACCENT_BG: Color32 = Color32::from_rgb(0x0F, 0x27, 0x47);
const MUTED: Color32 = Color32::from_rgb(0x9A, 0x9B, 0xA3);
const ERROR: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x80);
const ICON_UPDATE: &str = "\u{E896}"; // Segoe Fluent "Download"

pub struct Updater { c: Controller, waker_set: bool, server_open: bool }

impl Updater {
    /// Create once at start-up (after `app_start`); starts the automatic check if the rules allow.
    pub fn new(app: &str, version: &str) -> Updater { Updater { c: Controller::new(app, version), waker_set: false, server_open: false } }

    /// Call every frame (cheap). The first call marks this version as started fine.
    pub fn frame(&mut self, ctx: &egui::Context) {
        if !self.waker_set {
            self.waker_set = true;
            let ctx = ctx.clone();
            self.c.set_waker(move || ctx.request_repaint());
        }
        self.c.tick();
    }

    pub fn controller(&mut self) -> &mut Controller { &mut self.c }
    pub fn ready(&self) -> Option<&Release> { self.c.ready() }
    pub fn exit_intent(&self) -> Exit { self.c.exit_intent() }
    /// The app couldn't close after all (e.g. saving was cancelled): forget the restart.
    pub fn cancel_exit(&mut self) { self.c.cancel_exit(); }
    /// Spawn the helper as the app closes (see `Controller::on_exit`).
    pub fn on_exit(&self, restart_args: &[String]) -> bool { self.c.on_exit(restart_args) }

    /// "Update ready – Restart to update". True when clicked: the app should save and close now.
    pub fn chip(&mut self, ui: &mut Ui) -> bool {
        let Some(r) = self.c.ready().filter(|_| self.c.helper()) else { return false };
        let tip = format!("{} {}{}", crate::suite::display_name(&self.c.app), r.version, if r.notes.is_empty() { String::new() } else { format!(": {}", r.notes) });
        let b = egui::Button::new(RichText::new(format!("{ICON_UPDATE}  Update ready – Restart to update")).color(ACCENT_TEXT).size(13.0))
            .fill(ACCENT_BG).stroke(Stroke::NONE).corner_radius(14).min_size(vec2(0.0, 30.0));
        ui.add(b).on_hover_text(tip).clicked() && self.c.request(Exit::RestartToUpdate)
    }

    /// The Updates card. True when the app should close now (restart to update / roll back).
    pub fn settings_card(&mut self, ui: &mut Ui) -> bool {
        let mut close = false;
        let (busy, _) = self.c.busy();
        egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, LINE)).corner_radius(18).inner_margin(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width().min(560.0));
            ui.label(RichText::new("Updates").size(18.0).strong());
            ui.label(RichText::new(format!("{} {} · {}", crate::suite::display_name(&self.c.app), self.c.version, self.c.checked_text())).color(MUTED).size(12.5));
            ui.add_space(10.0);

            let (ok, status) = self.c.status_line();
            if busy.is_some_and(|b| !b.is_empty()) {
                ui.horizontal(|ui| { ui.add(egui::Spinner::new().size(14.0)); ui.label(&status); });
            } else if !status.is_empty() {
                ui.label(RichText::new(&status).color(if ok { ACCENT_TEXT } else { ERROR }));
                if let Some(n) = self.c.ready().map(|r| r.notes.clone()).filter(|n| !n.is_empty()) { ui.label(RichText::new(n).color(MUTED).size(12.5)); }
            }
            ui.add_space(10.0);

            // one primary action
            if self.c.ready().is_some() && self.c.helper() {
                if primary(ui, "Restart to update", true).clicked() { close = self.c.request(Exit::RestartToUpdate); }
            } else if primary(ui, "Check now", busy.is_none()).clicked() {
                self.c.check_now();
            }
            if !self.c.helper() {
                ui.label(RichText::new("GalaxyUpdate isn't installed next to this app, so updates can't be installed yet.").color(MUTED).size(12.0));
            }
            ui.add_space(14.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label("Update automatically");
                    ui.label(RichText::new("Once a day, while plugged in and not on phone data.").color(MUTED).size(12.0));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut on = self.c.cfg.auto;
                    if toggle(ui, &mut on).changed() { self.c.set_auto(on); }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Channel");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (id, name) in [("beta", "Beta"), ("stable", "Stable")] {
                        let on = self.c.cfg.channel == id;
                        let b = egui::Button::new(RichText::new(name).color(if on { ACCENT_TEXT } else { MUTED })).fill(if on { ACCENT_BG } else { INNER }).corner_radius(10).min_size(vec2(72.0, 30.0));
                        if ui.add(b).clicked() && !on { self.c.set_channel(id); }
                    }
                });
            });
            if self.c.can_roll_back() {
                ui.add_space(8.0);
                if ui.add(egui::Button::new("Roll back to previous").fill(INNER).corner_radius(10).min_size(vec2(0.0, 34.0)))
                    .on_hover_text("Closes the app, puts the version before this update back and reopens it.").clicked() {
                    close = self.c.request(Exit::RollBack);
                }
            }
            ui.add_space(12.0);
            let arrow = if self.server_open { "\u{E70E}" } else { "\u{E70D}" }; // chevron up / down
            if ui.add(egui::Button::new(format!("Server settings  {arrow}")).fill(Color32::TRANSPARENT).stroke(Stroke::NONE)).clicked() {
                self.server_open = !self.server_open;
                self.c.editing = self.server_open;
                self.c.reload_config();
            }
            if self.server_open { self.server_settings(ui, busy.is_none()); }
        });
        close
    }

    fn server_settings(&mut self, ui: &mut Ui, idle: bool) {
        let mut changed = false;
        egui::Frame::new().fill(INNER).corner_radius(12).inner_margin(12).show(ui, |ui| {
            let cfg = &mut self.c.cfg;
            egui::Grid::new("galaxy_update_server").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
                fn row(ui: &mut Ui, label: &str, v: &mut String, hint: &str) -> bool {
                    ui.label(label);
                    let c = ui.add(egui::TextEdit::singleline(v).hint_text(hint.to_string()).desired_width(300.0)).changed();
                    ui.end_row();
                    c
                }
                changed |= row(ui, "GitHub repository", &mut cfg.github, "owner/name; empty = your own server below");
                changed |= row(ui, "Server", &mut cfg.host, "updates.example.com");
                changed |= row(ui, "At home (tried first)", &mut cfg.lan_host, "optional: home network address");
                changed |= row(ui, "User", &mut cfg.user, "only for publishing");
                ui.label("Port");
                changed |= ui.add(egui::DragValue::new(&mut cfg.port).range(1..=65535)).changed();
                ui.end_row();
                changed |= row(ui, "Key file (in .ssh)", &mut cfg.key_file, "only for publishing");
                changed |= row(ui, "Folder on the server", &mut cfg.folder, "only for publishing: …/galaxy-studio");
                changed |= row(ui, "Web address (phone, tablet)", &mut cfg.https_base, "https://…/galaxy-studio/");
            });
            ui.label(RichText::new("Cosmos Suite only ever writes inside this galaxy-studio folder.").color(MUTED).size(12.0));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(idle, egui::Button::new("Test connection").corner_radius(10)).clicked() { self.c.test_connection(); }
                if ui.add_enabled(idle, egui::Button::new("Find web folder").corner_radius(10).fill(Color32::TRANSPARENT))
                    .on_hover_text("Looks on the server (read-only) for the folder that holds ping.json and your .zip releases.").clicked() {
                    self.c.find_web_folder();
                }
            });
            for d in self.c.found.clone() {
                let label = format!("{}{}", d.path, if d.has_releases { "  (has your .zip releases)" } else { "" });
                if ui.button(label).clicked() { self.c.use_web_dir(&d.path); }
            }
        });
        if changed { self.c.save_config(); }
    }
}

fn primary(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).color(Color32::WHITE).size(15.0).strong()).fill(ACCENT).corner_radius(20).min_size(vec2(180.0, 40.0));
    ui.add_enabled(enabled, b)
}

/// One UI switch.
fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(48.0, 28.0), Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let track = if *on { ACCENT } else { Color32::from_rgb(0x4A, 0x4A, 0x52) };
    ui.painter().rect_filled(rect, 14.0, track);
    let x = egui::lerp(rect.left() + 14.0..=rect.right() - 14.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 10.0, Color32::WHITE);
    resp
}
