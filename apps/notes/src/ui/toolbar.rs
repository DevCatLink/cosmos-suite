//! The bars around the pages: file and view on top, below it what fits the tool in hand, the outline at
//! the side, and the status line.

use std::sync::Arc;

use cosmos_notes_core::*;
use egui::{Align2, Color32, FontId, Key, Rect, RichText, Sense, Ui, pos2, vec2};

use super::*;
use crate::app::{App, Ask, Tool};
use crate::editor::{Editor, Format, Step};
use super::icons as ic;

fn c32(c: Rgb) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }

pub fn panels(ui: &mut Ui, app: &mut App, g0: Color32) {
    let m = |l, r, t, b| egui::Margin { left: l, right: r, top: t, bottom: b };
    egui::Panel::top("tools").show_separator_line(false).exact_size(112.0).frame(egui::Frame::new().fill(g0).inner_margin(m(16, 16, 0, 8))).show(ui, |ui| {
        egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(m(12, 12, 6, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.horizontal(|ui| { ui.set_height(44.0); first(ui, app); });
            ui.horizontal(|ui| { ui.set_height(40.0); second(ui, app); });
        });
    });
    egui::Panel::bottom("status").show_separator_line(false).exact_size(36.0).frame(egui::Frame::new().fill(g0).inner_margin(m(24, 24, 2, 6))).show(ui, |ui| status(ui, app));
    if app.set.outline { egui::Panel::left("outline").show_separator_line(false).exact_size(260.0).frame(egui::Frame::new().fill(g0).inner_margin(m(16, 0, 0, 2))).show(ui, |ui| outline(ui, app)); }
    let list = app.mistakes();
    if app.tile() { egui::Panel::right("checks").show_separator_line(false).exact_size(316.0).frame(egui::Frame::new().fill(g0).inner_margin(m(0, 16, 0, 2))).show(ui, |ui| super::checks::tile(ui, app, &list)); }
    let left = if app.set.outline { 12 } else { 16 };
    egui::CentralPanel::default().frame(egui::Frame::new().fill(g0).inner_margin(m(left, if app.tile() { 12 } else { 16 }, 0, 2))).show(ui, |ui| {
        let r = ui.available_rect_before_wrap();
        super::canvas::ui(ui, app);
        if app.find.open { find(ui.ctx(), app, r); }
    });
}

// ------------------------------------------------------------------------------------------------------ first row

fn first(ui: &mut Ui, app: &mut App) {
    let (undo, redo) = app.ed().map_or((false, false), |e| (e.can_undo(), e.can_redo()));
    if ui.add_enabled_ui(undo, |ui| icon_button(ui, ic::UNDO, "Undo (Ctrl+Z)", false)).inner.clicked() { if let Some(e) = app.ed() { e.undo(false); } }
    if ui.add_enabled_ui(redo, |ui| icon_button(ui, ic::REDO, "Redo (Ctrl+Y)", false)).inner.clicked() { if let Some(e) = app.ed() { e.undo(true); } }
    ui.add_space(6.0);
    // the tools, as one group
    let (r, _) = ui.allocate_exact_size(vec2(6.0 * 40.0 + 8.0, 40.0), Sense::hover());
    ui.painter().rect_filled(r, 255.0, bg(3));
    let pen = match app.set.pen { Pen::Fountain => ic::PEN, Pen::Ball => ic::BALL, Pen::Pencil => ic::PENCIL, Pen::Brush => ic::BRUSH, Pen::Marker => ic::MARKER };
    for (i, (t, icon, tip)) in [(Tool::Text, ic::TEXT, "Type and select text"), (Tool::Pen, pen, "Draw and write by hand"), (Tool::Eraser, ic::ERASER, "Eraser"), (Tool::Lasso, ic::LASSO, "Select ink, pictures and text boxes"), (Tool::Box, ic::BOX, "Text box: drag where it should be"), (Tool::Hand, ic::HAND, "Move the page")].into_iter().enumerate() {
        let c = pos2(r.left() + 4.0 + 20.0 + i as f32 * 40.0, r.center().y);
        let b = Rect::from_center_size(c, vec2(36.0, 36.0));
        let resp = ui.interact(b, ui.scope_id().with(("tool", i)), Sense::click()).on_hover_text(tip);
        let on = app.tool == t;
        if on { ui.painter().circle_filled(c, 18.0, accent()); } else if resp.hovered() { ui.painter().circle_filled(c, 18.0, bg(4)); }
        ic::paint(ui.painter(), b.shrink(8.0), icon, if on { pal().on_accent } else { TEXT });
        if resp.clicked() { app.tool = t; if let Some(e) = app.ed() { e.picked.clear(); } app.canvas.focus = true; }
    }
    ui.add_space(6.0);
    if icon_button(ui, ic::IMAGE, "Insert a picture", false).clicked() { app.picture_dialog(); }
    let b = icon_button(ui, ic::TABLE, "Insert a table", false);
    egui::Popup::menu(&b).show(|ui| table_picker(ui, app));
    if icon_button(ui, ic::PAGE, "Add a page at the end", false).clicked() { if let Some(e) = app.ed() { e.add_page(); e.scroll[1] = f32::MAX; } }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let b = icon_button(ui, ic::EXPORT, "Save as and print", false);
        egui::Popup::menu(&b).show(|ui| {
            ui.set_min_width(250.0);
            let word = app.ed().is_some_and(|e| e.format != Format::Note);
            if word { if menu_item(ui, ic::NOTE, "Save", "Ctrl+S").clicked() && let Some(i) = app.tab { app.save(i); } ui.separator(); }
            if menu_item(ui, "", "Word document (.docx)…", "Ctrl+Shift+S").clicked() { app.export("docx"); }
            if menu_item(ui, "", "PDF…", "").clicked() { app.export("pdf"); }
            if menu_item(ui, "", "Pictures (.png)…", "").clicked() { app.export("png"); }
            if menu_item(ui, "", "Markdown (.md)…", "").clicked() { app.export("md"); }
            if menu_item(ui, "", "Plain text (.txt)…", "").clicked() { app.export("txt"); }
            if menu_item(ui, "", "Cosmos note…", "").clicked() { app.export(file::EXT); }
            ui.separator();
            if menu_item(ui, ic::PRINT, "Print…", "Ctrl+P").clicked() { app.print(); }
        });
        if icon_button(ui, ic::SHEET, "Page: size, paper, margins", false).clicked() { app.ask = Some(Ask::Page); }
        if icon_button(ui, ic::SEARCH, "Find and replace (Ctrl+F)", app.find.open).clicked() { app.find.open = !app.find.open; app.find.focus = app.find.open; }
        let list = app.mistakes();
        super::checks::button(ui, app, &list);
        if icon_button(ui, ic::OUTLINE, "Outline of the headings", app.set.outline).clicked() { app.set.outline = !app.set.outline; }
    });
}

