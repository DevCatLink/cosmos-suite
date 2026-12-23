//! Choosing what to record or screenshot: the screen freezes and dims; drag a rectangle (move it by
//! dragging inside, redraw by dragging outside), or switch to Window and tap a window, or take the
//! full screen. The frozen picture is also what a region/window screenshot saves.

use egui::{Align, Color32, Layout, Pos2, Rect, RichText, Stroke, vec2};

use super::{bold, ic, pal};
use crate::config::TargetMode;

pub const SCREEN_TEXTURE: u64 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Purpose { Record, Screenshot }

/// A window under the picker, monitor-relative physical pixels.
pub struct WinInfo { pub hwnd: isize, pub px: [i32; 4], pub title: String }

#[derive(Clone, Copy, Debug)]
pub enum Pick {
    /// Monitor-relative pixels: x, y, w, h.
    Region([i32; 4]),
    Window(isize, [i32; 4]),
    Screen,
}

pub enum Cmd { Done(Pick), Cancel }

pub struct Picker {
    pub purpose: Purpose,
    pub mode: TargetMode,
    /// Monitor size in pixels.
    pub px: (u32, u32),
    pub windows: Vec<WinInfo>,
    sel: Option<Rect>,
    drag: Option<(Pos2, Option<Rect>)>,
}

impl Picker {
    pub fn new(purpose: Purpose, mode: TargetMode, px: (u32, u32), windows: Vec<WinInfo>) -> Self {
        let mode = if mode == TargetMode::Screen { TargetMode::Region } else { mode };
        Picker { purpose, mode, px, windows, sel: None, drag: None }
    }

    fn to_px(&self, r: Rect, ppp: f32) -> [i32; 4] {
        let x0 = (r.min.x * ppp).round().clamp(0.0, self.px.0 as f32) as i32;
        let y0 = (r.min.y * ppp).round().clamp(0.0, self.px.1 as f32) as i32;
        let x1 = (r.max.x * ppp).round().clamp(0.0, self.px.0 as f32) as i32;
        let y1 = (r.max.y * ppp).round().clamp(0.0, self.px.1 as f32) as i32;
        // even sizes: the encoder needs them
        [x0, y0, ((x1 - x0) & !1).max(2), ((y1 - y0) & !1).max(2)]
    }

