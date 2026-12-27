//! Settings window: One UI cards for layout, look, behaviour, pinned apps and the Windows taskbar.

use egui::{RichText, Ui};

use super::{bold, ic, pal, segmented, switch};
use crate::config::{Align, Backdrop, BatteryStyle, Config, NowBarPos, SearchAction, Shape, SuiteLook, TrayAction};

pub enum Cmd {
    /// Spotify: sign in with the Client ID in settings / forget the sign-in.
    SpotifyConnect,
    SpotifyDisconnect,
    /// Layout/behaviour changed: save and re-place the bar.
    Changed,
    /// Material or palette changed: write suite.json (every Cosmos Studio app follows).
    LookChanged,
    Autostart(bool),
    WindowsTaskbar(bool),
    RemovePin(usize),
    /// Add the apps pinned to Windows' own taskbar.
    ImportPins,
    /// Search history on/off (off also forgets it).
    SearchHistory(bool),
    /// Fn-key self-test logging on/off.
    KeyLog(bool),
    HostSelect(bool),
    HostShare(bool),
    HostRecord(bool),
    SafeMode(bool),
    Frosted(bool),
    WindowsCenter,
    ShellMode(bool),
    Quit,
}

/// One UI 9 list group: section title (13/600, secondary), then a 20 px rounded group.
fn card(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let p = pal();
    ui.label(bold(title, 13.0).color(p.muted));
    ui.add_space(4.0);
    egui::Frame::new().fill(p.item).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(16.0);
}

/// A 56 px list row: label (15) and hint (13, secondary) on the left, the control on the right.
/// The control is laid out first, so the text gets exactly the width that is left and wraps
/// there instead of running under the control (long hints at 125 % scaling).
fn row(ui: &mut Ui, label: &str, hint: Option<&str>, control: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(egui::vec2(w, 56.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_size(egui::vec2(w, 56.0));
        control(ui);
        ui.add_space(16.0);
        let rest = ui.available_width().max(80.0);
        ui.allocate_ui_with_layout(egui::vec2(rest, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(rest);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(RichText::new(label).size(15.0)).wrap());
            if let Some(h) = hint { ui.add(egui::Label::new(RichText::new(h).size(13.0).color(pal().muted)).wrap()); }
        });
    });
}

/// Secondary pill button (36 px) for rows.
fn pill_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(14.0)).corner_radius(255).min_size(egui::vec2(72.0, 36.0)))
}

pub struct Ctx {
    pub autostart: bool, pub translucent: bool, pub select_installed: bool, pub key_log: bool, pub picking: bool,
    pub hotkey: &'static str, pub listener: bool,
    pub shell_enabled: bool, pub shell_active: bool,
    pub trays_hidden: bool,
    pub host_select: bool,
    pub host_share: bool,
    pub host_record: bool,
    pub safe_mode: bool,
    pub frosted: bool,
    /// Another program registered Alt+Space as a hotkey.
    pub alt_space_conflict: bool,
    /// Spotify Web API: connected, and the status line.
    pub spotify: (bool, String),
    /// Licence note when Cosmos Share is built in (GPL-3.0).
    pub about: &'static str,
}