fn table_picker(ui: &mut Ui, app: &mut App) {
    const N: (usize, usize) = (8, 7);
    const S: f32 = 24.0;
    let (r, resp) = ui.allocate_exact_size(vec2(N.0 as f32 * S, N.1 as f32 * S), Sense::click());
    let at = resp.hover_pos().map(|p| (((p.x - r.left()) / S) as usize, ((p.y - r.top()) / S) as usize));
    for y in 0..N.1 { for x in 0..N.0 {
        let q = Rect::from_min_size(r.min + vec2(x as f32, y as f32) * S, vec2(S, S)).shrink(2.0);
        let on = at.is_some_and(|a| x <= a.0 && y <= a.1);
        ui.painter().rect_filled(q, 5.0, if on { accent() } else { bg(4) });
    } }
    ui.vertical_centered(|ui| ui.label(RichText::new(at.map_or("Table".into(), |a| format!("{} × {}", a.0 + 1, a.1 + 1))).color(MUTED)));
    if resp.clicked() && let Some((x, y)) = at {
        app.tool = Tool::Text;
        let ok = app.ed().is_some_and(|e| { let p = e.sel.to; let q = e.edit(Step::Once, |d, _| d.insert_table(p, y as u16 + 1, x as u16 + 1)); if let Some(q) = q { e.go(q, false); } q.is_some() });
        if !ok { app.say("A table can't stand inside another table or a text box."); }
        app.canvas.focus = true;
    }
}

// ------------------------------------------------------------------------------------------------------ second row

fn second(ui: &mut Ui, app: &mut App) {
    match app.tool {
        Tool::Text | Tool::Box | Tool::Hand => format_row(ui, app),
        Tool::Pen => pens(ui, app),
        Tool::Eraser => {
            for (w, l) in [(false, "Exactly where I rub"), (true, "Whole lines")] { if chip(ui, l, app.set.whole == w).clicked() { app.set.whole = w; } }
            ui.add_space(12.0);
            ui.label(RichText::new("Size").color(MUTED));
            slider(ui, &mut app.set.eraser, 3.0..=60.0, 200.0);
            ui.add_space(12.0);
            if chip(ui, "Clear this page's ink", false).clicked() {
                let p = app.canvas.middle.0;
                if let Some(e) = app.ed() && e.doc.items.iter().any(|i| i.page == p && matches!(i.kind, Kind::Stroke(_))) { e.edit(Step::Once, |d, _| d.items.retain(|i| i.page != p || !matches!(i.kind, Kind::Stroke(_)))); }
            }
        }
        Tool::Lasso => { ui.label(RichText::new("Draw around ink, pictures or text boxes, or tap one. Then move it, pull a corner, or use the bar next to it.").color(MUTED).size(13.0)); }
    }
}

