//! The setup's pages: Welcome → Apps → Options → Installing → Done, and for `--uninstall`:
//! Remove → Removing → Done. One centred column (≤ 720 px, SUITE.md), One UI cards and switches.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{Align, Layout, RichText, Ui, vec2};

use crate::catalog::{self, APPS, EXTRAS, Group};
use crate::install::{self, Plan, Progress, Shared};
use crate::payload;
use crate::sys;
use crate::theme::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page { Welcome, Apps, Options, Working, Done, Remove }

pub struct Setup {
    pub page: Page,
    /// Running as the uninstaller (from %TEMP%), for this install folder.
    pub uninstall_root: Option<PathBuf>,
    existing: Option<PathBuf>,
    root: String,
    chosen: Vec<bool>,
    extras: Vec<bool>,
    replace_taskbar: bool,
    taskbar_autostart: bool,
    background_updates: bool,
    desktop_shortcuts: bool,
    galaxy_shell: bool,
    access_code: String,
    keep_data: bool,
    launch_taskbar: bool,
    open_update: bool,
    work: Option<Shared>,
    pc: sys::ThisPc,
    pub quit: bool,
    /// "Uninstall" on the welcome page: main starts the uninstaller copy, then this window closes.
    pub start_uninstall: Option<PathBuf>,
}

/// Apps this setup actually carries (a catalogue app that wasn't built isn't offered).
fn offered(i: usize) -> bool { payload::app(APPS[i].id).is_some() }

impl Setup {
    pub fn new(uninstall_root: Option<PathBuf>) -> Setup {
        let existing = install::existing_root();
        let root = existing.clone().unwrap_or_else(install::default_root);
        // Modify: what's installed now; fresh: the defaults
        let last: Option<Vec<String>> = sys::reg_string(sys::SETUP_KEY, "Apps").map(|s| s.split(',').map(str::to_string).collect());
        let chosen = APPS.iter().map(|a| a.required || match &existing {
            Some(r) => install::installed(r, a.id),
            None => a.default,
        }).collect();
        let last_extras: Option<Vec<String>> = sys::reg_string(sys::SETUP_KEY, "Extras").map(|s| s.split(',').map(str::to_string).collect());
        let extras = EXTRAS.iter().map(|x| last_extras.as_ref().is_none_or(|l| l.iter().any(|e| e == x.id) || last.is_none())).collect();
        let now = existing.as_deref().map(install::current_options).unwrap_or_default();
        let shell_now = existing.as_ref().is_none_or(|r| install::shell_is_ours(r));
        Setup {
            page: if uninstall_root.is_some() { Page::Remove } else { Page::Welcome },
            uninstall_root, existing, root: root.display().to_string(), chosen, extras,
            replace_taskbar: now.replace_windows_taskbar.unwrap_or_else(|| install::last_option("ReplaceWindowsTaskbar", true)),
            taskbar_autostart: now.taskbar_autostart.unwrap_or_else(|| install::last_option("TaskbarAutostart", true)),
            background_updates: now.background_updates.unwrap_or_else(|| install::last_option("BackgroundUpdates", true)),
            desktop_shortcuts: install::last_option("DesktopShortcuts", false),
            // on for a new install (the owner's choice); later whatever is set now, also when it was changed in the taskbar
            galaxy_shell: shell_now,
            access_code: String::new(),
            keep_data: true, launch_taskbar: true, open_update: false, work: None, pc: sys::this_pc(), quit: false, start_uninstall: None,
        }
    }

    /// The install folder as typed, without a trailing backslash.
    fn root_path(&self) -> PathBuf { PathBuf::from(self.root.trim().trim_end_matches('\\')) }

    fn chose(&self, id: &str) -> bool { APPS.iter().position(|a| a.id == id).is_some_and(|i| self.chosen[i] && offered(i)) }

