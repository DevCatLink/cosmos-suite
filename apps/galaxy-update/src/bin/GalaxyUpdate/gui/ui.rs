//! The Cosmos Update window (One UI 9): a header card that answers "is everything up to date?",
//! the Cosmos Studio apps as one list, "Other apps" (winget) folded below, and the background switch.
//! Content is a centred column of at most 760 px.

use std::time::Duration;

use egui::{Align, Color32, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};

use galaxy_update::suite::{self, Status};
use galaxy_update::winget::{self, Package};

use crate::gui::app::{AccessDialog, App};
use crate::gui::ops;
use crate::rows::Row;
use crate::gui::theme::*;
use crate::gui::work::JobState;

const COLUMN: f32 = 760.0;

pub fn draw(ui: &mut Ui, app: &mut App) {
    keys(ui, app);
    egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::TRANSPARENT).inner_margin(Margin { left: 16, right: 16, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("main").auto_shrink([false, false]).show(ui, |ui| {
                let w = ui.available_width().min(COLUMN).floor();
                let pad = ((ui.available_width() - w) / 2.0).max(0.0).floor();
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        content(ui, app);
                    });
                });
            });
        });
    dialogs(ui.ctx(), app);
    toast(ui.ctx(), app);
    // "x min ago" stays right without waking up more than once a minute
    ui.ctx().request_repaint_after(Duration::from_secs(if app.focused { 5 } else { 60 }));
}

/// F5 = check now, Ctrl+U = update all (Cosmos Studio apps).
fn keys(ui: &mut Ui, app: &mut App) {
    let (f5, ctrl_u) = ui.input(|i| (i.key_pressed(egui::Key::F5), i.modifiers.command && i.key_pressed(egui::Key::U)));
    if f5 { app.check_now(); }
    if ctrl_u { app.update_all(); }
}

fn content(ui: &mut Ui, app: &mut App) {
    ui.add_space(24.0);
    ui.horizontal(|ui| { ui.add_space(8.0); ui.label(bold("Cosmos Update", 28.0)); });
    ui.add_space(16.0);
    header(ui, app);
    waiting_card(ui, app);
    section(ui, "Cosmos Suite");
    galaxy_list(ui, app);
    other_section(ui, app);
    section(ui, "Settings");
    settings(ui, app);
    ui.add_space(32.0);
}

fn card<R>(ui: &mut Ui, radius: u8, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(CARD).corner_radius(radius).inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

// ---------------------------------------------------------------- header card

fn header(ui: &mut Ui, app: &mut App) {
    let (checking, error, sig, via, self_updated, other_n) = {
        let s = app.sh.lock().unwrap();
        (s.checking, s.check_error.clone(), s.signature_failed, s.via, s.self_updated.clone(), s.w.list.len())
    };
    let n = app.rows.iter().filter(|r| r.status.actionable()).count();
    let targets = app.update_all_targets().len();
    let known = app.rows.iter().any(|r| r.status != Status::Unknown && !matches!(r.status, Status::NotInstalled { .. }));
    let (title, big, col) = if sig { ("Signature check failed".to_string(), ic::SHIELD, DANGER) }
        else if n > 0 { (galaxy_update::status::headline(n as u32), "", WARN) }
        else if checking && !known { ("Checking for updates…".to_string(), ic::REFRESH, ACCENT) }
        else if error.is_some() && !known { ("Couldn't check for updates".to_string(), ic::WARNING, WARN) }
        else { ("Everything is up to date".to_string(), ic::CHECK, GOOD) };
    egui::Frame::new().fill(CARD).corner_radius(CARD_R).inner_margin(Margin::same(24)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 28.0, tint(col));
            let glyph = if big.is_empty() { n.to_string() } else { big.to_string() };
            let size = if big.is_empty() { 24.0 } else { 26.0 };
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::new(size, egui::FontFamily::Name("bold".into())), col);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(bold(&title, 22.0)).wrap());
                let mut sub = app.last_checked();
                if !via.is_empty() && error.is_none() { sub.push_str(&format!(" · via {via}")); }
                if other_n > 0 { sub.push_str(&format!(" · {other_n} other app{} below", if other_n == 1 { "" } else { "s" })); }
                ui.add(egui::Label::new(muted(sub)).wrap());
            });
        });
        if let Some(e) = &error {
            ui.add_space(12.0);
            ui.add(egui::Label::new(RichText::new(e).size(13.0).color(if sig { DANGER } else { WARN })).wrap());
        }
        if n > 0 && targets == 0 {
            ui.add_space(8.0);
            ui.add(egui::Label::new(muted("Restart the apps below to finish installing.")).wrap());
        }
        if let Some(v) = &self_updated {
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Cosmos Update {v} is installed.")).size(14.0).color(ACCENT_TEXT));
                if pill(ui, "Restart Cosmos Update", false, true).clicked() { app.restart_self = true; app.quit = true; }
            });
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if targets > 0 && pill(ui, &format!("{}  Update all", ic::DOWNLOAD), true, true).on_hover_text("Ctrl+U").clicked() { app.update_all(); }
            let label = if checking { "Checking…".to_string() } else { format!("{}  Check now", ic::REFRESH) };
            if pill(ui, &label, false, !checking).on_hover_text("F5").clicked() { app.check_now(); }
            if checking { ui.spinner(); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = egui::Button::new(RichText::new(ic::MORE).size(18.0)).fill(Color32::TRANSPARENT).corner_radius(PILL).min_size(vec2(40.0, 40.0));
                let resp = ui.add(b).on_hover_text("More");
                egui::Popup::menu(&resp).show(|ui| {
                    ui.set_min_width(240.0);
                    if ui.button(format!("{}  Connection details", ic::NETWORK)).clicked() { app.show_connection = true; ui.close(); }
                });
            });
        });
    });
}