/// Colours of the pens and the text.
pub const INKS: [Rgb; 10] = [[0x12, 0x12, 0x14], [0x6B, 0x6B, 0x72], [0x1F, 0x5F, 0xBF], [0x1B, 0x9A, 0xC9], [0x17, 0x8A, 0x5A], [0x7A, 0xB8, 0x2E], [0xF0, 0x9A, 0x1A], [0xD8, 0x3A, 0x3A], [0xD9, 0x4F, 0x95], [0x7A, 0x4F, 0xD0]];
const MARKS: [Rgb; 6] = [[0xFF, 0xE8, 0x7A], [0xB9, 0xF0, 0x9E], [0x9F, 0xE3, 0xFF], [0xFF, 0xC2, 0xD6], [0xFF, 0xCF, 0x9A], [0xD9, 0xC8, 0xFF]];

fn dot(ui: &mut Ui, c: Rgb, on: bool, size: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size + 8.0, size + 8.0), Sense::click());
    ui.painter().circle_filled(r.center(), size / 2.0, c32(c));
    // black on black needs an edge
    ui.painter().circle_stroke(r.center(), size / 2.0, egui::Stroke::new(1.0, Color32::from_white_alpha(56)));
    if on { ui.painter().circle_stroke(r.center(), size / 2.0 + 3.0, egui::Stroke::new(2.0, accent())); } else if resp.hovered() { ui.painter().circle_stroke(r.center(), size / 2.0 + 3.0, egui::Stroke::new(1.5, Color32::from_white_alpha(90))); }
    resp
}

fn pens(ui: &mut Ui, app: &mut App) {
    for p in Pen::ALL {
        let icon = match p { Pen::Fountain => ic::PEN, Pen::Ball => ic::BALL, Pen::Pencil => ic::PENCIL, Pen::Brush => ic::BRUSH, Pen::Marker => ic::MARKER };
        let on = app.set.pen == p;
        let (r, resp) = ui.allocate_exact_size(vec2(44.0, 38.0), Sense::click());
        if on { ui.painter().rect_filled(r, 14.0, pal().accent_bg); } else if resp.hovered() { ui.painter().rect_filled(r, 14.0, bg(4)); }
        ic::paint(ui.painter(), Rect::from_center_size(r.center() - vec2(0.0, 3.0), vec2(20.0, 20.0)), icon, if on { accent_text() } else { TEXT });
        // its colour
        ui.painter().rect_filled(Rect::from_center_size(pos2(r.center().x, r.bottom() - 5.0), vec2(20.0, 3.5)), 2.0, c32(app.set.colors[p as usize]));
        if resp.on_hover_text(p.name()).clicked() { app.set.pen = p; }
    }
    ui.add_space(8.0);
    let i = app.set.pen as usize;
    let marker = app.set.pen == Pen::Marker;
    let list: &[Rgb] = if marker { &MARKS } else { &INKS };
    for c in list { if dot(ui, *c, app.set.colors[i] == *c, 20.0).clicked() { app.set.colors[i] = *c; } }
    if !list.contains(&app.set.colors[i]) { dot(ui, app.set.colors[i], true, 20.0); }
    let b = icon_sized(ui, ic::PLUS, "Another colour", false, 30.0, 16.0);
    egui::Popup::menu(&b).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| any_color(ui, &mut app.set.colors[i]));
    ui.add_space(10.0);
    let r = if marker { 6.0..=30.0 } else if app.set.pen == Pen::Brush { 1.5..=20.0 } else { 0.5..=8.0 };
    let (a, b) = (*r.start(), *r.end());
    // finer steps for thin lines
    let mut v = ((app.set.widths[i] - a) / (b - a)).clamp(0.0, 1.0).sqrt();
    if slider(ui, &mut v, 0.0..=1.0, 130.0).on_hover_text("Line width").changed() { app.set.widths[i] = a + v * v * (b - a); }
    // how thick it is
    let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    ui.painter().circle_filled(r.center(), (app.set.widths[i] * crate::editor::FULL / 2.0).clamp(1.0, 16.0), if app.set.colors[i].iter().all(|v| *v < 0x40) { TEXT } else { c32(app.set.colors[i]) });
    ui.add_space(6.0);
    if icon_button(ui, ic::SPARK, "Clean shapes: hold still at the end of a line", app.set.shapes).clicked() { app.set.shapes = !app.set.shapes; }
    if icon_button(ui, ic::FINGER, "Draw with one finger (two fingers move the page)", app.set.finger).clicked() { app.set.finger = !app.set.finger; }
}

fn any_color(ui: &mut Ui, c: &mut Rgb) -> bool {
    let mut x = c32(*c);
    ui.spacing_mut().slider_width = 200.0;
    let ch = egui::color_picker::color_picker_color32(ui, &mut x, egui::color_picker::Alpha::Opaque);
    if ch { *c = [x.r(), x.g(), x.b()]; }
    ch
}

// ------------------------------------------------------------------------------------------------------ text formats

