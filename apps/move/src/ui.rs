//! The window: which laptop is this, the code, what to move, progress, result. Same One UI look as
//! the other Cosmos apps (theme.rs).

use egui::{Align, Layout, RichText, vec2};

use crate::code::Code;
use crate::model::*;
use crate::theme::*;
use crate::{new, old, sys};

#[derive(Clone, Copy, PartialEq)]
enum Side { None, Old, New }

pub struct Ui {
    pub shared: Shared,
    pub quit: bool,
    side: Side,
    typed: String,
    address: String,
    direct: bool,
    more: bool,
    running: bool,
    asked_close: bool,
    model: String,
}

impl Ui {
    pub fn new() -> Ui {
        Ui { shared: Shared::default(), quit: false, side: Side::None, typed: String::new(), address: String::new(), direct: true, more: false, running: false, asked_close: false, model: sys::model() }
    }

    /// The first click on X during a copy only warns.
    pub fn may_close(&mut self) -> bool {
        let busy = self.running && self.shared.with(|s| matches!(s.stage, Stage::Copying | Stage::Finishing | Stage::Programs));
        !busy || std::mem::replace(&mut self.asked_close, true)
    }

    fn start_old(&mut self) {
        let Some(code) = Code::parse(&self.typed) else { return };
        let (sh, direct, own) = (self.shared.clone(), self.direct, self.address.trim().parse().ok());
        self.running = true;
        std::thread::spawn(move || old::run(sh, code, direct, own));
    }
    fn start_new(&mut self) {
        let (sh, direct) = (self.shared.clone(), self.direct);
        self.running = true;
        let code = Code::new();
        #[cfg(feature = "selftest")]
        let code = std::env::var("GM_CODE").ok().and_then(|c| Code::parse(&c)).unwrap_or(code);
        std::thread::spawn(move || new::run(sh, code, direct));
    }
    fn back(&mut self) {
        self.shared.with(|s| s.quit = true);
        let model = std::mem::take(&mut self.model);
        *self = Ui { model, ..Ui::new() };
    }
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(CARD).corner_radius(CARD_R).inner_margin(egui::Margin::same(16)).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui); });
}
fn wrap(ui: &mut egui::Ui, t: RichText) { ui.add(egui::Label::new(t).wrap()); }

fn switch_row(ui: &mut egui::Ui, title: &str, sub: &str, on: &mut bool) {
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        let w = ui.available_width() - 72.0;
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.add_space(2.0);
            ui.label(RichText::new(title).size(15.0));
            if !sub.is_empty() { wrap(ui, muted(sub)); }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| if switch(ui, *on) { *on = !*on; });
    });
}

pub fn draw(ui: &mut egui::Ui, u: &mut Ui) {
    let stage = u.shared.0.lock().unwrap().stage;
    egui::Panel::bottom("buttons").frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(24, 16))).show_separator_line(false).show(ui, |ui| {
        let w = ui.available_width().min(720.0);
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            ui.allocate_ui_with_layout(vec2(w, 44.0), Layout::right_to_left(Align::Center), |ui| buttons(ui, u, stage));
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(("page", u.side as u8, u.running, stage as u8)).auto_shrink([false, false]).show(ui, |ui| {
            let w = ui.available_width().min(720.0);
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.add_space(24.0);
                    page(ui, u, stage);
                    ui.add_space(24.0);
                });
            });
        });
    });
    // progress moves on its own; nothing else does
    if u.running && !matches!(stage, Stage::Choose | Stage::Done | Stage::Failed) { ui.ctx().request_repaint_after(std::time::Duration::from_millis(500)); }
}