/// Only on the PC with the signing key: what waits on GitHub until it's signed.
fn waiting_card(ui: &mut Ui, app: &mut App) {
    let waiting = app.sh.lock().unwrap().waiting.clone();
    if waiting.is_empty() { return; }
    section(ui, "For you to sign");
    let mut sign = false;
    card(ui, GROUP_R, |ui| {
        ui.add_space(4.0);
        ui.add(egui::Label::new(muted("These updates are on GitHub. Your PCs get them once you have signed them with the key on this PC.")).wrap());
        for w in &waiting {
            ui.add_space(8.0);
            ui.label(bold(if w.platform.ends_with("x64") { "Desktop PC (x64)" } else { "Laptop (ARM64)" }, 14.5));
            let line = |c: &galaxy_update::signing::Change| match (&c.from, &c.to) {
                (Some(a), Some(b)) => format!("{} {a} → {b}", c.name),
                (None, Some(b)) => format!("{} {b}", c.name),
                _ => format!("{} is no longer offered", c.name),
            };
            ui.add(egui::Label::new(RichText::new(w.changes.iter().map(line).collect::<Vec<_>>().join(", ")).size(13.5)).wrap());
        }
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            sign = pill(ui, "Sign and copy", true, true).clicked();
            ui.label(muted("Check number"));
            ui.label(RichText::new(galaxy_update::signing::check_number(&waiting)).monospace().size(14.0).color(ACCENT_TEXT));
        });
        ui.add_space(4.0);
        ui.add(egui::Label::new(muted("Sign only if this is the number you were given.")).wrap());
        ui.add_space(4.0);
    });
    if sign { app.sign_waiting(ui.ctx()); }
}

// ---------------------------------------------------------------- Cosmos Studio list

fn galaxy_list(ui: &mut Ui, app: &mut App) {
    let rows = app.rows.clone();
    let (shown, missing): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| !matches!(r.status, Status::NotInstalled { .. }));
    card(ui, GROUP_R, |ui| {
        for (i, r) in shown.iter().enumerate() {
            if i > 0 { divider(ui); }
            galaxy_row(ui, app, r);
        }
        if !missing.is_empty() {
            if !shown.is_empty() { divider(ui); }
            if fold(ui, "Not installed", missing.len(), app.view.not_installed_open) { app.view.not_installed_open = !app.view.not_installed_open; }
            if app.view.not_installed_open {
                for r in &missing { divider(ui); galaxy_row(ui, app, r); }
            }
        }
    });
}