pub fn set_style(e: &mut Editor, s: Style) {
    // the look of the characters gives way to the style; what stands out in a line stays
    e.format_paras(1, |p| {
        p.style = s;
        let whole = p.spans.len() == 1;
        for x in &mut p.spans { x.fmt.size = None; x.fmt.font = None; if whole { x.fmt.bold = None; x.fmt.italic = None; x.fmt.color = None; } }
        p.base = Fmt::default();
        (p.before, p.after, p.line) = (None, if matches!(p.place, Place::Cell { .. }) { p.after } else { None }, None);
    });
    e.typing = None;
}

fn toggle_list(e: &mut Editor, k: ListKind) {
    let (a, b) = e.sel.range();
    let on = e.doc.paras[a.para..=b.para].iter().all(|p| p.list.is_some_and(|l| l.kind == k));
    e.format_paras(2, |p| p.list = if on { None } else { Some(List { kind: k, level: p.list.map_or(0, |l| l.level), ..Default::default() }) });
}

pub fn indent(e: &mut Editor, more: bool) {
    e.format_paras(3, |p| match &mut p.list {
        Some(l) => { if more { l.level = (l.level + 1).min(8); } else if l.level > 0 { l.level -= 1; } else { p.list = None; } }
        None => p.indent = (p.indent + if more { 24.0 } else { -24.0 }).clamp(0.0, 240.0),
    });
}

fn bold_on(e: &Editor) -> bool { e.all(|f, s| f.bold.unwrap_or(s.bold)) }
fn italic_on(e: &Editor) -> bool { e.all(|f, s| f.italic.unwrap_or(s.italic)) }

fn size_of_text(e: &Editor) -> f32 { let f = e.typing_fmt(); f.size.unwrap_or(e.doc.style(e.para().style).size) }
fn step_size(e: &mut Editor, up: bool) {
    const S: [f32; 18] = [6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 40.0, 48.0, 60.0, 72.0];
    let s = size_of_text(e);
    let n = if up { S.iter().copied().find(|x| *x > s + 0.01) } else { S.iter().rev().copied().find(|x| *x < s - 0.01) };
    if let Some(n) = n { e.format(4, |f| f.size = Some(n)); }
}

/// Ctrl and a key, as in Word.
pub fn shortcut(e: &mut Editor, k: Key, shift: bool) -> bool {
    match (k, shift) {
        (Key::B, false) => { let on = bold_on(e); e.format(10, |f| f.bold = Some(!on)); }
        (Key::I, false) => { let on = italic_on(e); e.format(11, |f| f.italic = Some(!on)); }
        (Key::U, false) => { let on = e.all(|f, _| f.underline); e.format(12, |f| f.underline = !on); }
        (Key::X, true) => { let on = e.all(|f, _| f.strike); e.format(13, |f| f.strike = !on); }
        (Key::L, false) => e.format_paras(5, |p| p.align = Align::Left),
        (Key::E, false) => e.format_paras(5, |p| p.align = Align::Center),
        (Key::R, false) => e.format_paras(5, |p| p.align = Align::Right),
        (Key::J, false) => e.format_paras(5, |p| p.align = Align::Justify),
        (Key::L, true) => toggle_list(e, ListKind::Bullet),
        (Key::Num7, true) => toggle_list(e, ListKind::Number),
        (Key::Num9, true) => toggle_list(e, ListKind::Check),
        (Key::Period, true) => step_size(e, true),
        (Key::Comma, true) => step_size(e, false),
        (Key::Space, false) => e.format(14, |f| *f = Fmt { obj: f.obj, link: f.link.clone(), ..Default::default() }),
        _ => return false,
    }
    true
}

/// A flat dropdown that keeps the keyboard on the page.
fn drop(ui: &mut Ui, label: &str, w: f32, tip: &str, add: impl FnOnce(&mut Ui)) {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    ui.painter().rect_filled(r, 255.0, if resp.hovered() { bg(4) } else { bg(3) });
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), FontId::proportional(13.5), TEXT);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w - 38.0);
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, TEXT);
    ic::paint(ui.painter(), Rect::from_center_size(r.right_center() - vec2(15.0, 0.0), vec2(16.0, 16.0)), ic::DOWN, MUTED);
    let resp = resp.on_hover_text(tip);
    egui::Popup::menu(&resp).show(|ui| egui::ScrollArea::vertical().max_height(420.0).show(ui, add));
}

/// A letter as a button: B, I, U.
fn letter(ui: &mut Ui, t: RichText, tip: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    if on { ui.painter().circle_filled(r.center(), 17.0, pal().accent_bg); } else if resp.hovered() { ui.painter().circle_filled(r.center(), 17.0, bg(4)); }
    let c = if on { accent_text() } else { TEXT };
    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| ui.centered_and_justified(|ui| ui.add(egui::Label::new(t.color(c)).selectable(false).sense(Sense::hover()))));
    resp.on_hover_text(tip)
}