fn page(ui: &mut egui::Ui, u: &mut Ui, stage: Stage) {
    if !u.running {
        match u.side { Side::None => choose_side(ui, u), Side::Old => enter_code(ui, u), Side::New => before_new(ui, u) }
        return;
    }
    match (u.side, stage) {
        (_, Stage::Failed) => { title(ui, "That didn't work"); let t = u.shared.0.lock().unwrap().status.clone(); card(ui, |ui| wrap(ui, RichText::new(t).color(DANGER))); }
        (Side::New, Stage::Linking) => show_code(ui, u),
        (Side::New, Stage::Choose) => choose(ui, u),
        (Side::New, Stage::Done) => done_new(ui, u),
        (Side::Old, Stage::Done) => {
            title(ui, "Everything you picked was handed over");
            card(ui, |ui| {
                wrap(ui, RichText::new("Nothing on this laptop was changed or deleted. For anything else, open Cosmos Move on both laptops again."));
                wrap(ui, muted("Look through your files on the new laptop first. Until you're sure, keep this one as it is and switched off: your phone would otherwise see two laptops with the same Cosmos Share pairing."));
            });
        }
        _ => progress_page(ui, u, stage),
    }
}

fn title(ui: &mut egui::Ui, t: &str) { ui.label(bold(t, 28.0)); ui.add_space(16.0); }

fn choose_side(ui: &mut egui::Ui, u: &mut Ui) {
    title(ui, "Which laptop is this?");
    let m = u.model.to_lowercase();
    let guess = if m.contains("book s") || m.contains("767x") { Side::Old } else if m.contains("book4") { Side::New } else { Side::None };
    for (side, name, about) in [
        (Side::New, "The new one", "Your files, apps and settings come here."),
        (Side::Old, "The old one", "It is only read. Nothing on it is changed or deleted."),
    ] {
        let r = egui::Frame::new().fill(CARD).corner_radius(CARD_R).inner_margin(egui::Margin::same(20)).stroke(egui::Stroke::new(1.5, if side == guess { ACCENT } else { CARD })).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(bold(name, 18.0));
            wrap(ui, muted(about));
            if side == guess { ui.label(RichText::new(format!("This looks like it: {}", u.model)).size(13.0).color(ACCENT_TEXT)); }
        }).response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() { u.side = side; }
        ui.add_space(12.0);
    }
    if guess == Side::None && !u.model.is_empty() { ui.label(muted(format!("This laptop: {}", u.model))); }
}

fn link_options(ui: &mut egui::Ui, u: &mut Ui) {
    ui.add_space(12.0);
    if !u.more { if ui.add(egui::Button::new(muted("Other ways to connect")).fill(BG)).clicked() { u.more = true; } return; }
    let old = u.side == Side::Old;
    card(ui, |ui| {
        switch_row(ui, "Connect the laptops directly", "Off: they meet on the network both are in, by Wi-Fi or a network cable between them. Set it the same on both.", &mut u.direct);
        if old && !u.direct {
            divider(ui);
            ui.label(RichText::new("Address of the new laptop").size(15.0));
            ui.add(egui::TextEdit::singleline(&mut u.address).hint_text("Only if it isn't found by itself").desired_width(260.0).margin(egui::Margin::symmetric(12, 10)));
        }
    });
}

fn before_new(ui: &mut egui::Ui, u: &mut Ui) {
    title(ui, "Get the new laptop ready");
    card(ui, |ui| {
        wrap(ui, RichText::new("Plug in both chargers, put the laptops next to each other and leave both lids open. Keep this one connected to its usual Wi-Fi: then the direct link can use the fast 5 GHz band. The files still go straight from laptop to laptop."));
        ui.add_space(6.0);
        wrap(ui, muted("Windows asks for permission once, so that the old laptop may connect. It lasts until you close Cosmos Move."));
    });
    link_options(ui, u);
}

fn enter_code(ui: &mut egui::Ui, u: &mut Ui) {
    title(ui, "Type the code from the new laptop");
    card(ui, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut u.typed).hint_text("ABCDE-FGHJK").font(egui::FontId::monospace(30.0)).char_limit(14).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(16, 14)));
        if u.typed.is_empty() && ui.memory(|m| m.focused().is_none()) { r.request_focus(); }
        let letters = u.typed.chars().filter(|c| !c.is_whitespace() && *c != '-').count();
        if letters >= crate::code::LEN && Code::parse(&u.typed).is_none() { ui.label(RichText::new("That can't be the code. Please compare it once more.").color(WARN).size(13.0)); }
        else { wrap(ui, muted("Open Cosmos Move on the new laptop to see it. Close other programs here first, so that no file is in use.")); }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { u.start_old(); }
    });
    if sys::on_battery() { ui.add_space(12.0); card(ui, |ui| wrap(ui, RichText::new("This laptop runs on battery. Plug it in, the move can take a while.").color(WARN))); }
    link_options(ui, u);
}