/// Folded group header ("Not installed · 5"); true when tapped.
fn fold(ui: &mut Ui, title: &str, n: usize, open: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(rect, 14, RAISED); }
    ui.painter().text(egui::pos2(rect.left() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, format!("{title}  ·  {n}"),
        egui::FontId::new(15.0, egui::FontFamily::Name("bold".into())), MUTED);
    ui.painter().text(egui::pos2(rect.right() - 12.0, rect.center().y), egui::Align2::RIGHT_CENTER, if open { ic::CHEVRON_U } else { ic::CHEVRON_D },
        egui::FontId::proportional(13.0), MUTED);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// (chip text, colour) for a row, with a running job on top of the row's status.
fn chip_of(r: &Row, job: Option<&JobState>) -> (String, Color32) {
    match job {
        Some(JobState::Queued) => return ("Waiting…".into(), ACCENT_TEXT),
        Some(JobState::Downloading(f)) => return (format!("Downloading {:.0} %", f * 100.0), ACCENT_TEXT),
        Some(JobState::Working(m)) => return (m.clone(), ACCENT_TEXT),
        Some(JobState::Failed(m)) if m.starts_with("Signature check failed") => return ("Signature check failed".into(), DANGER),
        Some(JobState::Failed(_)) => return ("Error".into(), DANGER),
        None => {}
    }
    let col = match r.status {
        Status::UpToDate | Status::NewerThanServer { .. } => GOOD,
        Status::UpdateAvailable { .. } | Status::ReadyToInstall => WARN,
        Status::Downloaded { .. } => ACCENT_TEXT,
        Status::SignatureFailed => DANGER,
        Status::Unknown | Status::NotInstalled { .. } => MUTED,
    };
    (r.status.label(r.integrated), col)
}

fn version_line(r: &Row) -> String {
    let cur = r.installed.clone().unwrap_or_else(|| "version unknown".into());
    let mut s = match &r.status {
        Status::UpdateAvailable { version } | Status::Downloaded { version } => format!("{cur} → {version}"),
        Status::ReadyToInstall => match (&r.sideload_version, &r.sideload) {
            (Some(v), _) => format!("{cur} → {v} · side-loaded, matches the signed release"),
            (None, Some(s)) => format!("{cur} → new build, copied {} · side-loaded", galaxy_update::controller::ago(s.modified)),
            _ => cur,
        },
        Status::NotInstalled { available: Some(v) } => format!("{v} available"),
        Status::NotInstalled { available: None } => String::new(),
        _ => cur,
    };
    if r.running { s.push_str(" · open"); }
    s
}

/// The row's one button: (label, primary, what it does).
enum Do { Update, Install }
fn action_of(r: &Row) -> Option<(&'static str, bool, Do)> {
    let self_ = r.app == suite::SELF;
    match r.status {
        Status::UpdateAvailable { .. } => Some(("Update", true, Do::Update)),
        Status::Downloaded { .. } if r.running => Some(("Restart to update", true, Do::Install)),
        Status::Downloaded { .. } => Some(("Install", true, Do::Install)),
        Status::ReadyToInstall if r.running && !self_ => Some(("Restart to install", true, Do::Install)),
        Status::ReadyToInstall => Some(("Install", true, Do::Install)),
        Status::NotInstalled { available: Some(_) } => Some(("Install", false, Do::Update)),
        _ => None,
    }
}

fn galaxy_row(ui: &mut Ui, app: &mut App, r: &Row) {
    let job = app.job(r.app);
    let busy = job.as_ref().is_some_and(|j| !matches!(j, JobState::Failed(_)));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        if let Some(t) = app.icons.get(r.index) {
            let img = egui::Image::new(egui::load::SizedTexture::new(t.id(), vec2(40.0, 40.0)));
            ui.add(if r.exe_exists { img } else { img.tint(Color32::from_white_alpha(110)) });
        }
        ui.add_space(4.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            row_menu(ui, app, r, busy);
            if !busy && let Some((label, primary, what)) = action_of(r) && pill(ui, label, primary, true).clicked() {
                match what { Do::Update => app.update(r.app), Do::Install => app.install(r.app) }
            }
            if busy { ui.spinner(); }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(bold(&r.name, 15.5)).truncate());
                    ui.horizontal_wrapped(|ui| {
                        let (t, c) = chip_of(r, job.as_ref());
                        chip(ui, &t, c);
                        let v = version_line(r);
                        if !v.is_empty() { ui.label(muted(v)); }
                    });
                });
            });
        });
    });
    if let Some(JobState::Downloading(f)) = &job { ui.add_space(4.0); progress(ui, *f); }
    if let Some(JobState::Failed(m)) = &job {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(m).size(13.0).color(DANGER)).wrap());
    }
    let notes = r.notes().trim().to_string();
    if !notes.is_empty() && !matches!(r.status, Status::UpToDate | Status::NewerThanServer { .. }) {
        let open = app.notes_open.contains(r.app);
        let b = egui::Button::new(RichText::new(format!("What's new  {}", if open { ic::CHEVRON_U } else { ic::CHEVRON_D })).size(13.0).color(ACCENT_TEXT))
            .fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(0.0, 32.0));
        ui.horizontal(|ui| {
            ui.add_space(44.0);
            if ui.add(b).clicked() { if open { app.notes_open.remove(r.app); } else { app.notes_open.insert(r.app.to_string()); } }
        });
        if open {
            egui::Frame::new().fill(RAISED).corner_radius(16).inner_margin(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(notes).size(13.5)).wrap());
            });
        }
    }
    ui.add_space(8.0);
}

