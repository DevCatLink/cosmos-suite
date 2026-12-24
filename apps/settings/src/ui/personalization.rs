//! Personalization: dark/light mode (HKCU Themes\Personalize + the "ImmersiveColorSet" broadcast),
//! accent colour options, transparency, and the desktop wallpaper (IDesktopWallpaper) with the
//! Cosmos Gallery picker. Lock screen, themes, fonts and Start open Windows Settings.

use egui::{Color32, Ui};

use super::*;
use crate::actions::{Op, Plan};
use crate::reg::{self, Hive, Val};
use crate::sys::wallpaper;
use crate::undo::Change;

const PAGE: &str = "Personalization";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const DESKTOP: &str = r"Control Panel\Desktop";

/// A per-user DWORD switch: `on_value` is what "on" means (dark mode = 0 = not light).
fn reg_switch(ui: &mut Ui, app: &mut App, key: &str, name: &str, on_value: u32, default: u32, title: &str, sub: &str) {
    let cur = reg::dword(Hive::Hkcu, key, name).unwrap_or(default);
    let on = cur == on_value;
    let jkey = format!("reg:{name}:{}", key.rsplit('\\').next().unwrap_or(key));
    row(ui, title, sub, |ui| {
        if switch(ui, on) {
            let v = if on { if on_value == 0 { 1 } else { 0 } } else { on_value };
            app.change(Plan::reg(&jkey, PAGE, format!("{title}: {} → {}", onoff(on), onoff(!on)), &[(key, name, Val::Dword(v))]), "");
        }
        undo_chip(ui, app, &jkey);
    });
}

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Colours", |ui, app| {
        reg_switch(ui, app, PERSONALIZE, "SystemUsesLightTheme", 0, 0, "Dark mode", "Taskbar, Start and Windows' own panels.");
        sep(ui);
        reg_switch(ui, app, PERSONALIZE, "AppsUseLightTheme", 0, 1, "Apps use dark mode", "Windows Settings, Explorer and apps that follow Windows. Cosmos apps are always dark.");
        sep(ui);
        let accent = reg::dword(Hive::Hkcu, DWM, "AccentColor");
        row(ui, "Accent colour", "Pick it in Windows Settings (the full colour picker isn't a documented setting).", |ui| {
            super::link(ui, "Choose", "ms-settings:colors");
            if let Some(c) = accent {
                // AccentColor is 0xAABBGGRR
                let col = Color32::from_rgb((c & 0xFF) as u8, (c >> 8 & 0xFF) as u8, (c >> 16 & 0xFF) as u8);
                let (r, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 13.0, col);
                ui.painter().circle_stroke(r.center(), 13.0, egui::Stroke::new(1.0, Color32::from_white_alpha(40)));
            }
        });
        sep(ui);
        reg_switch(ui, app, DESKTOP, "AutoColorization", 1, 0, "Accent colour from wallpaper", "Windows picks the accent from your wallpaper.");
        sep(ui);
        reg_switch(ui, app, PERSONALIZE, "ColorPrevalence", 1, 0, "Accent colour on Start and taskbar", "Works with dark mode on.");
        sep(ui);
        reg_switch(ui, app, DWM, "ColorPrevalence", 1, 0, "Accent colour on title bars", "Title bars and window borders of Windows' own apps.");
        sep(ui);
        let cur = app.perf.visual.iter().find(|v| v.0 == "transparency").map(|v| v.1);
        if let Some(cur) = cur {
            row(ui, "Transparency effects", "Mica and acrylic behind windows and the taskbar. Costs little.", |ui| {
                if switch(ui, cur != 0) {
                    let nv = if cur != 0 { 0 } else { 1 };
                    app.change(Plan { key: "visual:transparency".into(), page: PAGE, label: format!("Transparency effects: {} → {}", onoff(cur != 0), onoff(nv != 0)),
                        changes: vec![Change::Visual { id: "transparency".into(), prev: cur }], ops: vec![Op::Visual { id: "transparency".into(), value: nv }] }, "");
                }
                undo_chip(ui, app, "visual:transparency");
            });
        }
    });
    section(ui, app, "Wallpaper", |ui, app| {
        let Some((list, pos)) = app.wallpaper.clone() else { skeleton(ui, 2); return };
        let names: Vec<String> = list.iter().map(|(_, p)| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Solid colour or slideshow".into())).collect();
        let mut uniq = names.clone();
        uniq.dedup();
        let sub = if uniq.is_empty() { "–".to_string() } else if uniq.len() == 1 { uniq[0].clone() } else { names.iter().enumerate().map(|(i, n)| format!("Screen {}: {n}", i + 1)).collect::<Vec<_>>().join(" · ") };
        row(ui, "Picture", &sub, |ui| {
            undo_chip(ui, app, "wallpaper");
            if pill(ui, "Browse…", false).clicked() { app.pick("wallpaper", false, galaxy_picker::Filter::Photos); }
            if pill(ui, "From Cosmos Gallery", true).clicked() { app.picker = Some(galaxy_picker::Picker::open(galaxy_picker::Filter::Photos, false).styled(super::picker_look())); }
        });
        sep(ui);
        let cur = wallpaper::POSITIONS.iter().position(|p| p.0 == pos);
        row(ui, "Fit", "How the picture fills the screen.", |ui| {
            undo_chip(ui, app, "wallpaper:fit");
            let labels: Vec<&str> = wallpaper::POSITIONS.iter().map(|p| p.1).collect();
            if let Some(i) = segmented(ui, &labels, cur) {
                if Some(i) != cur {
                    let from = cur.map(|c| wallpaper::POSITIONS[c].1).unwrap_or("?");
                    app.change(Plan { key: "wallpaper:fit".into(), page: PAGE, label: format!("Wallpaper fit: {from} → {}", wallpaper::POSITIONS[i].1),
                        changes: vec![Change::WallpaperPos { prev: pos }], ops: vec![Op::WallpaperPos(wallpaper::POSITIONS[i].0)] }, "");
                }
            }
        });
        // Cosmos Desktop may draw its own wallpaper in front of this one
        let desk = crate::sys::appcfg::read("Desktop").map(|v| crate::sys::appcfg::get_str(&v, "wallpaper.mode", "Windows").to_string()).unwrap_or_default();
        if desk == "Gradient" || desk == "Video" {
            ui.horizontal(|ui| {
                ui.label(muted(format!("Cosmos Desktop shows its own {} wallpaper in front of this picture.", desk.to_lowercase())));
                if ui.link("Cosmos Desktop").clicked() { app.open(Page::Desktop); }
            });
        }
    });
    section(ui, app, "More", |ui, _app| {
        let links = [("Lock screen", "Picture, Spotlight and what shows on the lock screen.", "ms-settings:lockscreen"),
            ("Themes", "Saved themes, sounds and mouse pointers.", "ms-settings:themes"),
            ("Fonts", "Installed fonts and adding new ones.", "ms-settings:fonts"),
            ("Start", "What Windows' Start menu shows.", "ms-settings:personalization-start")];
        for (i, (t, s, uri)) in links.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, t, s, |ui| super::link(ui, "Open in Windows Settings", uri));
        }
    });
}