    fn plan(&self) -> Plan {
        Plan {
            root: self.root_path(),
            apps: APPS.iter().enumerate().filter(|(i, _)| self.chosen[*i] && offered(*i)).map(|(_, a)| a.id.to_string()).collect(),
            extras: EXTRAS.iter().enumerate().filter(|(i, x)| self.extras[*i] && payload::extra(x.id).is_some()).map(|(_, x)| x.id.to_string()).collect(),
            replace_windows_taskbar: self.replace_taskbar,
            taskbar_autostart: self.taskbar_autostart,
            background_updates: self.background_updates,
            desktop_shortcuts: self.desktop_shortcuts,
            galaxy_shell: self.galaxy_shell,
            access_code: self.access_code.clone(),
        }
    }

    fn total_mb(&self) -> f64 {
        let apps: u64 = APPS.iter().enumerate().filter(|(i, _)| self.chosen[*i] && offered(*i)).filter_map(|(_, a)| payload::app(a.id)).map(|e| e.ulen).sum();
        let ex: u64 = EXTRAS.iter().enumerate().filter(|(i, x)| self.extras[*i] && self.chose(x.app)).filter_map(|(_, x)| payload::extra(x.id)).map(|e| e.ulen).sum();
        (apps + ex) as f64 / 1_048_576.0
    }

    fn start(&mut self, ctx: &egui::Context, uninstall: bool) {
        let p: Shared = Arc::new(Mutex::new(Progress::default()));
        let (p2, ctx) = (p.clone(), ctx.clone());
        let wake = move || ctx.request_repaint();
        if uninstall {
            let (root, keep) = (self.uninstall_root.clone().unwrap_or_default(), self.keep_data);
            std::thread::spawn(move || { install::run_uninstall(root, keep, p2); wake(); });
        } else {
            let plan = self.plan();
            std::thread::spawn(move || { install::run_install(plan, p2); wake(); });
        }
        self.work = Some(p);
        self.page = Page::Working;
    }

    /// Launch what was ticked on the Done page.
    pub fn finish(&self) {
        if self.uninstall_root.is_some() || !self.work_ok() { return; }
        let root = self.root_path();
        if self.launch_taskbar && self.chose("Taskbar") && (!install::shell_is_ours(&root) || sys::explorer_is_shell()) { sys::launch(&install::exe_of(&root, "Taskbar"), &[]); }
        if self.open_update { sys::launch(&install::exe_of(&root, "Update"), &[]); }
    }

    fn work_ok(&self) -> bool { self.work.as_ref().is_some_and(|w| matches!(w.lock().unwrap().done, Some(Ok(())))) }
}

// ---------------------------------------------------------------- drawing

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(CARD).corner_radius(CARD_R).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// A switch row: title, one line of explanation, switch on the right.
fn switch_row(ui: &mut Ui, title: &str, sub: &str, on: &mut bool, enabled: bool) {
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        let text_w = ui.available_width() - 72.0; // room for the switch
        ui.vertical(|ui| {
            ui.set_max_width(text_w);
            ui.add_space(2.0);
            ui.label(RichText::new(title).size(15.0).color(if enabled { TEXT } else { DISABLED }));
            if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).wrap()); }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if enabled { if switch(ui, *on) { *on = !*on; } } else { ui.add_enabled_ui(false, |ui| switch(ui, *on)); }
        });
    });
}

fn steps(ui: &mut Ui, page: Page, uninstall: bool) {
    let names: &[&str] = if uninstall { &["Remove", "Removing", "Done"] } else { &["Welcome", "Apps", "Options", "Install", "Done"] };
    let at = match (uninstall, page) {
        (true, Page::Remove) => 0, (true, Page::Working) => 1, (true, _) => 2,
        (_, Page::Welcome) => 0, (_, Page::Apps) => 1, (_, Page::Options) => 2, (_, Page::Working) => 3, _ => 4,
    };
    ui.horizontal(|ui| {
        for (i, n) in names.iter().enumerate() {
            if i > 0 { ui.label(RichText::new("·").color(DISABLED)); }
            let c = if i == at { ACCENT_TEXT } else if i < at { MUTED } else { DISABLED };
            ui.label(RichText::new(*n).size(13.0).color(c));
        }
    });
}