fn row_menu(ui: &mut Ui, app: &mut App, r: &Row, busy: bool) {
    if !r.exe_exists { return; }
    let b = egui::Button::new(RichText::new(ic::MORE).size(18.0)).fill(Color32::TRANSPARENT).corner_radius(PILL).min_size(vec2(40.0, 40.0));
    let resp = ui.add(b).on_hover_text("More");
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(260.0);
        if r.previous.is_some() && ui.add_enabled(!busy, egui::Button::new(format!("{}  Go back to previous version", ic::UNDO))).clicked() {
            app.ask_rollback(r);
            ui.close();
        }
        if !app.github && let (Status::NewerThanServer { server }, Some(v)) = (&r.status, &r.installed) {
            let b = egui::Button::new(format!("{}  Publish {v} to the server", ic::UPLOAD));
            if ui.add(b).on_hover_text(format!("The server has {server}. Copies the command to run in Terminal, in the GalaxyUpdate folder.")).clicked() {
                let cmd = format!(".\\GalaxyUpdate --publish \"{}\" --app {} --version {v}", r.dir().display(), r.app);
                ui.ctx().copy_text(cmd);
                app.toast = Some((true, format!("Command copied. Run it in Terminal in the GalaxyUpdate folder to publish {} {v}.", r.name), std::time::Instant::now()));
                ui.close();
            }
        }
        if ui.button(format!("{}  Show in folder", ic::FOLDER)).clicked() { ops::open_folder(&app.root, &r.dir()); ui.close(); }
    });
}

// ---------------------------------------------------------------- other apps (winget)

fn other_section(ui: &mut Ui, app: &mut App) {
    let n = app.sh.lock().unwrap().w.list.len();
    ui.add_space(16.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let font = egui::FontId::new(13.0, egui::FontFamily::Name("bold".into()));
    let label = if n > 0 { format!("Other apps  ·  {n}") } else { "Other apps".into() };
    ui.painter().text(egui::pos2(rect.left() + 16.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font, MUTED);
    ui.painter().text(egui::pos2(rect.right() - 16.0, rect.center().y), egui::Align2::RIGHT_CENTER,
        if app.view.other_open { ic::CHEVRON_U } else { ic::CHEVRON_D }, egui::FontId::proportional(13.0), MUTED);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { app.view.other_open = !app.view.other_open; }
    if !app.view.other_open { return; }
    ui.add_space(4.0);
    card(ui, GROUP_R, |ui| other_list(ui, app));
}

fn other_list(ui: &mut Ui, app: &mut App) {
    let (checking, listed, missing, agreement, error, list) = {
        let s = app.sh.lock().unwrap();
        (s.w.checking, s.w.listed, s.w.missing, s.w.agreement, s.w.error.clone(), s.w.list.clone())
    };
    ui.add_space(4.0);
    ui.add(egui::Label::new(muted("Apps from outside Cosmos Suite, through winget (Windows' app installer). Nothing here updates until you press Update.")).wrap());
    ui.add_space(8.0);
    let all = app.other_all_targets().len();
    ui.horizontal_wrapped(|ui| {
        if all > 0 && pill(ui, &format!("Update all ({all})"), true, true).clicked() { app.ask_upgrade_all(); }
        if pill(ui, &format!("{}  Check Microsoft Store", ic::STORE), false, true).on_hover_text("Opens Downloads and updates in the Microsoft Store").clicked() {
            ops::open_uri("ms-windows-store://downloadsandupdates");
        }
        if checking { ui.spinner(); ui.label(muted("Looking for updates…")); }
    });
    ui.add_space(4.0);
    if missing {
        ui.add(egui::Label::new(RichText::new("winget isn't installed on this PC. It comes with \"App Installer\" from the Microsoft Store.").size(14.0)).wrap());
        if pill(ui, "Get App Installer", false, true).clicked() { ops::open_uri("ms-windows-store://pdp/?productid=9NBLGGH4NNS1"); }
        return;
    }
    if agreement {
        ui.add(egui::Label::new(RichText::new("winget wants you to accept its source terms once. Open Terminal, run  winget upgrade  and answer Y, then press Check now.").size(14.0)).wrap());
        return;
    }
    if let Some(e) = &error { ui.add(egui::Label::new(RichText::new(e).size(13.5).color(WARN)).wrap()); }
    if app.other_waiting && !checking {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Not checked on a metered connection (phone data).").size(14.0));
            if pill(ui, "Check anyway", false, true).clicked() { app.list_other(); }
        });
        return;
    }
    if listed && list.is_empty() && !checking {
        ui.horizontal(|ui| { ui.label(RichText::new(ic::CHECK).color(GOOD)); ui.label(RichText::new("No other apps need updates.").size(14.5)); });
    }
    for p in &list {
        divider(ui);
        other_row(ui, app, p);
    }
}