fn format_row(ui: &mut Ui, app: &mut App) {
    let Some(i) = app.tab else { return };
    let used = ui.max_rect().width();
    let e = &app.tabs[i];
    let (f, para) = (e.typing_fmt(), e.para().clone());
    let st = e.doc.style(para.style).into_owned();
    let mut act: Option<Box<dyn FnOnce(&mut App)>> = None;
    macro_rules! run { ($e:ident => $b:expr) => { act = Some(Box::new(move |app: &mut App| if let Some($e) = app.ed() { $b; })) } }
    drop(ui, para.style.name(), 118.0, "Style (Ctrl+Alt+1 to 3 for headings)", |ui| {
        ui.set_min_width(220.0);
        for s in Style::ALL {
            let d = app.tabs[i].doc.style(s).into_owned();
            let (r, resp) = ui.allocate_exact_size(vec2(220.0, (d.size * 1.1 + 16.0).clamp(32.0, 48.0)), Sense::click());
            if resp.hovered() { ui.painter().rect_filled(r, 10.0, bg(4)); }
            let fam = if s == Style::Code { egui::FontFamily::Monospace } else if d.bold { egui::FontFamily::Name("bold".into()) } else { egui::FontFamily::Proportional };
            ui.painter().text(r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, s.name(), FontId::new((d.size * 1.1).clamp(13.0, 24.0), fam), if s == para.style { accent_text() } else { TEXT });
            if resp.clicked() { run!(e => set_style(e, s)); }
        }
    });
    let font = f.font.clone().unwrap_or(st.font.clone());
    drop(ui, &font, if used > 1150.0 { 150.0 } else { 112.0 }, "Font", |ui| {
        ui.set_min_width(240.0);
        for n in &app.fonts { if menu_item(ui, if **n == *font { "3.5,12 9,18 20,6" } else { "" }, n, "").clicked() { let n: Arc<str> = n.as_str().into(); run!(e => e.format(15, |f| f.font = Some(n.clone()))); } }
    });
    let size = f.size.unwrap_or(st.size);
    drop(ui, &format!("{}", (size * 10.0).round() / 10.0), 66.0, "Size (Ctrl+Shift+. and ,)", |ui| {
        ui.set_min_width(80.0);
        for s in [8.0f32, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 40.0, 48.0, 60.0, 72.0] { if menu_item(ui, "", &format!("{s}"), "").clicked() { run!(e => e.format(16, |f| f.size = Some(s))); } }
    });
    let e = &app.tabs[i];
    let (b, it, u, s) = (bold_on(e), italic_on(e), e.all(|f, _| f.underline), e.all(|f, _| f.strike));
    if letter(ui, bold("B", 16.0), "Bold (Ctrl+B)", b).clicked() { run!(e => shortcut(e, Key::B, false)); }
    if letter(ui, RichText::new("I").italics().size(16.0), "Italic (Ctrl+I)", it).clicked() { run!(e => shortcut(e, Key::I, false)); }
    if letter(ui, RichText::new("U").underline().size(15.0), "Underline (Ctrl+U)", u).clicked() { run!(e => shortcut(e, Key::U, false)); }
    if letter(ui, RichText::new("S").strikethrough().size(15.0), "Strikethrough (Ctrl+Shift+X)", s).clicked() { run!(e => shortcut(e, Key::X, true)); }
    // text colour and marker: the button uses the last one, the arrow opens the choice
    for mark in [false, true] {
        let c = if mark { app.set.mark_color } else { app.set.text_color };
        let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
        if resp.hovered() { ui.painter().circle_filled(r.center(), 17.0, bg(4)); }
        if mark { ic::paint(ui.painter(), Rect::from_center_size(r.center() - vec2(0.0, 3.0), vec2(18.0, 18.0)), ic::MARKER, TEXT); } else { ui.painter().text(r.center() - vec2(0.0, 2.5), Align2::CENTER_CENTER, "A", FontId::new(15.0, egui::FontFamily::Name("bold".into())), TEXT); }
        ui.painter().rect_filled(Rect::from_center_size(pos2(r.center().x, r.bottom() - 7.0), vec2(17.0, 3.5)), 2.0, c32(c));
        let resp = resp.on_hover_text(if mark { "Highlight text" } else { "Text colour" });
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(180.0);
            let mut pick = None;
            ui.horizontal_wrapped(|ui| { ui.set_max_width(160.0); for c in if mark { &MARKS[..] } else { &INKS[1..] } { if dot(ui, *c, false, 22.0).clicked() { pick = Some(Some(*c)); } } });
            if menu_item(ui, "", if mark { "No highlight" } else { "Automatic" }, "").clicked() { pick = Some(None); }
            if let Some(c) = pick {
                if let Some(c) = c { if mark { app.set.mark_color = c; } else { app.set.text_color = c; } }
                run!(e => e.format(if mark { 17 } else { 18 }, |f| if mark { f.mark = c } else { f.color = c }));
                ui.close();
            }
        });
    }
    gap(ui);
    let list = para.list.map(|l| l.kind);
    for (k, icon, tip) in [(ListKind::Bullet, ic::BULLETS, "Bullets (Ctrl+Shift+L)"), (ListKind::Number, ic::NUMBERS, "Numbers (Ctrl+Shift+7)"), (ListKind::Check, ic::CHECKS, "Checklist (Ctrl+Shift+9)")] {
        if icon_sized(ui, icon, tip, list == Some(k), 34.0, 19.0).clicked() { run!(e => toggle_list(e, k)); }
    }
    let al = match para.align { Align::Left => ic::LEFT, Align::Center => ic::CENTER, Align::Right => ic::RIGHT, Align::Justify => ic::JUSTIFY };
    let b = icon_sized(ui, al, "Alignment", para.align != Align::Left, 34.0, 19.0);
    egui::Popup::menu(&b).show(|ui| for (a, icon, n, k) in [(Align::Left, ic::LEFT, "Left", "Ctrl+L"), (Align::Center, ic::CENTER, "Centred", "Ctrl+E"), (Align::Right, ic::RIGHT, "Right", "Ctrl+R"), (Align::Justify, ic::JUSTIFY, "Justified", "Ctrl+J")] {
        if menu_item(ui, icon, n, k).clicked() { run!(e => e.format_paras(5, |p| p.align = a)); }
    });
    let b = icon_sized(ui, ic::LINES, "Line spacing and indent", false, 34.0, 19.0);
    egui::Popup::menu(&b).show(|ui| {
        ui.set_min_width(210.0);
        let now = para.line.unwrap_or(st.line);
        for (v, n) in [(1.0f32, "Single"), (1.15, "1.15"), (1.5, "1.5 lines"), (2.0, "Double")] { if menu_item(ui, if (now - v).abs() < 0.03 { "3.5,12 9,18 20,6" } else { "" }, n, "").clicked() { run!(e => e.format_paras(6, |p| p.line = Some(v))); } }
        ui.separator();
        let after = para.after.unwrap_or(st.after);
        if menu_item(ui, "", if after > 0.0 { "No space below" } else { "Space below" }, "").clicked() { run!(e => e.format_paras(7, |p| p.after = Some(if after > 0.0 { 0.0 } else { 8.0 }))); }
        if menu_item(ui, ic::INDENT, "Indent more", "Tab").clicked() { run!(e => indent(e, true)); }
        if menu_item(ui, ic::OUTDENT, "Indent less", "Shift+Tab").clicked() { run!(e => indent(e, false)); }
    });
    if icon_sized(ui, ic::LINK, "Link (Ctrl+K)", f.link.is_some(), 34.0, 19.0).clicked() { app.ask = Some(Ask::Link(super::canvas::link_at(&app.tabs[i]).unwrap_or_default())); }
    if icon_sized(ui, ic::BOLD_CLEAR, "Remove formatting (Ctrl+Space)", false, 34.0, 19.0).clicked() { run!(e => shortcut(e, Key::Space, false)); }
    if app.tabs[i].in_table().is_some() {
        gap(ui);
        let b = icon_pill(ui, ic::TABLE, "Table", pal().accent_bg, accent_text());
        egui::Popup::menu(&b).show(|ui| table_menu(ui, app));
    }
    if let Some(a) = act { a(app); app.canvas.focus = true; }
}

