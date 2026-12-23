//! Folder drawer, kept simple: Inbox (all accounts), Flagged, Outbox (only while something waits),
//! then per account its four everyday folders — Inbox, Drafts, Sent, Trash — and everything else
//! behind one "More folders" entry. Full labels always; status in plain words at the bottom.

use egui::{Color32, RichText, Sense, Ui, vec2};

use super::*;
use crate::app::{App, folder_label};
use crate::mail::store::Scope;

pub fn folder_icon(role: &str) -> &'static str {
    match role {
        "inbox" => ic::INBOX, "sent" => ic::SEND, "drafts" => ic::DRAFT, "trash" => ic::DELETE, "junk" => ic::SPAM,
        "archive" | "all" => ic::ARCHIVE, "starred" => ic::STAR, _ => ic::FOLDER,
    }
}

/// One drawer entry (48 px tall pill, full label). Returns true when clicked.
fn entry(ui: &mut Ui, icon: &str, label: &str, count: u32, on: bool, tint: Option<Color32>) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 48.0), Sense::click());
    let p = ui.painter();
    if on { p.rect_filled(r, PILL, pal().accent_bg); } else if resp.hovered() { p.rect_filled(r, PILL, bg(3)); }
    let col = if on { accent_text() } else { TEXT };
    paint_icon(p, r.left_center() + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, icon, 18.0, tint.unwrap_or(if on { accent_text() } else { MUTED }));
    let font = if on || count > 0 { egui::FontId::new(15.0, egui::FontFamily::Name("bold".into())) } else { egui::FontId::proportional(15.0) };
    // labels wrap instead of being cut off
    let g = p.layout(label.to_string(), font, col, w - 104.0);
    p.galley(r.left_center() + vec2(48.0, -g.size().y / 2.0), g, col);
    if count > 0 {
        p.text(r.right_center() - vec2(16.0, 0.0), egui::Align2::RIGHT_CENTER, if count > 999 { "999+".to_string() } else { count.to_string() }, egui::FontId::proportional(13.0), accent_text());
    }
    resp.clicked()
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 16.0, accent());
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::MAIL, egui::FontId::proportional(15.0), pal().on_accent);
        ui.add_space(4.0);
        ui.label(bold("Cosmos Mail", 17.0));
    });
    ui.add_space(16.0);

    let h = (ui.available_height() - 110.0).max(100.0);
    egui::ScrollArea::vertical().id_salt("nav").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
        let multi = app.s.accounts.len() > 1;
        if entry(ui, ic::INBOX, if multi { "All inboxes" } else { "Inbox" }, app.total_unread(), app.scope == Scope::Unified && !app.show_outbox, None) { app.set_scope(Scope::Unified); }
        if entry(ui, ic::FLAG, "Flagged", 0, app.scope == Scope::Flagged && !app.show_outbox, None) { app.set_scope(Scope::Flagged); }
        if app.outbox.0 > 0 && entry(ui, ic::OUTBOX, "Outbox", app.outbox.0 as u32, app.show_outbox, if app.outbox.1 > 0 { Some(DANGER) } else { None }) {
            app.show_outbox = true; app.open = None; app.drawer = false;
        }
        for acct in app.s.accounts.clone() {
            ui.add_space(16.0);
            let st = app.status.get(&acct.id).cloned();
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                let c = Color32::from_rgb(acct.color[0], acct.color[1], acct.color[2]);
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.5, c);
                ui.add(egui::Label::new(RichText::new(acct.label()).size(13.0).color(MUTED)).wrap());
                if let Some(s) = st.as_ref().filter(|s| s.error) { ui.label(RichText::new(ic::WARN).size(12.0).color(DANGER)).on_hover_text(&s.text); }
            });
            ui.add_space(4.0);
            let mut folders: Vec<_> = app.folders.iter().filter(|f| f.account == acct.id && !f.noselect).cloned().collect();
            let everyday = ["inbox", "drafts", "sent", "trash"];
            folders.sort_by_key(|f| (everyday.iter().position(|r| *r == f.role).unwrap_or(everyday.len()), f.path.to_lowercase()));
            let mut seen_roles = std::collections::HashSet::new();
            let (main, more): (Vec<_>, Vec<_>) = folders.into_iter().partition(|f| everyday.contains(&f.role.as_str()) && seen_roles.insert(f.role.clone()));
            for f in &main {
                let unread = if f.role == "inbox" { app.counts.get(&f.id).map(|c| c.0).unwrap_or(0) } else { 0 };
                if entry(ui, folder_icon(&f.role), &folder_label(f), unread, app.scope == Scope::Folder(f.id) && !app.show_outbox, None) { app.set_scope(Scope::Folder(f.id)); }
            }
            if more.is_empty() { continue; }
            let open = app.expanded_more.contains(&acct.id);
            if entry(ui, if open { ic::UP } else { ic::DOWN }, "More folders", 0, false, None) {
                if open { app.expanded_more.remove(&acct.id); } else { app.expanded_more.insert(acct.id.clone()); }
            }
            if open {
                for f in more {
                    let label = if f.role.is_empty() { format!("{}{}", "  ".repeat(f.depth()), f.leaf()) } else { folder_label(&f) };
                    let unread = match f.role.as_str() { "all" | "junk" | "trash" => 0, _ => app.counts.get(&f.id).map(|c| c.0).unwrap_or(0) };
                    if entry(ui, folder_icon(&f.role), &label, unread, app.scope == Scope::Folder(f.id) && !app.show_outbox, None) { app.set_scope(Scope::Folder(f.id)); }
                }
            }
        }
    });

    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        if entry(ui, ic::SETTINGS, "Settings", 0, app.settings.is_some(), None) {
            app.settings = if app.settings.is_some() { None } else { Some(settings::SettingsState::default()) };
            app.drawer = false;
        }
        if app.upd.chip(ui) { app.quit = true; }
        let problems = app.status.values().filter(|s| s.error).count();
        let text = if problems > 0 { format!("{}  Can't reach your mail — see Settings", ic::WARN) }
            else if app.status.values().any(|s| s.syncing) { format!("{}  Checking for mail…", ic::SYNC) }
            else if app.s.accounts.is_empty() { String::new() }
            else { format!("{}  Up to date", ic::CHECK) };
        if !text.is_empty() {
            ui.horizontal(|ui| { ui.add_space(16.0); ui.add(egui::Label::new(RichText::new(text).size(13.0).color(if problems > 0 { DANGER } else { MUTED })).wrap()); });
        }
    });
}
