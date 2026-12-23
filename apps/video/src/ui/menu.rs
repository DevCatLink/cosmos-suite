//! Our One UI–style context menu (SUITE.md "Context menus"): rounded 16 px card #121214 with a
//! 1 px #2A2A30 border and shadow, 40 px touch rows (icon + label + shortcut), accent hover pill,
//! red destructive items, 120 ms fade/slide-in, keyboard navigation (Up / Down / Enter, Esc closes).
//! Used on the timeline for keyframes, clips and markers (right-click or long-press).

use std::cell::Cell;

use egui::{Color32, Pos2, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::anim::Ease;
use crate::app::App;

/// Frosted-menu tint (SUITE.md: #0B0B0F at ~60 % over acrylic; egui can't blur, so it's near-opaque here).
const MENU_BG: Color32 = Color32::from_rgba_premultiplied(0x0B, 0x0B, 0x0F, 0xF2);

thread_local! {
    /// Keyboard navigation: (focused row, rows drawn this frame, Enter pressed this frame).
    static NAV: Cell<(Option<usize>, usize, bool)> = const { Cell::new((None, 0, false)) };
}

enum Icon { Glyph(&'static str), Ease(Ease) }

enum Do { Ease(Ease), Copy, Paste, Delete }

/// Whichever menu is open.
pub fn ui(ctx: &egui::Context, app: &mut App) {
    if app.key_menu.is_some() { keyframes(ctx, app); }
    else if app.clip_menu.is_some() { clips(ctx, app); }
    else if app.marker_menu.is_some() { marker(ctx, app); }
    else { NAV.with(|n| n.set((None, 0, false))); }
}

/// Up / Down / Enter for the rows drawn next. True: Esc was pressed.
fn navigate(ctx: &egui::Context) -> bool {
    let (down, up, enter, esc) = ctx.input_mut(|i| (
        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter), i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)));
    NAV.with(|n| {
        let (mut f, count, _) = n.get();
        if count > 0 {
            if down { f = Some(f.map(|x| (x + 1) % count).unwrap_or(0)); }
            if up { f = Some(f.map(|x| (x + count - 1) % count).unwrap_or(count - 1)); }
        }
        n.set((f, 0, enter && f.is_some()));
    });
    esc
}

/// The card with its fade-in. Returns true when there was a click outside.
fn card(ctx: &egui::Context, id: &str, pos: Pos2, opened: std::time::Instant, title: &str, rows: impl FnOnce(&mut Ui)) -> bool {
    let fade = (opened.elapsed().as_secs_f32() / 0.12).clamp(0.0, 1.0);
    if fade < 1.0 { ctx.request_repaint(); }
    let area = egui::Area::new(egui::Id::unique(id)).order(egui::Order::Foreground)
        .fixed_pos(pos + vec2(0.0, 6.0 * (1.0 - fade))).constrain_to(ctx.content_rect()).show(ctx, |ui| {
            ui.set_opacity(fade);
            egui::Frame::new().fill(MENU_BG).corner_radius(16).inner_margin(6).stroke(Stroke::new(1.0, Color32::from_white_alpha(20)))
                .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(160) })
                .show(ui, |ui| {
                    ui.set_width(250.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(4.0);
                    ui.horizontal(|ui| { ui.add_space(14.0); ui.label(egui::RichText::new(title).color(MUTED).size(11.5)); });
                    ui.add_space(4.0);
                    rows(ui);
                });
        });
    ctx.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer() && opened.elapsed().as_secs_f32() > 0.15
}