fn gap(ui: &mut Ui) { let (r, _) = ui.allocate_exact_size(vec2(13.0, 34.0), Sense::hover()); ui.painter().line_segment([r.center() - vec2(0.0, 10.0), r.center() + vec2(0.0, 10.0)], egui::Stroke::new(1.0, line())); }

/// Rows, columns and look of the table the caret is in.
pub fn table_menu(ui: &mut Ui, app: &mut App) {
    let Some(e) = app.ed() else { return };
    let Some((t, r, c)) = e.in_table() else { return };
    ui.set_min_width(220.0);
    let mut to = None;
    let (rows, cols) = { let x = &e.doc.tables[&t]; (x.rows, x.cols.len() as u16) };
    for (n, k) in [("Row above", 0), ("Row below", 1), ("Column to the left", 2), ("Column to the right", 3)] {
        if menu_item(ui, "", n, "").clicked() {
            e.edit(Step::Once, |d, _| match k { 0 => d.table_rows(t, r, true), 1 => d.table_rows(t, r + 1, true), 2 => d.table_cols(t, c, true), _ => d.table_cols(t, c + 1, true) });
            to = Some(match k { 1 => (r + 1, c), 3 => (r, c + 1), _ => (r, c) });
        }
    }
    ui.separator();
    if menu_item(ui, "", "Delete row", "").clicked() { e.edit(Step::Once, |d, _| d.table_rows(t, r, false)); to = Some((r.min(rows.saturating_sub(2)), c)); }
    if menu_item(ui, "", "Delete column", "").clicked() { e.edit(Step::Once, |d, _| d.table_cols(t, c, false)); to = Some((r, c.min(cols.saturating_sub(2)))); }
    if menu_item(ui, ic::TRASH, "Delete table", "").clicked() { e.edit(Step::Once, |d, _| d.remove_table(t)); }
    ui.separator();
    let Some(x) = e.doc.tables.get(&t).cloned() else { return };
    for (n, on, head) in [("Header row", x.header, true), ("Borders", x.border, false)] {
        if menu_item(ui, if on { "3.5,12 9,18 20,6" } else { "" }, n, "").clicked() { e.edit(Step::Once, |d, _| if let Some(x) = d.tables.get_mut(&t) { let x = Arc::make_mut(x); if head { x.header = !on; } else { x.border = !on; } }); }
    }
    if let Some((r, c)) = to && let Some(p) = e.doc.cell_start(t, r, c) { e.sel = Sel::at(Pos::new(p, 0)); }
}

