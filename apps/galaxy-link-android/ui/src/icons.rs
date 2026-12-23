//! Small vector icons drawn with the painter (no icon font to ship).

use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy)]
pub enum Icon { Laptop, Send, Clipboard, Bell, Folder, File, Transfers, Gear, Back, Qr, Check, Close, Play, Pause, Next, Prev, Phone, Chevron }

pub fn paint(p: &Painter, r: Rect, icon: Icon, c: Color32) {
    let s = r.width().min(r.height());
    let r = Rect::from_center_size(r.center(), vec2(s, s));
    let k = |x: f32, y: f32| -> Pos2 { pos2(r.left() + x * s, r.top() + y * s) };
    let st = Stroke::new((s * 0.08).max(1.5), c);
    let line = |a: Pos2, b: Pos2| p.line_segment([a, b], st);
    let poly = |pts: Vec<Pos2>| { p.add(Shape::line(pts, st)); };
    let closed = |pts: Vec<Pos2>| { p.add(Shape::closed_line(pts, st)); };
    match icon {
        Icon::Laptop => {
            p.rect_stroke(Rect::from_min_max(k(0.2, 0.25), k(0.8, 0.65)), 2.0, st, egui::StrokeKind::Middle);
            line(k(0.08, 0.78), k(0.92, 0.78));
        }
        Icon::Phone => {
            p.rect_stroke(Rect::from_min_max(k(0.32, 0.12), k(0.68, 0.88)), 4.0, st, egui::StrokeKind::Middle);
            line(k(0.45, 0.78), k(0.55, 0.78));
        }
        Icon::Send => { line(k(0.5, 0.82), k(0.5, 0.2)); poly(vec![k(0.25, 0.42), k(0.5, 0.18), k(0.75, 0.42)]); }
        Icon::Clipboard => {
            p.rect_stroke(Rect::from_min_max(k(0.22, 0.2), k(0.78, 0.88)), 3.0, st, egui::StrokeKind::Middle);
            p.rect_filled(Rect::from_min_max(k(0.36, 0.12), k(0.64, 0.26)), 2.0, c);
            line(k(0.35, 0.5), k(0.65, 0.5));
            line(k(0.35, 0.66), k(0.58, 0.66));
        }
        Icon::Bell => {
            poly(vec![k(0.22, 0.7), k(0.3, 0.6), k(0.3, 0.42), k(0.38, 0.27), k(0.5, 0.22), k(0.62, 0.27), k(0.7, 0.42), k(0.7, 0.6), k(0.78, 0.7), k(0.22, 0.7)]);
            line(k(0.43, 0.8), k(0.57, 0.8));
        }
        Icon::Folder => closed(vec![k(0.12, 0.25), k(0.4, 0.25), k(0.48, 0.34), k(0.88, 0.34), k(0.88, 0.78), k(0.12, 0.78)]),
        Icon::File => { closed(vec![k(0.25, 0.12), k(0.6, 0.12), k(0.76, 0.28), k(0.76, 0.88), k(0.25, 0.88)]); poly(vec![k(0.6, 0.12), k(0.6, 0.28), k(0.76, 0.28)]); }
        Icon::Transfers => {
            line(k(0.35, 0.2), k(0.35, 0.8)); poly(vec![k(0.2, 0.35), k(0.35, 0.2), k(0.5, 0.35)]);
            line(k(0.65, 0.2), k(0.65, 0.8)); poly(vec![k(0.5, 0.65), k(0.65, 0.8), k(0.8, 0.65)]);
        }
        Icon::Gear => {
            p.circle_stroke(r.center(), s * 0.16, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                line(r.center() + d * s * 0.26, r.center() + d * s * 0.38);
            }
        }
        Icon::Back => poly(vec![k(0.62, 0.2), k(0.32, 0.5), k(0.62, 0.8)]),
        Icon::Chevron => poly(vec![k(0.4, 0.25), k(0.62, 0.5), k(0.4, 0.75)]),
        Icon::Qr => {
            for (x, y) in [(0.15, 0.15), (0.58, 0.15), (0.15, 0.58)] {
                p.rect_stroke(Rect::from_min_size(k(x, y), vec2(s * 0.27, s * 0.27)), 1.0, st, egui::StrokeKind::Middle);
            }
            p.rect_filled(Rect::from_min_size(k(0.62, 0.62), vec2(s * 0.12, s * 0.12)), 0.0, c);
            p.rect_filled(Rect::from_min_size(k(0.76, 0.76), vec2(s * 0.1, s * 0.1)), 0.0, c);
        }
        Icon::Check => poly(vec![k(0.2, 0.52), k(0.42, 0.72), k(0.8, 0.3)]),
        Icon::Close => { line(k(0.25, 0.25), k(0.75, 0.75)); line(k(0.75, 0.25), k(0.25, 0.75)); }
        Icon::Play => { p.add(Shape::convex_polygon(vec![k(0.32, 0.2), k(0.8, 0.5), k(0.32, 0.8)], c, Stroke::NONE)); }
        Icon::Pause => {
            p.rect_filled(Rect::from_min_max(k(0.28, 0.2), k(0.42, 0.8)), 2.0, c);
            p.rect_filled(Rect::from_min_max(k(0.58, 0.2), k(0.72, 0.8)), 2.0, c);
        }
        Icon::Next => { p.add(Shape::convex_polygon(vec![k(0.22, 0.22), k(0.62, 0.5), k(0.22, 0.78)], c, Stroke::NONE)); p.rect_filled(Rect::from_min_max(k(0.66, 0.22), k(0.78, 0.78)), 1.0, c); }
        Icon::Prev => { p.add(Shape::convex_polygon(vec![k(0.78, 0.22), k(0.38, 0.5), k(0.78, 0.78)], c, Stroke::NONE)); p.rect_filled(Rect::from_min_max(k(0.22, 0.22), k(0.34, 0.78)), 1.0, c); }
    }
}

/// Battery outline with fill level.
pub fn battery(p: &Painter, r: Rect, pct: u8, charging: bool) {
    let body = Rect::from_min_max(r.left_top(), pos2(r.right() - 3.0, r.bottom()));
    p.rect_stroke(body, 3.0, Stroke::new(1.5, crate::theme::MUTED), egui::StrokeKind::Inside);
    p.rect_filled(Rect::from_min_max(pos2(body.right(), r.center().y - 3.0), pos2(r.right(), r.center().y + 3.0)), 1.0, crate::theme::MUTED);
    let inner = body.shrink(3.0);
    let w = inner.width() * (pct.min(100) as f32 / 100.0);
    let col = if charging { crate::theme::GOOD } else if pct <= 15 { crate::theme::WARN } else { crate::theme::TEXT };
    p.rect_filled(Rect::from_min_size(inner.min, vec2(w, inner.height())), 1.5, col);
}