fn show_code(ui: &mut egui::Ui, u: &mut Ui) {
    title(ui, "Now go to the old laptop");
    let s = u.shared.0.lock().unwrap();
    card(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            ui.label(muted("Open Cosmos Move there and type this code"));
            ui.add_space(6.0);
            ui.label(RichText::new(if s.code.is_empty() { "…" } else { &s.code }).font(egui::FontId::monospace(44.0)).color(ACCENT_TEXT));
            ui.add_space(12.0);
        });
    });
    ui.add_space(12.0);
    card(ui, |ui| {
        wrap(ui, RichText::new(&s.status));
        wrap(ui, muted(match s.direct { Some(true) => "The direct link is open. The old laptop joins it by itself.", Some(false) => "Both laptops need to be in the same network.", None => "" }));
        for l in &s.log { wrap(ui, RichText::new(l).size(13.0).color(WARN)); }
        if s.direct == Some(false) {
            let a: Vec<String> = crate::net::addresses().iter().map(|a| a.to_string()).collect();
            if !a.is_empty() { wrap(ui, muted(format!("Address of this laptop: {}", a.join(" or ")))); }
        }
    });
}

fn choose(ui: &mut egui::Ui, u: &mut Ui) {
    title(ui, "What should move?");
    let mut s = u.shared.0.lock().unwrap();
    let s = &mut *s;
    ui.label(muted(format!("From {}", s.peer)));
    ui.add_space(8.0);
    card(ui, |ui| for (i, (c, files, b, on)) in s.cats.iter_mut().enumerate() {
        if i > 0 { divider(ui); }
        let size = if *files == 0 { String::new() } else if *files == 1 { format!("1 file, {}", bytes(*b)) } else { format!("{files} files, {}", bytes(*b)) };
        let sub = [size.as_str(), c.about()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(". ");
        ui.push_id(i, |ui| switch_row(ui, c.name(), &sub, on));
    });
    if !s.status.is_empty() { ui.add_space(8.0); ui.label(muted(&s.status)); }
    let need: u64 = s.cats.iter().filter(|c| c.3).map(|c| c.2).sum();
    ui.add_space(12.0);
    card(ui, |ui| {
        ui.label(RichText::new(format!("{} selected, {} free on this laptop", bytes(need), bytes(s.free))));
        if need + (5 << 30) > s.free { wrap(ui, RichText::new("That doesn't fit. Switch something off above.").color(WARN).size(13.0)); }
        if s.summary.onedrive_files > 0 { wrap(ui, muted(format!("{} more files ({}) are already in OneDrive. They come back when you sign in to OneDrive here.", s.summary.onedrive_files, bytes(s.summary.onedrive_bytes)))); }
        wrap(ui, muted("Websites and browsers, WhatsApp, Claude, Discord and Spotify's player ask you to sign in once more."));
    });
    if !s.summary.programs.is_empty() {
        section(ui, "Install these programs again");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                wrap(ui, muted("From Microsoft's program list, after the files. Needs internet."));
                let all = s.programs_on.iter().all(|x| *x);
                if ui.add(egui::Button::new(RichText::new(if all { "None" } else { "All" }).color(ACCENT_TEXT)).fill(CARD)).clicked() { s.programs_on.fill(!all); }
            });
            for (p, on) in s.summary.programs.iter().zip(s.programs_on.iter_mut()) { ui.checkbox(on, &p.id); }
        });
    }
}

fn duration(s: f64) -> String {
    let m = (s / 60.0).ceil() as u64;
    if m >= 60 { format!("about {} h {} min left", m / 60, m % 60) } else if m <= 1 { "about a minute left".into() } else { format!("about {m} min left") }
}