// ------------------------------------------------------------------------------------------------------ picked items

/// A small bar next to what is picked.
pub fn picked_bar(ctx: &egui::Context, app: &mut App, r: Rect, view: Rect) {
    let Some(e) = app.ed() else { return };
    let (mut ink, mut boxes) = (false, false);
    for i in &e.doc.items { if e.picked.contains(&i.id) { match i.kind { Kind::Stroke(_) => ink = true, Kind::Text { .. } => boxes = true, _ => {} } } }
    let w = 44.0 * 3.0 + if ink { 230.0 } else { 0.0 } + if boxes { 44.0 } else { 0.0 };
    let y = if r.top() - 62.0 > view.top() { r.top() - 62.0 } else { (r.bottom() + 14.0).min(view.bottom() - 60.0) };
    let x = (r.center().x - w / 2.0).clamp(view.left() + 8.0, (view.right() - w - 24.0).max(view.left() + 8.0));
    egui::Area::new(egui::Id::unique("picked")).fixed_pos(pos2(x, y)).order(egui::Order::Middle).show(ctx, |ui| {
        frosted().corner_radius(255).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if ink { for c in [INKS[0], INKS[2], INKS[4], INKS[6], INKS[7], INKS[9]] { if dot(ui, c, false, 20.0).clicked() { if let Some(e) = app.ed() { e.recolor(c); } } } gap(ui); }
            if boxes {
                let b = icon_sized(ui, ic::BRUSH, "Background", false, 38.0, 19.0);
                egui::Popup::menu(&b).show(|ui| {
                    let mut pick = None;
                    ui.horizontal(|ui| for c in MARKS { if dot(ui, c, false, 22.0).clicked() { pick = Some(Some(c)); } });
                    if menu_item(ui, "", "No background", "").clicked() { pick = Some(None); }
                    if let Some(c) = pick && let Some(e) = app.ed() { let ids = e.picked.clone(); e.edit(Step::Once, |d, _| for i in ids { if let Some(Item { kind: Kind::Text { fill, .. }, .. }) = d.item_mut(i) { *fill = c; } }); ui.close(); }
                });
            }
            if icon_sized(ui, ic::COPY, "Copy (Ctrl+C)", false, 38.0, 19.0).clicked() { app.copy(false); app.say("Copied."); }
            if icon_sized(ui, ic::PLUS, "Duplicate (Ctrl+D)", false, 38.0, 19.0).clicked() { if let Some(e) = app.ed() { e.duplicate(); } }
            if icon_sized(ui, ic::TRASH, "Delete (Del)", false, 38.0, 19.0).clicked() { if let Some(e) = app.ed() { e.delete_picked(); } }
        }));
    });
}

// ------------------------------------------------------------------------------------------------------ side and status

fn outline(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().fill(bg(2)).corner_radius(GROUP_R).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(ui.available_height());
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(4.0);
        ui.horizontal(|ui| { ui.add_space(8.0); title(ui, "Outline"); });
        ui.add_space(6.0);
        let Some(i) = app.tab else { return };
        let mut go = None;
        let e = &app.tabs[i];
        let here = e.doc.paras[..=e.sel.to.para.min(e.doc.paras.len() - 1)].iter().rposition(|p| p.style.outline().is_some() && !p.text.is_empty());
        let mut any = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (n, p) in e.doc.paras.iter().enumerate() {
                let Some(l) = p.style.outline().filter(|_| !p.text.trim().is_empty()) else { continue };
                any = true;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                if here == Some(n) { ui.painter().rect_filled(r, 255.0, pal().accent_bg); } else if resp.hovered() { ui.painter().rect_filled(r, 255.0, bg(3)); }
                let x = 10.0 + (l - 1) as f32 * 14.0;
                let c = if here == Some(n) { accent_text() } else if l == 1 { TEXT } else { MUTED };
                let mut job = egui::text::LayoutJob::simple_singleline(p.text.replace(['\u{2028}', OBJ], " "), FontId::proportional(13.5), c);
                job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - x - 10.0);
                let g = ui.painter().layout_job(job);
                ui.painter().galley(pos2(r.left() + x, r.center().y - g.size().y / 2.0), g, c);
                if resp.clicked() { go = Some(n); }
            }
            if !any { ui.horizontal(|ui| { ui.add_space(8.0); ui.label(RichText::new("Headings show up here. Type # and a space at the start of a line to make one.").color(MUTED).size(13.0)); }); }
        });
        if let Some(n) = go {
            let e = &mut app.tabs[i];
            e.go(Pos::new(n, 0), false);
            e.reveal = false;
            // the heading goes to the top of the window
            let (page, _, y, _) = e.layout.caret(e.sel.to);
            e.scroll[1] = e.tops()[page as usize] + y * e.k() - 24.0;
            app.tool = Tool::Text;
            app.canvas.focus = true;
        }
    });
}

