//! Questions in front of the window: unsaved files, names, links and the page.

use cosmos_notes_core::*;
use egui::{Key, RichText, Ui, vec2};

use super::*;
use super::toolbar::field;
use crate::app::{App, Ask};
use crate::editor::Step;

pub fn window(ctx: &egui::Context, app: &mut App) {
    let Some(mut ask) = app.ask.take() else { return };
    let mut keep = true;
    let r = egui::Modal::new(egui::Id::unique("ask")).frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(24).stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(20)))).show(ctx, |ui| {
        ui.set_width(if matches!(ask, Ask::Page) { 520.0 } else { 400.0 });
        ui.spacing_mut().item_spacing.y = 10.0;
        keep = body(ui, app, &mut ask);
    });
    if keep && !r.should_close() { if app.ask.is_none() { app.ask = Some(ask); } } else if app.ask.is_none() { app.canvas.focus = true; }
}

fn text(ui: &mut Ui, head: &str, t: &str) { ui.label(bold(head, 20.0)); ui.label(RichText::new(t).color(MUTED).size(14.0)); ui.add_space(8.0); }

/// Buttons on the right, the main one last. Returns which was pressed.
fn buttons(ui: &mut Ui, main: &str, other: &[&str]) -> Option<usize> {
    let mut out = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if accent_button(ui, main, true).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) { out = Some(0); }
        for (i, o) in other.iter().enumerate() { if command(ui, o).clicked() { out = Some(i + 1); } }
    });
    out
}

/// False: answered.
fn body(ui: &mut Ui, app: &mut App, ask: &mut Ask) -> bool {
    match ask {
        Ask::Close(key) => {
            let name = app.tabs.iter().find(|t| t.key == *key).map(|t| t.name()).unwrap_or_default();
            text(ui, "Save your changes?", &format!("“{name}” has changes that aren't saved."));
            match buttons(ui, "Save", &["Don't save", "Cancel"]) {
                Some(0) => { if app.save_key(*key) { app.close_key(*key); } false }
                Some(1) => { app.close_key(*key); false }
                Some(_) => false,
                None => true,
            }
        }
        Ask::Quit => {
            text(ui, "Save your changes?", "Some open documents have changes that aren't saved.");
            match buttons(ui, "Save all", &["Don't save", "Cancel"]) {
                Some(0) => { let mut ok = true; for i in 0..app.tabs.len() { if app.tabs[i].unsaved() { ok &= app.save(i); } } if ok { app.quit = true; } false }
                Some(1) => { app.quit = true; false }
                Some(_) => false,
                None => true,
            }
        }
        Ask::Lost(key) => {
            let Some(e) = app.tabs.iter().find(|t| t.key == *key) else { return false };
            let lost = e.losing().join(", ");
            if e.format != crate::editor::Format::Word {
                text(ui, "A text file can't hold all of it", &format!("It would lose: {lost}. As a note it keeps everything, and the text file stays as it was."));
                return match buttons(ui, "Keep as a note", &["Save text only", "Cancel"]) {
                    Some(0) => { app.keep_as_note(*key); false }
                    Some(1) => { app.allow_loss(*key); false }
                    Some(_) => false,
                    None => true,
                };
            }
            text(ui, "Some parts would get lost", &format!("Cosmos Notes doesn't know these parts of the Word file: {lost}. Saving over the file removes them. To keep the original as it is, save a copy instead."));
            match buttons(ui, "Save a copy", &["Save anyway", "Cancel"]) {
                Some(0) => { app.export("docx"); false }
                Some(1) => { app.allow_loss(*key); false }
                Some(_) => false,
                None => true,
            }
        }
        Ask::Delete(p) => {
            let name = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            text(ui, "Delete it?", &format!("“{name}” goes to the recycle bin{}.", if p.is_dir() { " with all notes in it" } else { "" }));
            match buttons(ui, "Delete", &["Cancel"]) { Some(0) => { let p = p.clone(); app.delete_file(&p); false } Some(_) => false, None => true }
        }
        Ask::Rename(p, name) => {
            text(ui, "Rename", "");
            field(ui, name, "Name", 400.0).request_focus();
            match buttons(ui, "Rename", &["Cancel"]) { Some(0) if !name.trim().is_empty() => { app.rename(&p.clone(), &name.clone()); false } Some(1) => false, _ => true }
        }
        Ask::Folder(name) => {
            text(ui, "New folder", "");
            field(ui, name, "Name", 400.0).request_focus();
            match buttons(ui, "Create", &["Cancel"]) {
                Some(0) if !name.trim().is_empty() => { let d = app.lib.target().join(crate::library::clean(name)); if let Err(e) = std::fs::create_dir_all(&d) { app.say(format!("Couldn't create it: {e}")); } app.lib.scan(); false }
                Some(1) => false,
                _ => true,
            }
        }
        Ask::Link(url) => {
            text(ui, "Link", "Ctrl+click on the link opens it.");
            field(ui, url, "https://", 400.0).request_focus();
            match buttons(ui, "Apply", &["Remove link", "Cancel"]) {
                Some(n @ (0 | 1)) => { let u = if n == 1 { String::new() } else { url.trim().to_string() }; if let Some(e) = app.ed() { set_link(e, &u); } false }
                Some(_) => false,
                None => true,
            }
        }
        Ask::Page => page(ui, app),
    }
}