pub fn draw(ui: &mut Ui, s: &mut Setup) {
    let uninstall = s.uninstall_root.is_some();
    let ctx = ui.ctx().clone();
    egui::Panel::bottom("buttons").frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(24, 16))).show_separator_line(false).show(ui, |ui| {
        let w = ui.available_width().min(720.0);
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            ui.allocate_ui_with_layout(vec2(w, 44.0), Layout::right_to_left(Align::Center), |ui| buttons(ui, s, &ctx));
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(s.page as u8).auto_shrink([false, false]).show(ui, |ui| {
            let w = ui.available_width().min(720.0);
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.add_space(24.0);
                    steps(ui, s.page, uninstall);
                    ui.add_space(8.0);
                    match s.page {
                        Page::Welcome => welcome(ui, s),
                        Page::Apps => apps(ui, s),
                        Page::Options => options(ui, s),
                        Page::Working => working(ui, s),
                        Page::Done => done(ui, s),
                        Page::Remove => remove(ui, s),
                    }
                    ui.add_space(24.0);
                });
            });
        });
    });
}

fn buttons(ui: &mut Ui, s: &mut Setup, ctx: &egui::Context) {
    // right to left: primary first
    match s.page {
        Page::Welcome => {
            if pill(ui, "Next", true, true).clicked() { s.page = Page::Apps; }
            if pill(ui, "Cancel", false, true).clicked() { s.quit = true; }
            if let Some(r) = s.existing.clone() {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if egui::Button::new(RichText::new("Uninstall…").color(DANGER).size(14.5)).fill(PRESSED).corner_radius(PILL).min_size(vec2(0.0, 40.0)).ui(ui).clicked() {
                        s.start_uninstall = Some(r);
                        s.quit = true;
                    }
                });
            }
        }
        Page::Apps => {
            let any = (0..APPS.len()).any(|i| s.chosen[i] && offered(i));
            if pill(ui, "Next", true, any).clicked() { s.page = Page::Options; }
            if pill(ui, "Back", false, true).clicked() { s.page = Page::Welcome; }
        }
        Page::Options => {
            let ok = root_problem(&s.root).is_none();
            let label = if s.existing.is_some() { "Apply changes" } else { "Install" };
            if pill(ui, label, true, ok).clicked() { s.start(ctx, false); }
            if pill(ui, "Back", false, true).clicked() { s.page = Page::Apps; }
        }
        Page::Working => {
            let finished = s.work.as_ref().is_some_and(|w| w.lock().unwrap().done.is_some());
            if finished { s.page = Page::Done; ctx.request_repaint(); }
            let _ = pill(ui, "Please wait…", false, false);
        }
        Page::Done => {
            if pill(ui, if s.work_ok() { "Finish" } else { "Close" }, true, true).clicked() { s.finish(); s.quit = true; }
        }
        Page::Remove => {
            if egui::Button::new(RichText::new("Remove").color(egui::Color32::WHITE).size(14.5)).fill(DANGER).corner_radius(PILL).min_size(vec2(0.0, 40.0)).ui(ui).clicked() { s.start(ctx, true); }
            if pill(ui, "Cancel", false, true).clicked() { s.quit = true; }
        }
    }
}

use egui::Widget;

