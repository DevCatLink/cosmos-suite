//! Search over every setting (pure/search.rs has the index and the German/English synonyms).
//! Tapping a result opens the page (and sub-page) and outlines exactly that row, or the card.

use egui::{RichText, Ui};

use super::*;
use crate::pure::search::{self, INDEX};

fn page_name(id: &str) -> &'static str { Page::from_id(id).map(Page::name).unwrap_or("") }

pub fn page(ui: &mut Ui, app: &mut App) {
    ui.add_space(PAD + 8.0);
    ui.label(bold("Search", 28.0));
    app.buds.look();
    let buds = app.buds.connected();
    // only pages this version has (the index may name pages of a newer build)
    let hits: Vec<&search::Entry> = search::search(INDEX, &app.search, page_name).into_iter().filter(|e| Page::from_id(e.page).is_some())
        // Samsung-only rows (Fn keys, Samsung's battery protection) aren't on a non-Samsung PC's pages
        .filter(|e| crate::sys::about::samsung_pc() || !matches!((e.page, e.section), ("device", "Fn keys") | ("battery", "Protect battery")))
        // nor are the battery cards on a PC without a battery
        .filter(|e| crate::sys::about::has_battery() || !matches!((e.page, e.section), ("battery", "Battery health" | "Right now" | "Protect battery" | "Energy saver")) && e.row != "Closing the lid")
        // nor the Galaxy Buds' card while none are connected
        .filter(|e| buds || e.section != crate::pure::buds::CARD).collect();
    let mut go = None;
    section(ui, app, "Results", |ui, _app| {
        if hits.is_empty() { ui.label(muted("No setting matches. Try other words, e.g. \"Helligkeit\", \"Akku\", \"Taskleiste\", \"Bluetooth\".")); }
        for (i, e) in hits.iter().enumerate() {
            if i > 0 { sep(ui); }
            let p = Page::from_id(e.page).unwrap();
            let what = if e.row.is_empty() { e.section.to_string() } else { e.row.to_string() };
            let wher = if e.row.is_empty() { p.name().to_string() } else { format!("{}  ›  {}", p.name(), e.section) };
            let r = ui.horizontal(|ui| {
                ui.set_min_height(52.0);
                ui.label(RichText::new(p.icon()).size(17.0).color(MUTED));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(what).size(15.0)).selectable(false));
                    ui.add(egui::Label::new(muted(wher)).selectable(false));
                });
            });
            let resp = ui.interact(r.response.rect, ui.scope_id().with(("hit", i)), egui::Sense::click());
            if resp.hovered() { ui.painter().rect_filled(r.response.rect.expand2(egui::vec2(10.0, 0.0)), egui::CornerRadius::same(12), egui::Color32::from_white_alpha(6)); }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { go = Some((p, e.sub, e.section, e.row)); }
        }
    });
    if let Some((p, sub, section, row)) = go {
        app.search.clear();
        app.open(p);
        app.sub = (!sub.is_empty()).then_some(sub);
        app.point_at(section, row);
    }
}
