//! Popup menu, confirm dialog and toast, drawn above the app.

use std::time::{Duration, Instant};

use egui::{pos2, vec2, Align2, Area, Color32, Context, CornerRadius, FontId, Id, Margin, Order, Pos2, Rect, RichText, Sense};

use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets::text1;
use crate::Output;

pub struct MenuItem { id: String, label: String, icon: Icon, danger: bool }

impl MenuItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>, icon: Icon) -> MenuItem {
        MenuItem { id: id.into(), label: label.into(), icon, danger: false }
    }
    /// Red: this deletes something.
    pub fn danger(mut self) -> MenuItem { self.danger = true; self }
}

struct Menu { tag: String, at: Pos2, items: Vec<MenuItem> }
struct Dialog { tag: String, title: String, text: String, ok: String, danger: bool }

#[derive(Default)]
pub(crate) struct Overlay {
    menu: Option<Menu>,
    dialog: Option<Dialog>,
    /// Answer given by the Back key, reported by the next `show`.
    dismissed: Option<String>,
    toast: Option<(String, Instant)>,
}

const ITEM: f32 = 52.0;

impl Overlay {
    pub fn open_menu(&mut self, tag: &str, at: Pos2, items: Vec<MenuItem>) {
        if !items.is_empty() { self.menu = Some(Menu { tag: tag.into(), at, items }); }
    }

    pub fn open_dialog(&mut self, tag: &str, title: &str, text: &str, ok: &str, danger: bool) {
        self.menu = None;
        self.dialog = Some(Dialog { tag: tag.into(), title: title.into(), text: text.into(), ok: ok.into(), danger });
    }

    pub fn toast(&mut self, s: &str) { self.toast = Some((s.to_string(), Instant::now())); }

    /// Closes what's open; true if there was something.
    pub fn back(&mut self) -> bool {
        if let Some(d) = self.dialog.take() { self.dismissed = Some(d.tag); return true; }
        self.menu.take().is_some()
    }

    pub fn show(&mut self, ctx: &Context, area: Rect) -> Output {
        let mut out = Output { menu: None, dialog: self.dismissed.take().map(|t| (t, false)) };
        if self.dialog.is_some() { self.show_dialog(ctx, area, &mut out); }
        else if self.menu.is_some() { self.show_menu(ctx, area, &mut out); }
        self.show_toast(ctx, area);
        out
    }

    fn show_menu(&mut self, ctx: &Context, area: Rect, out: &mut Output) {
        let Some(m) = &self.menu else { return };
        let mut close = dim(ctx, "kit_menu_dim", 60);
        let font = FontId::proportional(17.0);
        let text_w = m.items.iter().map(|i| ctx.fonts_mut(|f| f.layout_no_wrap(i.label.clone(), font.clone(), TEXT).size().x)).fold(0.0, f32::max);
        let area = area.shrink(8.0);
        let w = (text_w + 78.0).max(200.0).min(area.width());
        let full = m.items.len() as f32 * ITEM + 16.0;
        let h = full.min(area.height());
        // below the button if it fits, right edge inside the screen
        let x = m.at.x.min(area.right() - w).max(area.left());
        let y = m.at.y.min(area.bottom() - h).max(area.top());
        Area::new(Id::unique("kit_menu")).order(Order::Foreground).fixed_pos(pos2(x, y)).constrain(false).show(ctx, |ui| {
            let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
            ui.painter().rect_filled(r, CornerRadius::same(R_CARD), INNER);
            ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 8.0))), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical().id_salt("kit_menu_scroll").max_height(h - 16.0).show(ui, |ui| for it in &m.items {
                    let (r, resp) = ui.allocate_exact_size(vec2(w - 12.0, ITEM), Sense::click());
                    let p = ui.painter();
                    if resp.is_pointer_button_down_on() { p.rect_filled(r, CornerRadius::same(R_ITEM), HOVER); }
                    let col = if it.danger { DANGER } else { TEXT };
                    icons::paint(p, Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(22.0, 22.0)), it.icon, if it.danger { DANGER } else { ACCENT_TEXT });
                    text1(p, pos2(r.left() + 48.0, r.center().y - 11.0), &it.label, 17.0, col, r.width() - 54.0);
                    if resp.clicked() { out.menu = Some((m.tag.clone(), it.id.clone())); close = true; }
                });
            });
        });
        if close { self.menu = None; ctx.request_repaint(); }
    }

    fn show_dialog(&mut self, ctx: &Context, area: Rect, out: &mut Output) {
        let Some(d) = &self.dialog else { return };
        let mut answer = dim(ctx, "kit_dialog_dim", 150).then_some(false);
        let w = (area.width() - 32.0).min(420.0);
        Area::new(Id::unique("kit_dialog")).order(Order::Foreground).fixed_pos(area.center()).pivot(Align2::CENTER_CENTER).constrain(false).show(ctx, |ui| {
            egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(R_CARD)).inner_margin(Margin::same(22)).show(ui, |ui| {
                ui.set_width(w - 44.0);
                egui::ScrollArea::vertical().id_salt("kit_dialog_scroll").max_height((area.height() - 150.0).max(60.0)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&d.title).size(20.0).strong()).wrap());
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(RichText::new(&d.text).size(15.5).color(MUTED)).wrap());
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let bw = (ui.available_width() - 10.0) / 2.0;
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if button(ui, bw, "Cancel", INNER, TEXT) { answer = Some(false); }
                    let (bg, fg) = if d.danger { (Color32::from_rgb(0x4A, 0x1B, 0x1E), DANGER) } else { (ACCENT, Color32::WHITE) };
                    if button(ui, bw, &d.ok, bg, fg) { answer = Some(true); }
                });
            });
        });
        if let (Some(ok), Some(d)) = (answer, answer.and_then(|_| self.dialog.take())) {
            out.dialog = Some((d.tag, ok));
            ctx.request_repaint();
        }
    }

    fn show_toast(&mut self, ctx: &Context, area: Rect) {
        let Some((msg, at)) = &self.toast else { return };
        let left = Duration::from_secs(3).saturating_sub(at.elapsed());
        if left.is_zero() { self.toast = None; return; }
        ctx.request_repaint_after(left);
        Area::new(Id::unique("kit_toast")).order(Order::Tooltip).interactable(false).constrain(false)
            .fixed_pos(pos2(area.center().x, area.bottom() - 84.0)).pivot(Align2::CENTER_BOTTOM).show(ctx, |ui| {
                egui::Frame::new().fill(HOVER).corner_radius(CornerRadius::same(22)).inner_margin(Margin::symmetric(20, 12)).show(ui, |ui| {
                    ui.set_max_width((area.width() - 80.0).min(480.0));
                    ui.add(egui::Label::new(RichText::new(msg).size(15.0)).wrap());
                });
            });
    }
}

/// Darkens the app and catches taps; true when tapped.
fn dim(ctx: &Context, id: &str, alpha: u8) -> bool {
    let r = ctx.content_rect();
    Area::new(Id::unique(id)).order(Order::Foreground).fixed_pos(r.min).constrain(false).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(r.size(), Sense::click_and_drag());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(alpha));
        resp.clicked()
    }).inner
}

fn button(ui: &mut egui::Ui, w: f32, label: &str, bg: Color32, fg: Color32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 50.0), Sense::click());
    ui.painter().rect_filled(r, CornerRadius::same(25), if resp.is_pointer_button_down_on() { bg.gamma_multiply(0.75) } else { bg });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(16.5), fg);
    resp.clicked()
}