fn welcome(ui: &mut Ui, s: &mut Setup) {
    ui.label(bold("Cosmos Suite", 28.0));
    ui.label(muted("Your Cosmos apps for this PC: built for x64, tuned for the Ryzen and the Radeon in it."));
    ui.add_space(16.0);
    if let Some(r) = &s.existing {
        card(ui, |ui| {
            ui.label(bold("Already installed", 15.0));
            ui.add(egui::Label::new(muted(format!("Cosmos Suite is in {}. Add or remove apps, repair it, or uninstall it.", r.display()))).wrap());
        });
        ui.add_space(12.0);
    }
    card(ui, |ui| {
        ui.label(bold("This PC", 15.0));
        ui.add_space(4.0);
        let pc = &s.pc;
        let rows = [
            ("Processor", if pc.cpu.is_empty() { "–".to_string() } else { format!("{} · {} threads", pc.cpu, pc.threads) }),
            ("Graphics", if pc.gpu.is_empty() { "–".into() } else { pc.gpu.clone() }),
            ("Memory", if pc.ram_gb > 0 { format!("{} GB", pc.ram_gb) } else { "–".into() }),
            ("Screens", if pc.screens.is_empty() { "–".into() } else { pc.screens.join(" + ") }),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            if i > 0 { divider(ui); }
            ui.horizontal(|ui| {
                ui.set_min_height(36.0);
                ui.label(RichText::new(*k).color(MUTED).size(14.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.add(egui::Label::new(RichText::new(v).size(14.0)).truncate()); });
            });
        }
    });
    ui.add_space(12.0);
    card(ui, |ui| {
        ui.add(egui::Label::new(muted("Installs for you only (no administrator needed). Nothing is sent anywhere; updates come from your own server, signed with your key.")).wrap());
    });
}

fn apps(ui: &mut Ui, s: &mut Setup) {
    ui.label(bold("Choose apps", 28.0));
    ui.label(muted(format!("{:.0} MB on disk", s.total_mb())));
    for g in Group::ALL {
        let idx: Vec<usize> = (0..APPS.len()).filter(|&i| APPS[i].group == g && offered(i)).collect();
        if idx.is_empty() { continue; }
        section(ui, g.name());
        card(ui, |ui| {
            for (n, &i) in idx.iter().enumerate() {
                let a = &APPS[i];
                if n > 0 { divider(ui); }
                let mb = payload::app(a.id).map(|e| e.ulen as f64 / 1_048_576.0).unwrap_or(0.0);
                let ver = payload::app(a.id).map(|e| e.version.clone()).unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.set_min_height(56.0);
                    let mut on = s.chosen[i];
                    ui.vertical(|ui| {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(catalog::display_name(a.id)).size(15.0));
                            ui.label(RichText::new(format!("{ver} · {mb:.0} MB")).size(12.5).color(DISABLED));
                        });
                        ui.add(egui::Label::new(muted(a.about)).wrap());
                        if let Some(n) = a.note { ui.add(egui::Label::new(RichText::new(n).size(12.5).color(WARN)).wrap()); }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if a.required { ui.add_enabled_ui(false, |ui| switch(ui, true)); } else if switch(ui, on) { on = !on; }
                    });
                    s.chosen[i] = on || a.required;
                });
                // the app's extras, indented under it while it's ticked
                for (k, x) in EXTRAS.iter().enumerate().filter(|(_, x)| x.app == a.id) {
                    let Some(e) = payload::extra(x.id) else { continue };
                    if !s.chosen[i] { continue; }
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        let mut on = s.extras[k];
                        ui.vertical(|ui| {
                            ui.label(RichText::new(x.label).size(14.0));
                            ui.label(muted(format!("{:.0} MB · DirectML on the Radeon is usually faster; the speed test picks", e.ulen as f64 / 1_048_576.0)));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if switch(ui, on) { on = !on; } });
                        s.extras[k] = on;
                    });
                }
            }
        });
    }
}