fn other_row(ui: &mut Ui, app: &mut App, p: &Package) {
    let (running, output, code) = {
        let s = app.sh.lock().unwrap();
        match s.w.runs.get(&p.id) { Some(r) => (r.running, r.output.clone(), r.code), None => (false, String::new(), None) }
    };
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if running { ui.spinner(); ui.label(muted("Updating…")); }
            else if p.from_store() {
                if pill(ui, "Open Store", false, true).clicked() { ops::open_uri("ms-windows-store://downloadsandupdates"); }
            } else if p.truncated() || !winget::valid_id(&p.id) {
                ui.label(muted("Update it in Terminal")).on_hover_text("winget shortened this app's id, so it can't be picked out exactly.");
            } else if code != Some(0) && pill(ui, "Update", false, true).clicked() { app.upgrade(p); }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(bold(&p.name, 15.0)).truncate());
                    ui.horizontal_wrapped(|ui| {
                        if p.protected() { chip(ui, "Samsung · only one by one", MUTED); }
                        if p.explicit { chip(ui, "Pinned", MUTED); }
                        let src = if p.source.is_empty() { String::new() } else { format!(" · {}", p.source) };
                        ui.label(muted(format!("{} → {}{src}", p.version, p.available)));
                    });
                });
            });
        });
    });
    if let Some(c) = code {
        let (ok, text) = if c == 0 { (true, format!("{} Updated", ic::CHECK)) }
            else { (false, format!("Didn't update (exit code {}){}", winget::format_exit(c), winget::explain_exit(c).map(|e| format!(": {e}")).unwrap_or_default())) };
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(if ok { GOOD } else { DANGER })).wrap());
    }
    if !output.trim().is_empty() {
        let open = app.output_open.contains(&p.id) || running;
        let b = egui::Button::new(RichText::new(format!("Output  {}", if open { ic::CHEVRON_U } else { ic::CHEVRON_D })).size(13.0).color(ACCENT_TEXT))
            .fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(0.0, 32.0));
        if ui.add(b).clicked() { if open { app.output_open.remove(&p.id); } else { app.output_open.insert(p.id.clone()); } }
        if open {
            egui::Frame::new().fill(RAISED).corner_radius(16).inner_margin(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt(("out", &p.id)).max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&output).monospace().size(12.5).color(MUTED)).wrap());
                });
            });
        }
    }
    ui.add_space(8.0);
}

// ---------------------------------------------------------------- settings

fn setting_row(ui: &mut Ui, on: bool, title: &str, about: &str) -> bool {
    let mut tapped = false;
    ui.horizontal(|ui| {
        ui.set_min_height(56.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            tapped = switch(ui, on);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(title).size(15.0)).wrap());
                    ui.add(egui::Label::new(muted(about)).wrap());
                });
            });
        });
    });
    tapped
}