fn progress_page(ui: &mut egui::Ui, u: &mut Ui, stage: Stage) {
    let mut s = u.shared.0.lock().unwrap();
    let speed = if stage == Stage::Copying { s.speed() } else { None };
    let old = u.side == Side::Old;
    title(ui, match stage {
        Stage::Linking => "Connecting", Stage::Looking => if old { "Looking at your files" } else { "Looking at the old laptop" }, Stage::Choose => "Go on with the new laptop",
        Stage::Copying => if old { "Handing over your files" } else { "Moving your files" }, Stage::Programs => "Installing programs", _ => "Almost done",
    });
    card(ui, |ui| {
        if stage == Stage::Copying && s.total_files > 0 {
            let f = if s.total_bytes > 0 { s.done_bytes as f32 / s.total_bytes as f32 } else { s.done_files as f32 / s.total_files as f32 };
            ui.label(bold(format!("{} of {}", bytes(s.done_bytes), bytes(s.total_bytes)), 18.0));
            progress(ui, f);
            let left = s.total_bytes.saturating_sub(s.done_bytes);
            let mut l = format!("{} left in {} files", bytes(left), s.total_files.saturating_sub(s.done_files));
            if let Some(v) = speed {
                // the time from the whole run: many small files and one big one differ a lot
                let t = s.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
                let mean = s.done_bytes.saturating_sub(s.start_bytes) as f64 / t.max(0.1);
                l += &format!(" · now {}/s", bytes(v as u64));
                if mean > 1.0 { l += &format!(" · {}", duration(left as f64 / mean)); }
            }
            ui.label(RichText::new(l));
            ui.add(egui::Label::new(muted(&s.current)).truncate());
        } else if stage == Stage::Looking || (old && s.found_files > 0 && stage != Stage::Choose) {
            ui.label(bold(format!("{} files, {}", s.found_files, bytes(s.found_bytes)), 18.0));
            progress_soft(ui);
        }
        let status = match (stage, old) { (Stage::Choose, true) => "It shows what can move. This laptop does the rest by itself.", _ => &s.status };
        if !status.is_empty() { wrap(ui, RichText::new(status)); }
        if s.hint { wrap(ui, RichText::new("Not found yet. Is the code the same as on the new laptop, and does it still show it? Is Wi-Fi switched on here?").color(WARN).size(13.0)); }
        if s.connected { ui.label(muted(match s.direct { Some(true) => "Connected directly, laptop to laptop, and encrypted.", _ => "Connected over the shared network, encrypted." })); }
        if let Some(t) = s.link_text() { ui.label(muted(t)); }
        if s.slow_band() { wrap(ui, muted("That is the slower Wi-Fi band. Close together it is fastest. A network cable is quicker: close Cosmos Move on both, connect them, and switch the direct connection off under Other ways to connect. It goes on where it stopped.")); }
    });
    if old {
        for l in &s.log { ui.add_space(8.0); wrap(ui, RichText::new(l).size(13.0).color(WARN)); }
        ui.add_space(12.0);
        wrap(ui, muted(if s.direct == Some(true) || !s.connected { "Leave the lid open. This laptop has no internet while it is linked directly; your Wi-Fi comes back afterwards." } else { "Leave the lid open." }));
    }
    else if matches!(stage, Stage::Copying | Stage::Finishing | Stage::Programs) {
        ui.add_space(12.0);
        wrap(ui, muted("Leave both lids open and both laptops plugged in. With a lid closed Windows goes to sleep and the copy stops until you open it again."));
        if stage == Stage::Copying { wrap(ui, muted("You can use this laptop meanwhile. The Cosmos apps close for a moment at the end, then open again.")); }
    }
    if !s.open_apps.is_empty() {
        ui.add_space(12.0);
        card(ui, |ui| wrap(ui, RichText::new(format!("Please save your work in {} and close it. The settings from the old laptop go in place right after.", s.open_apps.join(", "))).color(WARN)));
    }
    if !s.problems.is_empty() { ui.add_space(12.0); ui.label(RichText::new(format!("{} files had a problem so far. They are listed at the end.", s.problems.len())).size(13.0).color(WARN)); }
    if u.asked_close { ui.add_space(12.0); card(ui, |ui| wrap(ui, RichText::new("Still working. Close the window again to stop: what was copied stays, and the next start goes on from there.").color(WARN))); }
}

/// Busy without a known end: a quiet full bar, not an animation that redraws all the time.
fn progress_soft(ui: &mut egui::Ui) { let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), egui::Sense::hover()); ui.painter().rect_filled(r, PILL, tint(ACCENT)); }