fn root_problem(root: &str) -> Option<&'static str> {
    let r = root.trim().trim_end_matches('\\');
    // "C:\\name", spelled the way Windows reports it: later on, paths are compared with it
    let mut parts = r.split('\\');
    let drive = parts.next().unwrap_or_default().as_bytes();
    let good = drive.len() == 2 && drive[0].is_ascii_alphabetic() && drive[1] == b':'
        && r.len() > 3 && parts.all(|p| !p.is_empty() && !p.ends_with(['.', ' ']) && !p.contains(|c: char| c < ' ' || r#"/:*?"<>|"#.contains(c)));
    if !good { return Some("Choose a folder like C:\\Users\\…\\Cosmos Suite."); }
    if sys::inside(r, &sys::env_dir("SystemRoot")) { return Some("Not inside the Windows folder."); }
    if r.to_lowercase().contains("program files") { return Some("Program Files needs an administrator: pick a folder of your own."); }
    None
}

/// How to get Explorer back, in the setup and on its last page.
const SHELL_WAYS_BACK: &str = "To go back for good, open \"Restore Windows shell\" on the desktop. If something is stuck, Ctrl+Shift+Alt+E brings Explorer back until you sign out. So does Task Manager (Ctrl+Alt+Del): Run new task, explorer.exe.";

fn options(ui: &mut Ui, s: &mut Setup) {
    ui.label(bold("Options", 28.0));
    section(ui, "Install folder");
    card(ui, |ui| {
        if s.existing.is_some() {
            ui.label(RichText::new(&s.root).size(14.5));
            ui.label(muted("Cosmos Suite is already installed here. Uninstall first to move it."));
        } else {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut s.root).desired_width(ui.available_width() - 110.0).min_size(vec2(0.0, 36.0)).align(egui::Align2::LEFT_CENTER));
                if pill(ui, "Browse…", false, true).clicked() && let Some(p) = sys::pick_folder(&s.root_path()) {
                    // the apps get their own "Cosmos Suite" folder inside whatever was picked
                    s.root = if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Cosmos Suite")) { p } else { p.join("Cosmos Suite") }.display().to_string();
                }
            });
            match root_problem(&s.root) {
                Some(why) => { ui.label(RichText::new(why).size(13.0).color(DANGER)); }
                None => { ui.label(muted("For you only; no administrator needed. Settings stay in %LOCALAPPDATA%\\GalaxyStudio.")); }
            }
        }
        ui.add_space(4.0);
        ui.label(muted("Start menu folder: Cosmos Suite"));
    });
    section(ui, "Cosmos Taskbar");
    card(ui, |ui| {
        let tb = s.chose("Taskbar");
        switch_row(ui, "Use Cosmos Taskbar instead of the Windows taskbar", "Hides the Windows taskbar while Cosmos Taskbar runs. Uninstalling gives it back.", &mut s.replace_taskbar, tb);
        divider(ui);
        switch_row(ui, "Start Cosmos Taskbar with Windows", "On both screens: the full bar on the main one.", &mut s.taskbar_autostart, tb);
        divider(ui);
        switch_row(ui, "Use Cosmos Shell instead of Explorer", "From the next sign-in. The Windows taskbar, Start menu and desktop no longer run.", &mut s.galaxy_shell, tb);
        if tb && s.galaxy_shell {
            ui.add(egui::Label::new(muted(SHELL_WAYS_BACK)).wrap());
            if !s.chose("Desktop") {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new("Cosmos Desktop isn't selected: your desktop will have no icons.").size(13.0).color(WARN)).wrap());
            }
        }
    });
    section(ui, "Updates and shortcuts");
    card(ui, |ui| {
        switch_row(ui, "Check for updates in the background", "Once a day from your server, only on an unmetered connection.", &mut s.background_updates, true);
        divider(ui);
        ui.add_space(4.0);
        ui.label(RichText::new("Access code for updates (optional)").size(15.0));
        ui.add(egui::Label::new(muted("Your downloads are private. Copy the code from Cosmos Update on your laptop, or enter it later in Cosmos Update on this PC.")).wrap());
        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut s.access_code).password(true).hint_text("Paste the code").desired_width(ui.available_width()).min_size(vec2(0.0, 36.0)).align(egui::Align2::LEFT_CENTER));
        if !s.access_code.trim().is_empty() && !install::looks_like_code(&s.access_code) {
            ui.add(egui::Label::new(RichText::new("This doesn't look complete: the code has 25 letters and digits.").size(13.0).color(WARN)).wrap());
        }
        ui.add_space(4.0);
        divider(ui);
        switch_row(ui, "Desktop shortcuts", "Icons for the apps on the desktop.", &mut s.desktop_shortcuts, true);
    });
}