fn settings(ui: &mut Ui, app: &mut App) {
    card(ui, GROUP_R, |ui| {
        if setting_row(ui, app.background, "Check for updates in the background",
            "Every 6 hours and when you connect to a network. One notification when there's something new. Nothing installs by itself.") {
            let on = !app.background; app.set_background(on);
        }
        divider(ui);
        if setting_row(ui, app.start_menu, "Add Cosmos Suite apps to the Start menu",
            "So Windows search and other launchers find them (Start menu folder \"Cosmos Suite\", only for you).") {
            let on = !app.start_menu; app.set_start_menu(on);
        }
        if app.github { return; }
        divider(ui);
        ui.horizontal(|ui| {
            ui.set_min_height(56.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill(ui, if app.access_stored { "Change" } else { "Enter code" }, false, true).clicked() { app.enter_access(); }
                if app.access_stored { if pill(ui, "Show code", false, true).clicked() { app.show_access(); } }
                else if app.publishes && pill(ui, "Create code", false, true).clicked() { app.create_access(); }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new("Private downloads").size(15.0)).wrap());
                        ui.add(egui::Label::new(muted(if app.access_stored { "The access code is stored on this PC, encrypted for your Windows account." }
                            else { "No access code on this PC yet. It's only needed once the server asks for it." })).wrap());
                    });
                });
            });
        });
    });
}

// ---------------------------------------------------------------- dialogs + toast

fn dialog_frame() -> egui::Frame { egui::Frame::new().fill(CARD).corner_radius(CARD_R).inner_margin(24).stroke(Stroke::new(1.0, DIVIDER)) }

fn dialogs(ctx: &egui::Context, app: &mut App) {
    // a question from a running job
    let ask = app.sh.lock().unwrap().ask.as_ref().map(|a| (a.title.clone(), a.body.clone(), a.yes.clone()));
    if let Some((title, body, yes)) = ask {
        let mut answer = None;
        let m = egui::Modal::new(egui::Id::unique("ask")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.add(egui::Label::new(bold(&title, 19.0)).wrap());
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(&body).size(14.0)).wrap());
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(bold(&yes, 14.5).color(Color32::WHITE)).fill(DANGER).corner_radius(PILL).min_size(vec2(140.0, 44.0))).clicked() { answer = Some(true); }
                if ui.add(egui::Button::new("Cancel").fill(PRESSED).corner_radius(PILL).min_size(vec2(104.0, 44.0))).clicked() { answer = Some(false); }
            });
        });
        if m.should_close() && answer.is_none() { answer = Some(false); }
        if let Some(a) = answer { app.answer(a); }
        return;
    }
    if app.access.is_some() { access_dialog(ctx, app); return; }
    if app.show_connection {
        let tried = app.attempts();
        let m = egui::Modal::new(egui::Id::unique("connection")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.add(egui::Label::new(bold("Connection details", 19.0)).wrap());
            ui.add(egui::Label::new(muted("Where the last check looked, in order. Whatever answers, the update list must carry your signature.")).wrap());
            ui.add_space(8.0);
            if tried.is_empty() { ui.label(muted("No check yet.")); }
            for a in &tried {
                let ok = a.outcome.starts_with("ok");
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if ok { ic::CHECK } else { ic::WARNING }).color(if ok { GOOD } else { WARN }));
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(&a.way).size(13.5)).wrap());
                        ui.add(egui::Label::new(muted(format!("{} · {} ms", a.outcome, a.ms))).wrap());
                    });
                });
            }
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new("Close").fill(PRESSED).corner_radius(PILL).min_size(vec2(104.0, 44.0))).clicked() { app.show_connection = false; }
                if ui.add(egui::Button::new("Copy").fill(PRESSED).corner_radius(PILL).min_size(vec2(104.0, 44.0))).clicked() {
                    let text: Vec<String> = tried.iter().map(|a| format!("{} -> {} ({} ms)", a.way, a.outcome, a.ms)).collect();
                    ui.ctx().copy_text(text.join("\n"));
                }
            });
        });
        if m.should_close() { app.show_connection = false; }
        return;
    }
    let Some(c) = &app.confirm else { return };
    let (mut close, mut accept) = (false, false);
    let m = egui::Modal::new(egui::Id::unique("confirm")).frame(dialog_frame()).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.add(egui::Label::new(bold(&c.title, 19.0)).wrap());
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for l in &c.body { ui.add(egui::Label::new(RichText::new(l).size(14.0)).wrap()); }
        });
        ui.add_space(16.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let fill = if c.danger { DANGER } else { ACCENT };
            if ui.add(egui::Button::new(bold(&c.button, 14.5).color(Color32::WHITE)).fill(fill).corner_radius(PILL).min_size(vec2(120.0, 44.0))).clicked() { accept = true; }
            if ui.add(egui::Button::new("Cancel").fill(PRESSED).corner_radius(PILL).min_size(vec2(104.0, 44.0))).clicked() { close = true; }
        });
    });
    if m.should_close() { close = true; }
    if accept {
        if let Some(c) = app.confirm.take() { app.accept(c.act); }
    } else if close { app.confirm = None; }
}