fn done_new(ui: &mut egui::Ui, u: &mut Ui) {
    let s = u.shared.0.lock().unwrap();
    let only_keys = s.cats.iter().all(|c| c.3 == (c.0 == Cat::Keys));
    title(ui, if s.problems.is_empty() && only_keys { "Your keys are here" } else if s.problems.is_empty() { "Your things are here" } else { "Your things are here, with a few exceptions" });
    card(ui, |ui| {
        ui.label(bold(format!("{} files, {}", s.done_files, bytes(s.done_bytes)), 18.0));
        if s.keys_checked > 0 { wrap(ui, RichText::new(format!("{} key files were read back and match the old laptop.", s.keys_checked)).color(ACCENT_TEXT)); }
        for l in &s.log { wrap(ui, muted(l)); }
    });
    if !s.problems.is_empty() {
        section(ui, "Didn't work");
        card(ui, |ui| { for l in s.problems.iter().take(30) { wrap(ui, muted(l)); } if s.problems.len() > 30 { ui.label(muted(format!("and {} more in the report", s.problems.len() - 30))); } });
    }
    section(ui, "Next");
    if !s.cats.iter().any(|c| c.0 == Cat::Suite && c.3) {
        card(ui, |ui| wrap(ui, RichText::new("Only what you picked is here. For the rest, open Cosmos Move on both laptops again, any time. Don't reset the old one before that.")));
        return;
    }
    card(ui, |ui| {
        wrap(ui, RichText::new("Sign out and in once, so that every Cosmos app starts with the settings from the old laptop."));
        wrap(ui, RichText::new("Sign in to your browsers, OneDrive and the web apps."));
        wrap(ui, RichText::new("Look through your files, then switch the old laptop off and leave it off. Cosmos Share and Cosmos Taskbar mustn't run on both: your phone would take them for one laptop, and files could land on the old one. Don't reset it until you're sure."));
    });
}

fn buttons(ui: &mut egui::Ui, u: &mut Ui, stage: Stage) {
    if !u.running {
        match u.side {
            Side::None => {}
            Side::Old => { let ok = Code::parse(&u.typed).is_some(); if pill(ui, "Connect", true, ok).clicked() { u.start_old(); } if pill(ui, "Back", false, true).clicked() { u.back(); } }
            Side::New => { if pill(ui, "Show the code", true, true).clicked() { u.start_new(); } if pill(ui, "Back", false, true).clicked() { u.back(); } }
        }
        return;
    }
    match (u.side, stage) {
        (Side::New, Stage::Choose) => {
            let ok = { let s = u.shared.0.lock().unwrap(); s.cats.iter().any(|c| c.3) && s.cats.iter().filter(|c| c.3).map(|c| c.2).sum::<u64>() + (5 << 30) <= s.free && s.connected && !s.go };
            if pill(ui, "Start moving", true, ok).clicked() { u.shared.with(|s| s.go = true); }
            // a matter of seconds, and the rest can follow any time
            let keys = { let s = u.shared.0.lock().unwrap(); s.connected && !s.go };
            if pill(ui, "Only the keys now", false, keys).clicked() { u.shared.with(|s| { for c in &mut s.cats { c.3 = c.0 == Cat::Keys; } s.programs_on.fill(false); s.go = true; }); }
        }
        (_, Stage::Done) => {
            if pill(ui, "Close", true, true).clicked() { u.quit = true; }
            let r = u.shared.0.lock().unwrap().report.clone();
            if let Some(r) = r { if pill(ui, "Open report", false, true).clicked() { sys::open_path(&r); } if pill(ui, "Open folder", false, true).clicked() { sys::open_path(r.parent().unwrap()); } }
        }
        (_, Stage::Failed) => if pill(ui, "Try again", true, true).clicked() { let side = u.side; u.back(); u.side = side; },
        (Side::New, Stage::Linking) => if pill(ui, "Back", false, true).clicked() { u.back(); },
        (Side::Old, Stage::Linking | Stage::Looking) if !u.shared.0.lock().unwrap().connected => if pill(ui, "Back", false, true).clicked() { u.back(); },
        _ => {}
    }
}