fn keyframes(ctx: &egui::Context, app: &mut App) {
    let Some(m) = &app.key_menu else { return };
    let (pos, opened, clip) = (m.pos, m.opened, m.clip);
    let sel = app.kf_sel_times(clip);
    if sel.is_empty() || app.proj.clip(clip).is_none() || navigate(ctx) { app.key_menu = None; return; }
    // the ease every selected keyframe shares (shown with a check mark)
    let c = app.proj.clip(clip).unwrap();
    let mut eases = c.anim_chans().into_iter().flat_map(|ch| c.keys(ch).iter().filter(|k| sel.contains(&k.t)).map(|k| k.ease).collect::<Vec<_>>());
    let first = eases.next();
    let common = first.filter(|e| eases.all(|x| x == *e));
    let n = sel.len();
    let can_paste = !app.kf_clipboard.is_empty();

    let mut todo = None;
    let title = if n == 1 { "1 keyframe".to_string() } else { format!("{n} keyframes") };
    let outside = card(ctx, "keyframe-menu", pos, opened, &title, |ui| {
        for (e, hint) in [(Ease::In, "slows into it"), (Ease::Out, "slow start from it"), (Ease::InOut, "both"), (Ease::Linear, "steady"), (Ease::Hold, "jumps")] {
            if row(ui, Icon::Ease(e), e.name(), hint, TEXT, common == Some(e), true) { todo = Some(Do::Ease(e)); }
        }
        sep(ui);
        if row(ui, Icon::Glyph("\u{E8C8}"), "Copy keyframes", "", TEXT, false, true) { todo = Some(Do::Copy); }
        if row(ui, Icon::Glyph("\u{E77F}"), "Paste at playhead", "", TEXT, false, can_paste) { todo = Some(Do::Paste); }
        sep(ui);
        if row(ui, Icon::Glyph(ic::DELETE), if n == 1 { "Delete keyframe" } else { "Delete keyframes" }, "Del", DANGER, false, true) { todo = Some(Do::Delete); }
    });
    if let Some(d) = todo {
        app.key_menu = None;
        match d {
            Do::Ease(e) => app.kf_set_ease(e),
            Do::Copy => app.kf_copy(),
            Do::Paste => app.kf_paste(),
            Do::Delete => app.kf_delete_selected(),
        }
        app.frame_dirty = true;
    } else if outside {
        app.key_menu = None;
    }
}

/// Clips, or the empty timeline (then only pasting and markers make sense).
fn clips(ctx: &egui::Context, app: &mut App) {
    let Some((pos, opened)) = app.clip_menu else { return };
    if navigate(ctx) { app.clip_menu = None; return; }
    let n = app.sel.len();
    let (any, held) = (n > 0, !app.clipboard.is_empty());
    let on = app.sel.iter().any(|i| app.proj.clip(*i).is_some_and(|c| c.enabled));
    let title = match n { 0 => "Timeline".to_string(), 1 => "1 clip".into(), _ => format!("{n} clips") };
    let key = |id: &str| app.keymap.map.get(id).and_then(|v| v.first()).map(|b| b.label()).unwrap_or_default();
    let mut todo = None;
    let outside = card(ctx, "clip-menu", pos, opened, &title, |ui| {
        for (glyph, label, id, ok) in [("\u{E8C6}", "Cut", "cut", any), ("\u{E8C8}", "Copy", "copy", any), ("\u{E77F}", "Paste at playhead", "paste", held),
            (ic::FX, "Paste attributes\u{2026}", "paste_attributes", any && held)] {
            if row(ui, Icon::Glyph(glyph), label, &key(id), TEXT, false, ok) { todo = Some(id); }
        }
        sep(ui);
        if row(ui, Icon::Glyph(ic::CUT), "Split at playhead", &key("split"), TEXT, false, any) { todo = Some("split"); }
        if row(ui, Icon::Glyph(ic::POWER), if on { "Disable" } else { "Enable" }, &key("enable"), TEXT, false, any) { todo = Some("enable"); }
        if row(ui, Icon::Glyph(MARKER), "Marker at playhead", &key("marker"), TEXT, false, true) { todo = Some("marker"); }
        sep(ui);
        if row(ui, Icon::Glyph(ic::DELETE), "Delete", &key("delete"), DANGER, false, any) { todo = Some("delete"); }
    });
    if let Some(id) = todo {
        app.clip_menu = None;
        // the menu is about clips, also with keyframes selected or copied
        if !matches!(id, "split" | "marker") { app.kf_sel.clear(); }
        if id == "paste" { app.clips_last = true; }
        app.skim = None;
        super::shortcuts::run(id, app);
        app.frame_dirty = true;
    } else if outside {
        app.clip_menu = None;
    }
}

/// Flag (Segoe Fluent Icons).
pub const MARKER: &str = "\u{E7C1}";