fn access_dialog(ctx: &egui::Context, app: &mut App) {
    let (mut close, mut save) = (false, false);
    let m = egui::Modal::new(egui::Id::unique("access")).frame(dialog_frame()).show(ctx, |ui| {
        ui.set_width(480.0);
        match app.access.as_mut() {
            Some(AccessDialog::Show(code)) => {
                ui.add(egui::Label::new(bold("Your access code", 19.0)).wrap());
                ui.add_space(8.0);
                ui.add(egui::Label::new(muted("Type it once on each of your other devices: Cosmos Update → Settings → Private downloads → Enter code. Don't share it.")).wrap());
                ui.add_space(14.0);
                // not selectable: the code shouldn't end up in the clipboard history
                ui.add(egui::Label::new(RichText::new(code.as_str()).monospace().size(20.0).color(ACCENT_TEXT)).selectable(false));
            }
            Some(AccessDialog::Enter { typed, error }) => {
                ui.add(egui::Label::new(bold("Enter the access code", 19.0)).wrap());
                ui.add_space(8.0);
                ui.add(egui::Label::new(muted("The PC that publishes shows it in Cosmos Update → Settings → Private downloads. Capital letters and dashes don't matter.")).wrap());
                ui.add_space(12.0);
                let r = ui.add(egui::TextEdit::singleline(typed).font(egui::FontId::monospace(17.0)).hint_text("XXXXX-XXXXX-XXXXX-XXXXX-XXXXX").desired_width(f32::INFINITY).margin(Margin::symmetric(14, 12)));
                if r.changed() { *error = None; }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { save = true; } else if typed.is_empty() && !r.has_focus() { r.request_focus(); }
                if let Some(e) = error { ui.add_space(8.0); ui.add(egui::Label::new(RichText::new(e.as_str()).size(13.0).color(DANGER)).wrap()); }
            }
            None => {}
        }
        ui.add_space(16.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let entering = matches!(app.access, Some(AccessDialog::Enter { .. }));
            if entering && ui.add(egui::Button::new(bold("Save", 14.5).color(Color32::WHITE)).fill(ACCENT).corner_radius(PILL).min_size(vec2(120.0, 44.0))).clicked() { save = true; }
            if ui.add(egui::Button::new(if entering { "Cancel" } else { "Close" }).fill(PRESSED).corner_radius(PILL).min_size(vec2(104.0, 44.0))).clicked() { close = true; }
        });
    });
    if save { app.save_access(); } else if close || m.should_close() { app.access = None; }
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some((ok, msg, at)) = &app.toast else { return };
    if at.elapsed().as_secs_f32() > 4.0 + msg.len() as f32 / 40.0 { app.toast = None; return; }
    let screen = ctx.content_rect();
    let col = if *ok { TEXT } else { DANGER };
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false)
        .fixed_pos(egui::pos2(screen.center().x, screen.bottom() - 32.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            egui::Frame::new().fill(PRESSED).stroke(Stroke::new(1.0, Color32::from_white_alpha(20))).corner_radius(PILL).inner_margin(Margin::symmetric(24, 12))
                .show(ui, |ui| { ui.set_max_width(620.0); ui.label(RichText::new(msg.as_str()).size(14.0).color(col)); });
        });
    ctx.request_repaint_after(Duration::from_millis(500));
}