/// Simple by default (SUITE.md "Simplicity rule"): a short list of switches; everything else
/// sits behind one "More settings" entry.
pub fn draw(ui: &mut Ui, cfg: &mut Config, look: &mut SuiteLook, c: &Ctx, out: &mut Vec<Cmd>) {
    let p = pal();
    if !c.translucent { ui.painter().rect_filled(ui.max_rect(), 0.0, p.bar); }
    let more_id = egui::Id::unique("settings-more");
    let mut more = ui.ctx().data(|d| d.get_temp::<bool>(more_id).unwrap_or(false));
    egui::Frame::new().inner_margin(egui::Margin { left: 24, right: 24, top: 16, bottom: 8 }).show(ui, |ui| {
        ui.label(bold("Cosmos Taskbar", 28.0));
        ui.add_space(16.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, "Taskbar", |ui| {
                row(ui, "Position", None, |ui| { if segmented(ui, &mut cfg.align, &[(Align::Left, "Left"), (Align::Center, "Centre")]) { out.push(Cmd::Changed); } });
                row(ui, "Size", None, |ui| { if segmented(ui, &mut cfg.size, &[(56, "Large"), (48, "Medium"), (40, "Small")]) { out.push(Cmd::Changed); } });
                let mut a = c.autostart;
                row(ui, "Start with Windows", None, |ui| { if switch(ui, &mut a).changed() { out.push(Cmd::Autostart(a)); } });
            });
            card(ui, "Windows taskbar", |ui| {
                let (label, hint) = if c.trays_hidden { ("Hidden while Cosmos Taskbar runs", "Comes back when Cosmos Taskbar quits") } else { ("Shown", "Cosmos Taskbar can hide it while it runs") };
                row(ui, label, Some(hint), |ui| {
                    if c.trays_hidden { if pill_button(ui, "Show").clicked() { out.push(Cmd::WindowsTaskbar(false)); } }
                    else if pill_button(ui, "Hide").clicked() { out.push(Cmd::WindowsTaskbar(true)); }
                });
            });
            card(ui, "Look", |ui| {
                row(ui, "Background", Some("Shared by all Cosmos apps"), |ui| {
                    let opts: Vec<(Backdrop, &str)> = Backdrop::ALL.iter().rev().map(|b| (*b, b.name())).collect();
                    if segmented(ui, &mut look.backdrop, &opts) { out.push(Cmd::LookChanged); }
                });
            });
            let b = egui::Button::new(RichText::new(format!("{}  Restore Windows taskbar and quit", ic::POWER)).size(15.0).color(p.on_accent))
                .fill(p.accent).corner_radius(255).min_size(egui::vec2(0.0, 44.0));
            if ui.add(b).clicked() { out.push(Cmd::Quit); }
            ui.add_space(8.0);
            let label = if more { "Hide more settings" } else { "More settings" };
            if ui.add(egui::Button::new(RichText::new(label).color(p.accent_text)).frame(false).min_size(egui::vec2(0.0, 44.0))).clicked() { more = !more; }
            if more { more_settings(ui, cfg, look, c, out); }
        });
    });
    ui.ctx().data_mut(|d| d.insert_temp(more_id, more));
}