/// On the selected text, the link or word at the caret, or with the address as its text.
fn set_link(e: &mut crate::editor::Editor, u: &str) {
    let off = |f: &mut Fmt| { f.link = None; f.underline = false; f.color = None; };
    if e.sel.empty() {
        let (a, b) = e.doc.word_at(e.sel.to);
        let p = &e.doc.paras[e.sel.to.para];
        // all of an existing link, not only the word
        let range = p.runs().find(|(r, f)| f.link.is_some() && r.start <= e.sel.to.off && e.sel.to.off <= r.end).map(|(r, _)| (Pos::new(e.sel.to.para, r.start), Pos::new(e.sel.to.para, r.end)));
        let (a, b) = range.unwrap_or((a, b));
        let blank = p.text.get(a.off..b.off).is_none_or(|t| t.trim().is_empty());
        if blank { if !u.is_empty() { let f = Fmt { link: Some(u.into()), underline: true, color: Some(text::LINK), ..e.typing_fmt() }; let at = e.sel.to; let end = e.edit(Step::Once, |d, _| d.insert(at, u, &f)); e.sel = Sel::at(end); e.typing = Some(Fmt::default()); } return; }
        e.edit(Step::Once, |d, _| d.format(a, b, |f| if u.is_empty() { off(f) } else { f.link = Some(u.into()); f.underline = true; f.color = Some(text::LINK); }));
        return;
    }
    let (a, b) = e.sel.range();
    e.edit(Step::Once, |d, _| d.format(a, b, |f| if u.is_empty() { off(f) } else { f.link = Some(u.into()); f.underline = true; f.color = Some(text::LINK); }));
}

fn page(ui: &mut Ui, app: &mut App) -> bool {
    text(ui, "Page", "For the whole document.");
    let Some(e) = app.ed() else { return false };
    let mut p = e.doc.page.clone();
    let row = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)| { ui.horizontal(|ui| { ui.allocate_ui_with_layout(vec2(96.0, 34.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.set_min_width(96.0); ui.label(RichText::new(name).color(MUTED)); }); ui.spacing_mut().item_spacing.x = 6.0; add(ui); }); };
    let wide = p.w > p.h;
    row(ui, "Size", &mut |ui| for (n, w, h) in SIZES { let on = (p.w.min(p.h) - w).abs() < 1.0 && (p.w.max(p.h) - h).abs() < 1.0; if chip(ui, n, on).clicked() { (p.w, p.h) = if wide { (h, w) } else { (w, h) }; } });
    row(ui, "Direction", &mut |ui| for (n, l) in [("Upright", false), ("Sideways", true)] { if chip(ui, n, (p.w > p.h) == l).clicked() && (p.w > p.h) != l { (p.w, p.h) = (p.h, p.w); } });
    row(ui, "Margins", &mut |ui| for (n, m) in [("Narrow", 36.0), ("Normal", 64.0), ("Wide", 90.0)] { if chip(ui, n, [p.left, p.right, p.top, p.bottom].iter().all(|x| (x - m).abs() < 1.0)).clicked() { (p.left, p.right, p.top, p.bottom) = (m, m, m, m); } });
    row(ui, "Paper", &mut |ui| for c in Paper::ALL { if chip(ui, c.name(), p.paper == c).clicked() { p.paper = c; } });
    row(ui, "Lines", &mut |ui| for t in Template::ALL { if chip(ui, t.name(), p.template == t).clicked() { p.template = t; } });
    row(ui, "Header", &mut |ui| { field(ui, &mut p.header, "Text at the top of each page", 380.0); });
    row(ui, "Footer", &mut |ui| { field(ui, &mut p.footer, "Text at the bottom of each page", 380.0); });
    row(ui, "", &mut |ui| { switch(ui, &mut p.numbers, "Page numbers"); });
    if p != e.doc.page { e.edit(Step::Setting(80), |d, _| d.page = p); }
    ui.add_space(8.0);
    let mut out = true;
    let mut default = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if accent_button(ui, "Done", true).clicked() { out = false; }
        if command(ui, "Use for new notes").on_hover_text("New notes start with this paper and these lines").clicked() { default = true; }
    });
    if default { let (a, b) = { let p = &app.ed().unwrap().doc.page; (p.paper, p.template) }; (app.set.paper, app.set.template) = (a, b); app.set.save(); app.say("New notes start with this paper."); }
    out
}