fn working(ui: &mut Ui, s: &mut Setup) {
    let Some(w) = &s.work else { return };
    let g = w.lock().unwrap();
    ui.label(bold(if s.uninstall_root.is_some() { "Removing Cosmos Suite" } else { "Installing" }, 28.0));
    ui.add_space(16.0);
    card(ui, |ui| {
        ui.label(RichText::new(&g.step).size(15.0));
        ui.add_space(8.0);
        progress(ui, g.frac);
        ui.add_space(8.0);
        for l in g.log.iter().rev().take(6).rev() { ui.label(muted(l)); }
    });
    if g.done.is_none() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
}

fn done(ui: &mut Ui, s: &mut Setup) {
    let Some(w) = s.work.clone() else { return };
    let g = w.lock().unwrap();
    let uninstall = s.uninstall_root.is_some();
    match &g.done {
        Some(Ok(())) => {
            ui.label(bold(if uninstall { "Cosmos Suite was removed" } else { "Cosmos Suite is ready" }, 28.0));
            ui.add_space(16.0);
            card(ui, |ui| { for l in g.log.iter().rev().take(3).rev() { ui.add(egui::Label::new(muted(l)).wrap()); } });
            if !uninstall {
                drop(g);
                ui.add_space(12.0);
                if s.chose("Taskbar") && install::shell_is_ours(&s.root_path()) {
                    card(ui, |ui| {
                        ui.label(RichText::new("Sign out and in again to start Cosmos Shell").size(15.0));
                        ui.add(egui::Label::new(muted(SHELL_WAYS_BACK)).wrap());
                    });
                    ui.add_space(12.0);
                }
                card(ui, |ui| {
                    let tb = s.chose("Taskbar");
                    switch_row(ui, "Start Cosmos Taskbar now", "", &mut s.launch_taskbar, tb);
                    divider(ui);
                    switch_row(ui, "Open Cosmos Update", "See which apps have updates on your server.", &mut s.open_update, true);
                });
            }
        }
        Some(Err(e)) => {
            ui.label(bold("Something went wrong", 28.0));
            ui.add_space(16.0);
            card(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(e).color(DANGER).size(14.5)).wrap());
                ui.add_space(4.0);
                ui.add(egui::Label::new(muted("Run the setup again to finish or repair it. Your settings weren't touched.")).wrap());
            });
        }
        None => {}
    }
}

fn remove(ui: &mut Ui, s: &mut Setup) {
    ui.label(bold("Remove Cosmos Suite", 28.0));
    ui.add_space(16.0);
    card(ui, |ui| {
        let r = s.uninstall_root.clone().unwrap_or_default();
        ui.add(egui::Label::new(muted(format!("Removes every Cosmos app in {}, their shortcuts and sign-in entries. Windows' taskbar and desktop icons come back.", r.display()))).wrap());
    });
    ui.add_space(12.0);
    card(ui, |ui| {
        switch_row(ui, "Keep my settings and app data", "Libraries, the photo index, accounts and layouts stay in %LOCALAPPDATA%\\GalaxyStudio for a later install.", &mut s.keep_data, true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_folders() {
        for good in [r"C:\Users\Me\AppData\Local\Programs\Galaxy Studio", r"D:\Apps\", r" d:\My Apps\Größe ", r"C:\WindowsApps2"] {
            assert_eq!(root_problem(good), None, "{good}");
        }
        for bad in ["", "C:", r"C:\", r"C:\\", "C:/Apps", "C:apps", r"C:\a\..\Windows", r"\\server\share\x", r"C:\Windows\x", r"C:\Program Files\x", r"C:\a|b"] {
            assert!(root_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn free_space_of_a_folder_that_is_not_there_yet() {
        assert!(sys::free_bytes(std::path::Path::new(r"C:\not\there\yet")).is_some_and(|b| b > 0));
    }
}