/// A marker's name, colour, move and removal.
fn marker(ctx: &egui::Context, app: &mut App) {
    let Some(m) = &app.marker_menu else { return };
    let (pos, opened, t, changed) = (m.pos, m.opened, m.t, m.changed);
    let Some(i) = app.proj.marker_at(t) else { app.marker_menu = None; return };
    // Enter in the name field finishes, as Esc does
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter)) && NAV.with(|n| n.get().0.is_none());
    if navigate(ctx) || enter { app.marker_menu = None; return; }
    let before = app.proj.markers[i].clone();
    let mut now = before.clone();
    let there = app.proj.snap_frame(app.playhead);
    let can_move = app.proj.marker_at(there).is_none();
    let (mut delete, mut done) = (false, false);
    let outside = card(ctx, "marker-menu", pos, opened, &format!("Marker  ·  {}", crate::app::timecode(t, app.proj.fps)), |ui| {
        let r = egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui|
            ui.add(egui::TextEdit::singleline(&mut now.name).hint_text("Name").char_limit(80).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(12, 8)))).inner;
        // once: the field may lose the focus later
        let first = egui::Id::NULL.with("marker-focus");
        if ui.data(|d| d.get_temp(first)) != Some(opened) { r.request_focus(); ui.data_mut(|d| d.insert_temp(first, opened)); }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(5.0);
            for (k, (name, c)) in crate::model::MARKER_COLORS.iter().enumerate() {
                let (rect, r) = ui.allocate_exact_size(vec2(30.0, 36.0), Sense::click());
                let on = now.color as usize == k;
                ui.painter().circle_filled(rect.center(), if on || r.hovered() { 10.0 } else { 8.5 }, Color32::from_rgb(c[0], c[1], c[2]));
                if on { ui.painter().circle_stroke(rect.center(), 13.0, Stroke::new(1.5, TEXT)); }
                if r.on_hover_text(*name).clicked() { now.color = k as u8; }
            }
        });
        sep(ui);
        if row(ui, Icon::Glyph("\u{E8AB}"), "Move to playhead", "", TEXT, false, can_move) { now.t = there; done = true; }
        if row(ui, Icon::Glyph(ic::DELETE), "Delete marker", "", DANGER, false, true) { delete = true; }
    });
    if (now != before || delete) && !changed { app.snapshot(); if let Some(m) = &mut app.marker_menu { m.changed = true; } }
    if delete { app.proj.markers.remove(i); app.marker_menu = None; return; }
    app.last_marker_color = now.color;
    app.proj.markers[i] = now;
    if done { app.proj.sort_markers(); }
    if done || outside { app.marker_menu = None; }
}

/// One 40 px row; returns true when activated (click or Enter on the keyboard-focused row).
fn row(ui: &mut Ui, icon: Icon, label: &str, hint: &str, color: Color32, checked: bool, enabled: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), if enabled { Sense::click() } else { Sense::hover() });
    let (focused, enter) = NAV.with(|n| { let (f, c, e) = n.get(); n.set((f, c + 1, e)); (f == Some(c), e) });
    let hot = enabled && (resp.hovered() || focused);
    let danger = color == DANGER;
    if hot { ui.painter().rect_filled(rect, 20.0, if danger { DANGER.gamma_multiply(0.18) } else { accent_bg() }); }
    let fg = if !enabled { DISABLED } else if danger { DANGER } else if hot { accent_text() } else { color };
    let ic_col = if !enabled { fg } else if danger { DANGER } else { accent_text() };
    let ic_c = rect.left_center() + vec2(22.0, 0.0);
    match icon {
        Icon::Glyph(g) => { ui.painter().text(ic_c, egui::Align2::CENTER_CENTER, g, egui::FontId::proportional(15.0), ic_col); }
        Icon::Ease(e) => ease_icon(ui.painter(), ic_c, e, ic_col),
    }
    ui.painter().text(rect.left_center() + vec2(44.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.5), fg);
    let right = if checked { ic::CHECK } else { hint };
    if !right.is_empty() {
        let (size, col) = if checked { (13.0, accent_text()) } else { (11.5, MUTED) };
        ui.painter().text(rect.right_center() - vec2(14.0, 0.0), egui::Align2::RIGHT_CENTER, right, egui::FontId::proportional(size), col);
    }
    enabled && (resp.clicked() || (focused && enter))
}

fn sep(ui: &mut Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range().shrink(10.0), r.center().y, Stroke::new(1.0, line()));
    ui.add_space(4.0);
}

/// A 16 px picture of the ease: the value curve from bottom-left to top-right.
pub fn ease_icon(p: &egui::Painter, c: Pos2, e: Ease, col: Color32) {
    let (x0, y0, s) = (c.x - 8.0, c.y + 7.0, 16.0);
    let pts: Vec<Pos2> = (0..=12).map(|i| {
        let u = i as f32 / 12.0;
        let v = match e {
            Ease::Hold => if u < 0.98 { 0.0 } else { 1.0 },
            Ease::Linear => u,
            Ease::In => crate::anim::ease_curve(0.0, 0.58, u),
            Ease::Out => crate::anim::ease_curve(0.42, 1.0, u),
            Ease::InOut => crate::anim::ease_curve(0.42, 0.58, u),
        };
        pos2(x0 + u * s, y0 - v * (s - 2.0))
    }).collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.6, col)));
}
