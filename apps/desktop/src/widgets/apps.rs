//! Cosmos apps launcher (only the installed Cosmos apps) with a search pill that starts
//! Cosmos Select, and the Cosmos Mail unread widget.
//!
//! Mail: Cosmos Mail is expected to keep `%LOCALAPPDATA%\GalaxyStudio\Mail\unread.json`
//! (`{"unread": <n>}`) current; we watch that folder, so nothing polls. Without Cosmos Mail the
//! widget is not offered.

use std::path::PathBuf;

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

pub struct App { pub name: &'static str, pub stem: &'static str, pub exe: PathBuf }

/// Every app of the suite with a window (Taskbar/Desktop themselves are left out). Cosmos Studio's
/// exe is still called GalaxyVideo.
pub const SUITE: [(&str, &str); 15] = [
    ("Files", "GalaxyFiles"), ("Gallery", "GalaxyGallery"), ("Photo", "GalaxyPhoto"), ("Studio", "GalaxyVideo"),
    ("Motion", "GalaxyMotion"), ("Chat", "GalaxyChat"), ("Mail", "GalaxyMail"), ("Share", "GalaxyShare"),
    ("Select", "GalaxySelect"), ("Settings", "GalaxySettings"), ("Record", "GalaxyRecord"), ("Play", "GalaxyPlay"),
    ("Tasks", "GalaxyTasks"), ("Messenger", "GalaxyMessenger"), ("Display", "GalaxyDisplay"),
];

pub fn installed() -> Vec<App> {
    SUITE.iter().filter_map(|(n, s)| crate::util::sibling_exe(s).map(|exe| App { name: n, stem: s, exe })).collect()
}

pub fn icon_key(stem: &str) -> String { format!("app:{stem}") }

pub fn unread_path() -> PathBuf { crate::util::suite_dir().join("Mail").join("unread.json") }

pub fn read_unread() -> Option<u32> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(unread_path()).ok()?).ok()?;
    v["unread"].as_u64().map(|n| n as u32)
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let pill_h = if w.h >= 2 && d.apps.iter().any(|a| a.stem == "GalaxySelect") { 40.0 } else { 0.0 };
    if pill_h > 0.0 {
        let pill = Rect::from_min_size(r.left_top(), vec2(r.width(), pill_h));
        let resp = ui.interact(pill, ui.scope_id().with("search"), egui::Sense::click());
        ui.painter().rect_filled(pill, 20.0, if resp.hovered() { Color32::from_white_alpha(36) } else { Color32::from_white_alpha(20) });
        ui.painter().text(pill.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, ic::SEARCH, theme::font(15.0), p.text);
        ui.painter().text(pill.left_center() + vec2(42.0, 0.0), Align2::LEFT_CENTER, "Search your screen", theme::font(14.0), p.muted);
        if resp.clicked() { out.push(Action::Sibling("GalaxySelect", "--now".into())); }
        resp.on_hover_text("Cosmos Select: circle anything on screen to search it");
    }
    if d.apps.is_empty() {
        ui.painter().text(pos2(r.left(), r.top() + pill_h + 10.0), Align2::LEFT_TOP, "No Cosmos apps found next to Cosmos Desktop", theme::font(13.0), p.muted);
        return;
    }
    let area = Rect::from_min_max(pos2(r.left(), r.top() + pill_h + if pill_h > 0.0 { 10.0 } else { 0.0 }), r.max);
    let cell = 64.0f32;
    let cols = ((area.width() / cell).floor() as usize).max(1);
    // more apps than fit: the grid scrolls
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).id_salt(("apps", w.id)));
    egui::ScrollArea::vertical().id_salt(("apps-scroll", w.id)).auto_shrink([false, false]).show(&mut child, |ui| {
    let cw = area.width() / cols as f32;
    let (grid, _) = ui.allocate_exact_size(vec2(area.width(), d.apps.len().div_ceil(cols) as f32 * 70.0), egui::Sense::hover());
    for (i, a) in d.apps.iter().enumerate() {
        let rect = Rect::from_min_size(grid.min + vec2((i % cols) as f32 * cw, (i / cols) as f32 * 70.0), vec2(cw, 70.0));
        let resp = ui.interact(rect, ui.scope_id().with(("app", a.stem)), egui::Sense::click());
        let ic_rect = Rect::from_center_size(pos2(rect.center().x, rect.top() + 22.0), vec2(40.0, 40.0));
        if resp.hovered() { ui.painter().rect_filled(ic_rect.expand(4.0), 12.0, Color32::from_white_alpha(24)); }
        match d.icons.get(&icon_key(a.stem)) {
            Some(t) => { egui::Image::new((t.id, ic_rect.size())).paint_at(ui, ic_rect); }
            None => { ui.painter().rect_filled(ic_rect, 12.0, p.accent_bg); }
        }
        ui.painter().text(pos2(rect.center().x, rect.top() + 46.0), Align2::CENTER_TOP, a.name, theme::font(11.0), p.text);
        if resp.clicked() { out.push(Action::Sibling(a.stem, String::new())); }
    }
    });
}

pub fn draw_mail(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let resp = ui.interact(r, ui.scope_id().with("mail"), egui::Sense::click());
    painter.text(r.left_top(), Align2::LEFT_TOP, ic::MAIL, theme::font(22.0), p.accent_text);
    let (big, sub) = match d.mail_unread {
        Some(0) => ("0".to_string(), "All caught up"),
        Some(n) => (n.to_string(), if n == 1 { "unread email" } else { "unread emails" }),
        None => ("—".to_string(), "Open Cosmos Mail"),
    };
    let y = if w.h >= 2 { r.top() + 36.0 } else { r.top() };
    let x = if w.h >= 2 { r.left() } else { r.left() + 36.0 };
    painter.text(pos2(x, y), Align2::LEFT_TOP, big, theme::font_light(if w.h >= 2 { 44.0 } else { 26.0 }), p.text);
    painter.text(pos2(x, y + if w.h >= 2 { 52.0 } else { 30.0 }), Align2::LEFT_TOP, sub, theme::font(13.0), p.muted);
    if resp.clicked() { out.push(Action::Sibling("GalaxyMail", String::new())); }
}