    fn window_at(&self, p: Pos2, ppp: f32) -> Option<&WinInfo> {
        let (x, y) = ((p.x * ppp) as i32, (p.y * ppp) as i32);
        self.windows.iter().find(|w| x >= w.px[0] && y >= w.px[1] && x < w.px[0] + w.px[2] && y < w.px[1] + w.px[3])
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<Cmd> {
        let p = pal();
        let mut out = Vec::new();
        let full = ui.max_rect();
        let ppp = ui.ctx().pixels_per_point();
        ui.painter().image(egui::TextureId::User(SCREEN_TEXTURE), full, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        let bg = ui.interact(full, ui.scope_id().with("bg"), egui::Sense::click_and_drag());
        let pointer = ui.input(|i| i.pointer.hover_pos());

        // what is highlighted: the selection, or the window under the pointer
        let mut hole: Option<Rect> = None;
        let mut title: Option<String> = None;
        match self.mode {
            TargetMode::Window => {
                if let Some(w) = pointer.and_then(|pt| self.window_at(pt, ppp)) {
                    title = Some(w.title.chars().take(60).collect()).filter(|t: &String| !t.is_empty());
                    hole = Some(Rect::from_min_size(Pos2::new(w.px[0] as f32, w.px[1] as f32) / ppp, vec2(w.px[2] as f32, w.px[3] as f32) / ppp).intersect(full));
                    if bg.clicked() { out.push(Cmd::Done(Pick::Window(w.hwnd, w.px))); }
                }
            }
            _ => {
                if bg.drag_started()
                    && let Some(pt) = bg.interact_pointer_pos() {
                        let inside = self.sel.filter(|s| s.contains(pt));
                        self.drag = Some((pt, inside));
                        if inside.is_none() { self.sel = None; }
                    }
                if let (Some((from, moving)), Some(pt)) = (self.drag, bg.interact_pointer_pos())
                    && bg.dragged() {
                        self.sel = Some(match moving {
                            Some(orig) => {
                                let d = pt - from;
                                let r = orig.translate(d);
                                // keep it on the screen
                                r.translate(vec2((full.min.x - r.min.x).max(0.0) - (r.max.x - full.max.x).max(0.0), (full.min.y - r.min.y).max(0.0) - (r.max.y - full.max.y).max(0.0)))
                            }
                            None => Rect::from_two_pos(from, pt).intersect(full),
                        });
                    }
                if bg.drag_stopped() {
                    self.drag = None;
                    if self.sel.is_some_and(|s| s.width() < 16.0 || s.height() < 16.0) { self.sel = None; }
                }
                hole = self.sel;
            }
        }

        // dim everything but the hole
        let dim = Color32::from_black_alpha(130);
        match hole {
            Some(h) => {
                for r in [
                    Rect::from_min_max(full.min, Pos2::new(full.max.x, h.min.y)),
                    Rect::from_min_max(Pos2::new(full.min.x, h.max.y), full.max),
                    Rect::from_min_max(Pos2::new(full.min.x, h.min.y), Pos2::new(h.min.x, h.max.y)),
                    Rect::from_min_max(Pos2::new(h.max.x, h.min.y), Pos2::new(full.max.x, h.max.y)),
                ] { ui.painter().rect_filled(r, 0.0, dim); }
                ui.painter().rect_stroke(h, 0.0, Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Outside);
                if self.mode != TargetMode::Window {
                    for c in [h.left_top(), h.right_top(), h.left_bottom(), h.right_bottom()] { ui.painter().circle_filled(c, 6.0, Color32::WHITE); }
                }
                let px = self.to_px(h, ppp);
                let label = match &title { Some(t) => format!("{t}  ·  {} × {}", px[2], px[3]), None => format!("{} × {}", px[2], px[3]) };
                let at = Pos2::new(h.min.x, (h.min.y - 26.0).max(full.min.y + 2.0));
                let g = ui.painter().layout_no_wrap(label, egui::FontId::proportional(13.0), Color32::WHITE);
                ui.painter().rect_filled(Rect::from_min_size(at, g.size() + vec2(16.0, 8.0)), 8.0, Color32::from_black_alpha(190));
                ui.painter().galley(at + vec2(8.0, 4.0), g, Color32::WHITE);
            }
            None => { ui.painter().rect_filled(full, 0.0, dim); }
        }

        // toolbar (top centre)
        let tb = Rect::from_center_size(Pos2::new(full.center().x, full.min.y + 56.0), vec2(560.0, 64.0));
        // the same frosted look as the toolbar (no blur: the frozen screen is right under it)
        super::surface(ui.painter(), tb, 32.0, false);
        ui.scope_builder(egui::UiBuilder::new().max_rect(tb.shrink2(vec2(18.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            let verb = if self.purpose == Purpose::Record { "Record" } else { "Screenshot" };
            ui.label(bold(verb, 16.0));
            let mut m = self.mode;
            if super::segmented(ui, &mut m, &[(TargetMode::Region, "Region"), (TargetMode::Window, "Window")]) { self.mode = m; self.sel = None; }
            if ui.add(egui::Button::new(format!("{}  Full screen", ic::FULLSCREEN)).fill(super::item_fill()).corner_radius(255).min_size(vec2(0.0, 36.0))).clicked() {
                out.push(Cmd::Done(Pick::Screen));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if super::round(ui, ic::CLOSE, false, "Cancel (Esc)").clicked() { out.push(Cmd::Cancel); }
            });
        });
        let hint = match (self.mode, self.sel.is_some()) {
            (TargetMode::Window, _) => "Tap a window",
            (_, false) => "Drag to select an area",
            (_, true) => "Drag inside to move, outside to redraw",
        };
        // the hint on a small pill so it stays readable over bright screens
        let g = ui.painter().layout_no_wrap(hint.to_string(), egui::FontId::proportional(14.0), Color32::WHITE);
        let hr = Rect::from_center_size(Pos2::new(tb.center().x, tb.max.y + 24.0), g.size() + vec2(24.0, 12.0));
        ui.painter().rect_filled(hr, 255.0, Color32::from_black_alpha(170));
        ui.painter().galley(hr.center() - g.size() / 2.0, g, Color32::WHITE);

        // confirm bar under the selection
        if let (Some(s), None) = (self.sel.filter(|_| self.mode != TargetMode::Window), self.drag) {
            let below = s.max.y + 64.0 < full.max.y;
            let y = if below { s.max.y + 34.0 } else { (s.min.y - 34.0).max(full.min.y + 120.0) };
            let bar = Rect::from_center_size(Pos2::new(s.center().x.clamp(full.min.x + 120.0, full.max.x - 120.0), y), vec2(220.0, 52.0));
            super::surface(ui.painter(), bar, 26.0, false);
            ui.scope_builder(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
                let (glyph, verb) = if self.purpose == Purpose::Record { ("\u{25CF}", "Record") } else { (ic::CAMERA, "Save") };
                let go = ui.add(egui::Button::new(RichText::new(format!("{glyph}  {verb}")).color(p.on_accent)).fill(p.accent).corner_radius(255).min_size(vec2(112.0, 36.0)));
                if go.clicked() { out.push(Cmd::Done(Pick::Region(self.to_px(s, ppp)))); }
                if ui.add(egui::Button::new("Cancel").fill(super::item_fill()).corner_radius(255).min_size(vec2(0.0, 36.0))).clicked() { out.push(Cmd::Cancel); }
            });
        }

        ui.input(|i| {
            if i.key_pressed(egui::Key::Escape) { out.push(Cmd::Cancel); }
            if i.key_pressed(egui::Key::Enter)
                && let Some(s) = self.sel { out.push(Cmd::Done(Pick::Region(self.to_px(s, ppp)))); }
        });
        out
    }
}