fn more_settings(ui: &mut Ui, cfg: &mut Config, look: &mut SuiteLook, c: &Ctx, out: &mut Vec<Cmd>) {
    let p = pal();
    card(ui, "Buttons", |ui| {
        row(ui, "Style", None, |ui| { if segmented(ui, &mut cfg.shape, &[(Shape::Floating, "Floating"), (Shape::Docked, "Edge to edge")]) { out.push(Cmd::Changed); } });
        row(ui, "Hide when not in use", Some("Off: the bar is always shown"), |ui| { if switch(ui, &mut cfg.autohide).changed() { out.push(Cmd::Changed); } });
        row(ui, "Colours", None, |ui| {
            let mut i = look.palette_index();
            let opts: Vec<(usize, &str)> = super::PALETTES.iter().enumerate().rev().map(|(i, p)| (i, p.name)).collect();
            if segmented(ui, &mut i, &opts) { look.palette = super::PALETTES[i].name.into(); out.push(Cmd::LookChanged); }
        });
        row(ui, "Search button", None, |ui| {
            if segmented(ui, &mut cfg.search_action, &[(SearchAction::WindowsSearch, "Windows"), (SearchAction::Launcher, "Cosmos")]) { out.push(Cmd::Changed); }
        });
        if c.select_installed {
            row(ui, "Show Cosmos Select button", Some("Right Ctrl and the Control Center open it too"), |ui| { if switch(ui, &mut cfg.show_select_button).changed() { out.push(Cmd::Changed); } });
        }
        row(ui, "Show touch keyboard button", Some("The Control Center has a Keyboard toggle too"), |ui| { if switch(ui, &mut cfg.show_keyboard_button).changed() { out.push(Cmd::Changed); } });
        row(ui, "Search box", Some("Type right in the bar, like Windows"), |ui| { if switch(ui, &mut cfg.search_box).changed() { out.push(Cmd::Changed); } });
        let alt_hint = if c.alt_space_conflict { "Another app (PowerToys Run?) also uses Alt+Space; Cosmos search comes first while this is on" } else { "Instead of the window menu (Alt+Space) while the bar runs" };
        row(ui, "Left Alt+Space opens search", Some(alt_hint), |ui| { if switch(ui, &mut cfg.alt_space).changed() { out.push(Cmd::Changed); } });
        row(ui, "Cosmos Alt+Tab", Some("Switch windows with live previews. Off: Windows' own Alt+Tab"), |ui| { if switch(ui, &mut cfg.alt_tab).changed() { out.push(Cmd::Changed); } });
        let mut h = cfg.search_history;
        row(ui, "Search history", Some("Shows what you opened from the search. Off also clears it"), |ui| { if switch(ui, &mut h).changed() { out.push(Cmd::SearchHistory(h)); } });
        row(ui, "^ button", None, |ui| {
            if segmented(ui, &mut cfg.tray_action, &[(TrayAction::QuickSettings, "Quick settings"), (TrayAction::Overflow, "Hidden icons")]) { out.push(Cmd::Changed); }
        });
        if c.select_installed {
            row(ui, "Print key opens Cosmos Select", Some("Instead of Windows' Snipping Tool, which stays on Win + Shift + S"), |ui| { if switch(ui, &mut cfg.print_select).changed() { out.push(Cmd::Changed); } });
            let hint = match (c.picking, cfg.select_key) {
                (true, _) if let Some(k) = crate::keys::refused() => format!("Windows received \"{k}\". That key can't be used, or it is part of a combination"),
                (true, _) => "Press the key now, or Esc. Keys for typing can't be used".to_string(),
                (_, Some(k)) => format!("{} opens it. The key doesn't do anything else any more", k.name()),
                _ => "For laptops where Print needs Fn: choose what the key sends without it".into(),
            };
            row(ui, "Another key for Cosmos Select", Some(&hint), |ui| {
                if pill_button(ui, if c.picking { "Cancel" } else { "Choose" }).clicked() { crate::keys::pick(!c.picking); out.push(Cmd::Changed); }
                if !c.picking && cfg.select_key.is_some() && pill_button(ui, "Remove").clicked() { cfg.select_key = None; out.push(Cmd::Changed); }
            });
            row(ui, "Right Ctrl opens Cosmos Select", None, |ui| { if switch(ui, &mut cfg.rctrl_select).changed() { out.push(Cmd::Changed); } });
        }
        row(ui, "Battery", Some("Like One UI 9: a pill with the number in it, or only the number"), |ui| {
            if segmented(ui, &mut cfg.battery_style, &[(BatteryStyle::Pill, "Icon"), (BatteryStyle::Number, "Number")]) { out.push(Cmd::Changed); }
        });
        if cfg.battery_style == BatteryStyle::Pill { row(ui, "Percentage in the battery icon", None, |ui| { if switch(ui, &mut cfg.show_battery_percent).changed() { out.push(Cmd::Changed); } }); }
        row(ui, "Use Cosmos Start menu", Some("Win key and the Start button. Off: Windows' own Start menu"), |ui| { if switch(ui, &mut cfg.galaxy_start).changed() { out.push(Cmd::Changed); } });
        row(ui, "Recommended in Start", Some("Recently opened apps and files"), |ui| { if switch(ui, &mut cfg.start_recommended).changed() { out.push(Cmd::Changed); } });
        row(ui, "Now Bar position", None, |ui| {
            if segmented(ui, &mut cfg.now_bar_pos, &[(NowBarPos::Status, "Next to the icons"), (NowBarPos::Left, "Left edge")]) { out.push(Cmd::Changed); }
        });
        row(ui, "Performance in the Now Bar", Some("Processor, memory and more, live. Measured only while you can see it"), |ui| { if switch(ui, &mut cfg.now_perf).changed() { out.push(Cmd::Changed); } });
        row(ui, "Taskbar on other screens", Some("Each other screen gets a simple bar with its own apps and the clock"), |ui| {
            if segmented(ui, &mut cfg.other_screens, &[(crate::config::OtherScreens::Simple, "Simple"), (crate::config::OtherScreens::Off, "Off")]) { out.push(Cmd::Changed); }
        });
        row(ui, "Show phone battery in the taskbar", Some("The Control Center's Cosmos Link card always shows it"), |ui| { if switch(ui, &mut cfg.show_phone_battery).changed() { out.push(Cmd::Changed); } });
    });
    card(ui, "Spotify", |ui| {
        ui.label(RichText::new("Adds Spotify's heart (Add to Liked Songs) to the Now Bar card. Create a free app at developer.spotify.com with the redirect URI below, then paste its Client ID here. See HOW TO USE.").size(13.0).color(p.muted));
        ui.add_space(6.0);
        ui.label(RichText::new(crate::spotify::REDIRECT_URI).size(13.0).monospace());
        ui.add_space(6.0);
        row(ui, "Spotify Client ID", None, |ui| {
            ui.add(egui::TextEdit::singleline(&mut cfg.spotify_client_id).desired_width(240.0).hint_text("32 letters and digits"));
        });
        let (connected, status) = &c.spotify;
        row(ui, if *connected { "Connected" } else { "Not connected" }, (!status.is_empty() && status != "Connected").then_some(status.as_str()), |ui| {
            if *connected { if pill_button(ui, "Disconnect").clicked() { out.push(Cmd::SpotifyDisconnect); } }
            else if pill_button(ui, "Connect Spotify").clicked() { out.push(Cmd::SpotifyConnect); }
        });
    });
    card(ui, "Notifications", |ui| {
        let hint = format!("Click the clock or press {}", c.hotkey);
        row(ui, "Cosmos notifications", Some(&hint), |ui| { if switch(ui, &mut cfg.notification_panel).changed() { out.push(Cmd::Changed); } });
        if c.listener {
            let mut on = cfg.disable_windows_center;
            row(ui, "Replace Windows' notifications", Some("Banners and list from every app show here. Undone when Cosmos Taskbar quits."), |ui| {
                if switch(ui, &mut on).changed() { cfg.disable_windows_center = on; out.push(Cmd::WindowsCenter); }
            });
        } else {
            ui.label(RichText::new("Windows doesn't let Cosmos Taskbar read its notifications: turn on Notification access in Windows Settings, Privacy & security.").size(13.0).color(p.muted));
        }
    });
    card(ui, "Control Center", |ui| {
        row(ui, "One panel for both", Some("Control Center and notifications together"), |ui| { if switch(ui, &mut cfg.combine_panels).changed() { out.push(Cmd::Changed); } });
        row(ui, "Ctrl+Alt+A opens it", None, |ui| { if switch(ui, &mut cfg.cc_hotkey).changed() { out.push(Cmd::Changed); } });
    });
    card(ui, "Built into the taskbar", |ui| {
        ui.label(RichText::new("Fewer apps running and less memory. Run separately if one misbehaves.").size(13.0).color(p.muted));
        let mut s = c.host_select;
        row(ui, "Cosmos Select", None, |ui| { if segmented(ui, &mut s, &[(false, "Run separately"), (true, "Built in")]) { out.push(Cmd::HostSelect(s)); } });
        let mut q = c.host_share;
        row(ui, "Quick Share", None, |ui| { if segmented(ui, &mut q, &[(false, "Run separately"), (true, "Built in")]) { out.push(Cmd::HostShare(q)); } });
        let mut r = c.host_record;
        row(ui, "Cosmos Record", Some("Recording itself always runs separately"), |ui| { if segmented(ui, &mut r, &[(false, "Run separately"), (true, "Built in")]) { out.push(Cmd::HostRecord(r)); } });
        let mut fr = c.frosted;
        row(ui, "Blur behind panels", Some("Live blur behind the bar and its panels, no grain. Solid with Transparency effects off or Battery saver on"), |ui| { if segmented(ui, &mut fr, &[(false, "Off"), (true, "On")]) { out.push(Cmd::Frosted(fr)); } });
        let mut sm = c.safe_mode;
        row(ui, "Safe mode", Some("Built-in apps, previews, search and Control Center radios off. After a restart"), |ui| { if segmented(ui, &mut sm, &[(false, "Off"), (true, "On")]) { out.push(Cmd::SafeMode(sm)); } });
    });
    card(ui, "Pinned apps", |ui| {
        let mut remove = None;
        for (i, pin) in cfg.pins.iter().enumerate() {
            row(ui, &pin.name, None, |ui| { if pill_button(ui, &format!("{}  Unpin", ic::UNPIN)).clicked() { remove = Some(i); } });
        }
        if let Some(i) = remove { out.push(Cmd::RemovePin(i)); }
        row(ui, "Import Windows taskbar pins", Some("Adds the apps pinned to the Windows taskbar that aren't here yet"), |ui| {
            if pill_button(ui, "Import").clicked() { out.push(Cmd::ImportPins); }
        });
    });
    card(ui, "Fn keys test", |ui| {
        let mut on = c.key_log;
        row(ui, "Show the keys Windows receives", Some("Press Fn combinations to check them"), |ui| { if switch(ui, &mut on).changed() { out.push(Cmd::KeyLog(on)); } });
        if c.key_log {
            let now = std::time::Instant::now();
            let entries = crate::keys::entries();
            if entries.is_empty() { ui.label(RichText::new("Waiting for a key…").color(p.muted)); }
            for e in entries.iter().take(24) {
                ui.label(RichText::new(format!("{:>5.1} s  {:<6} {}", now.duration_since(e.at).as_secs_f32(), e.source, e.what)).monospace().size(12.0));
            }
        }
    });
    card(ui, "About", |ui| {
        ui.label(RichText::new(format!("Cosmos Taskbar {}", crate::VERSION)).size(15.0));
        if !c.about.is_empty() { ui.add(egui::Label::new(RichText::new(c.about).size(13.0).color(p.muted)).wrap()); }
    });
    card(ui, "Experimental", |ui| {
        ui.label(RichText::new("Cosmos Shell instead of Explorer: uses less memory, but Windows' Start menu and flyouts go away. Details in HOW TO USE.").size(13.0).color(p.muted));
        for (when, galaxy) in [("Running now", c.shell_active), ("At your next sign-in", c.shell_enabled)] {
            ui.horizontal(|ui| {
                ui.label(RichText::new(when).size(14.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(if galaxy { "Cosmos Shell" } else { "Windows Explorer" }).size(14.0).color(if galaxy { p.accent_text } else { p.muted }));
                });
            });
        }
        if c.shell_enabled {
            if ui.button(format!("{}  Restore Explorer as shell", ic::RESTORE)).clicked() { out.push(Cmd::ShellMode(false)); }
        } else {
            let arm_id = egui::Id::unique("shell-arm");
            let armed = ui.ctx().data(|d| d.get_temp::<bool>(arm_id).unwrap_or(false));
            if !armed {
                if ui.button("Use Cosmos Shell from next sign-in…").clicked() { ui.ctx().data_mut(|d| d.insert_temp(arm_id, true)); }
            } else {
                ui.label(RichText::new("Sure? The \"Restore Windows shell\" shortcut on your desktop undoes it.").size(13.0));
                ui.horizontal(|ui| {
                    if ui.button("Yes, use Cosmos Shell").clicked() { out.push(Cmd::ShellMode(true)); ui.ctx().data_mut(|d| d.insert_temp(arm_id, false)); }
                    if ui.button("Cancel").clicked() { ui.ctx().data_mut(|d| d.insert_temp(arm_id, false)); }
                });
            }
        }
    });
}