fn status(ui: &mut Ui, app: &mut App) {
    let page = app.canvas.middle.0 + 1;
    let Some(i) = app.tab else { return };
    let (w, c) = app.tabs[i].words();
    let e = &app.tabs[i];
    let mut step = None;
    let t = |s: String| RichText::new(s).color(MUTED).size(12.5);
    // every part as tall as the buttons, or they don't stand on one line
    ui.spacing_mut().interact_size.y = 28.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        ui.label(t(format!("Page {page} of {}", e.layout.pages)));
        ui.label(t(format!("{w} {}", if w == 1 { "word" } else { "words" }))).on_hover_text(format!("{c} characters"));
        let s = match (e.format, e.unsaved()) {
            (Format::Note, true) => if e.path.is_none() && e.doc.is_empty() { "Empty note" } else { "Saving…" },
            (_, false) => if e.path.is_none() { "New" } else { "Saved" },
            (_, true) => "Not saved yet (Ctrl+S)",
        };
        ui.label(t(s.into()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_sized(ui, ic::PLUS, "Zoom in (Ctrl++)", false, 28.0, 15.0).clicked() { step = Some(1); }
            let l = ui.add(egui::Button::new(t(format!("{:.0} %", e.zoom * 100.0))).fill(Color32::TRANSPARENT).min_size(vec2(56.0, 28.0))).on_hover_text("Fit to the window (Ctrl+0)");
            if l.clicked() { step = Some(0); }
            if icon_sized(ui, "6,12 18,12", "Zoom out (Ctrl+-)", false, 28.0, 15.0).clicked() { step = Some(-1); }
        });
    });
    if let Some(d) = step { super::canvas::zoom_step(app, d); }
}

fn find(ctx: &egui::Context, app: &mut App, r: Rect) {
    egui::Area::new(egui::Id::unique("find")).fixed_pos(pos2(r.right() - 402.0, r.top() + 12.0)).order(egui::Order::Middle).show(ctx, |ui| {
        frosted().corner_radius(GROUP_R).inner_margin(14).show(ui, |ui| {
            ui.set_width(358.0);
            let mut done = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let f = field(ui, &mut app.find.what, "Find", 196.0);
                if std::mem::take(&mut app.find.focus) { f.request_focus(); }
                if f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { app.search(); app.jump(if ui.input(|i| i.modifiers.shift) { -1 } else { 1 }); f.request_focus(); }
                let n = app.find.hits.len();
                ui.allocate_ui(vec2(48.0, 30.0), |ui| ui.centered_and_justified(|ui| ui.label(RichText::new(if app.find.what.is_empty() { String::new() } else if n == 0 { "none".into() } else { format!("{}/{n}", app.find.at + 1) }).color(MUTED).size(12.5))));
                if icon_sized(ui, ic::UP, "Previous (Shift+F3)", false, 30.0, 18.0).clicked() { app.jump(-1); }
                if icon_sized(ui, ic::DOWN, "Next (F3)", false, 30.0, 18.0).clicked() { app.jump(1); }
                if icon_sized(ui, ic::CLOSE, "Close (Esc)", false, 30.0, 17.0).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) { done = true; }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                field(ui, &mut app.find.with, "Replace with", 196.0);
                if chip(ui, "Replace", false).clicked() { app.replace(false); }
                if chip(ui, "All", false).clicked() { app.replace(true); }
            });
            switch(ui, &mut app.find.case, "Capital letters matter");
            if done { app.find.open = false; app.canvas.focus = true; }
        });
    });
}

/// Rounded one-line text field.
pub fn field(ui: &mut Ui, v: &mut String, hint: &str, w: f32) -> egui::Response {
    ui.add(egui::TextEdit::singleline(v).align(egui::Align2::LEFT_CENTER).hint_text(RichText::new(hint).color(MUTED)).desired_width(w - 24.0).margin(egui::Margin::symmetric(12, 7)).background_color(bg(3)))
}
