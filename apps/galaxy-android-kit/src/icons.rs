//! Small vector icons drawn with the painter (no icon font to ship).

use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    // shared with Cosmos Link
    Laptop, Send, Clipboard, Bell, Folder, File, Transfers, Gear, Back, Qr, Check, Close, Play, Pause, Next, Prev, Phone, Chevron,
    // phone apps
    Album, Archive, Attach, Battery, Chat, Download, Globe, Inbox, Info, Mail, More, Open, Pencil, Person, Photo, Plus, Refresh,
    Reply, Select, Share, Star, Trash,
}

pub fn paint(p: &Painter, r: Rect, icon: Icon, c: Color32) {
    let s = r.width().min(r.height());
    let r = Rect::from_center_size(r.center(), vec2(s, s));
    let k = |x: f32, y: f32| -> Pos2 { pos2(r.left() + x * s, r.top() + y * s) };
    let st = Stroke::new((s * 0.08).max(1.5), c);
    let line = |a: Pos2, b: Pos2| p.line_segment([a, b], st);
    let poly = |pts: Vec<Pos2>| { p.add(Shape::line(pts, st)); };
    let closed = |pts: Vec<Pos2>| { p.add(Shape::closed_line(pts, st)); };
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32| { p.rect_stroke(Rect::from_min_max(k(x0, y0), k(x1, y1)), s * 0.1, st, egui::StrokeKind::Middle); };
    // clockwise from `from` to `to`, in degrees (0 = right, 90 = down)
    let arc = |x: f32, y: f32, d: f32, from: f32, to: f32| -> Vec<Pos2> {
        (0..=16).map(|i| { let a = (from + (to - from) * i as f32 / 16.0).to_radians(); k(x + d * a.cos(), y + d * a.sin()) }).collect()
    };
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
        Icon::Album => {
            frame(0.2, 0.32, 0.88, 0.86);
            line(k(0.28, 0.2), k(0.8, 0.2));
            poly(vec![k(0.28, 0.78), k(0.46, 0.56), k(0.58, 0.68), k(0.66, 0.6), k(0.8, 0.78)]);
        }
        Icon::Archive => {
            frame(0.12, 0.18, 0.88, 0.36);
            poly(vec![k(0.19, 0.36), k(0.19, 0.84), k(0.81, 0.84), k(0.81, 0.36)]);
            line(k(0.4, 0.52), k(0.6, 0.52));
        }
        Icon::Attach => {
            let mut v = vec![k(0.68, 0.3), k(0.68, 0.66)];
            v.extend(arc(0.5, 0.66, 0.18, 0.0, 180.0));
            v.push(k(0.32, 0.28));
            v.extend(arc(0.44, 0.28, 0.12, 180.0, 360.0));
            v.push(k(0.56, 0.62));
            v.extend(arc(0.5, 0.62, 0.06, 0.0, 180.0));
            v.push(k(0.44, 0.34));
            poly(v);
        }
        Icon::Battery => {
            frame(0.1, 0.32, 0.8, 0.68);
            p.rect_filled(Rect::from_min_max(k(0.84, 0.42), k(0.92, 0.58)), 1.0, c);
            p.rect_filled(Rect::from_min_max(k(0.19, 0.41), k(0.52, 0.59)), 1.0, c);
        }
        Icon::Chat => {
            closed(vec![k(0.14, 0.2), k(0.86, 0.2), k(0.86, 0.68), k(0.5, 0.68), k(0.32, 0.86), k(0.32, 0.68), k(0.14, 0.68)]);
            line(k(0.32, 0.37), k(0.68, 0.37));
            line(k(0.32, 0.52), k(0.56, 0.52));
        }
        Icon::Download => {
            line(k(0.5, 0.14), k(0.5, 0.62)); poly(vec![k(0.3, 0.44), k(0.5, 0.64), k(0.7, 0.44)]);
            line(k(0.2, 0.84), k(0.8, 0.84));
        }
        Icon::Globe => {
            p.circle_stroke(r.center(), s * 0.36, st);
            line(k(0.14, 0.5), k(0.86, 0.5));
            closed((0..24).map(|i| { let a = i as f32 * std::f32::consts::TAU / 24.0; k(0.5 + 0.16 * a.cos(), 0.5 + 0.36 * a.sin()) }).collect());
        }
        Icon::Inbox => {
            closed(vec![k(0.28, 0.2), k(0.72, 0.2), k(0.88, 0.54), k(0.88, 0.82), k(0.12, 0.82), k(0.12, 0.54)]);
            poly(vec![k(0.12, 0.54), k(0.36, 0.54), k(0.42, 0.66), k(0.58, 0.66), k(0.64, 0.54), k(0.88, 0.54)]);
        }
        Icon::Info => {
            p.circle_stroke(r.center(), s * 0.36, st);
            line(k(0.5, 0.47), k(0.5, 0.68));
            p.circle_filled(k(0.5, 0.33), st.width * 0.7, c);
        }
        Icon::Mail => { frame(0.12, 0.22, 0.88, 0.78); poly(vec![k(0.15, 0.28), k(0.5, 0.55), k(0.85, 0.28)]); }
        Icon::More => for y in [0.22, 0.5, 0.78] { p.circle_filled(k(0.5, y), s * 0.075, c); },
        Icon::Open => {
            poly(vec![k(0.44, 0.22), k(0.18, 0.22), k(0.18, 0.82), k(0.78, 0.82), k(0.78, 0.56)]);
            line(k(0.46, 0.54), k(0.84, 0.16)); poly(vec![k(0.6, 0.16), k(0.84, 0.16), k(0.84, 0.4)]);
        }
        Icon::Pencil => {
            closed(vec![k(0.16, 0.84), k(0.21, 0.63), k(0.67, 0.17), k(0.83, 0.33), k(0.37, 0.79)]);
            line(k(0.57, 0.27), k(0.73, 0.43));
        }
        Icon::Person => {
            p.circle_stroke(k(0.5, 0.32), s * 0.17, st);
            let mut v = vec![k(0.18, 0.86)];
            v.extend((0..=12).map(|i| { let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0); k(0.5 + 0.32 * a.cos(), 0.84 + 0.24 * a.sin()) }));
            v.push(k(0.82, 0.86));
            closed(v);
        }
        Icon::Photo => {
            frame(0.12, 0.2, 0.88, 0.8);
            p.circle_filled(k(0.34, 0.39), s * 0.065, c);
            poly(vec![k(0.17, 0.73), k(0.4, 0.52), k(0.52, 0.63), k(0.66, 0.46), k(0.83, 0.68)]);
        }
        Icon::Plus => { line(k(0.5, 0.18), k(0.5, 0.82)); line(k(0.18, 0.5), k(0.82, 0.5)); }
        Icon::Refresh => {
            poly(arc(0.5, 0.5, 0.32, -20.0, 280.0));
            let a = 280.0_f32.to_radians();
            let e = vec2(0.5 + 0.32 * a.cos(), 0.5 + 0.32 * a.sin());
            poly(vec![k(e.x - 0.12, e.y - 0.13), k(e.x + 0.03, e.y), k(e.x - 0.11, e.y + 0.13)]);
        }
        Icon::Reply => {
            poly(vec![k(0.38, 0.2), k(0.14, 0.42), k(0.38, 0.64)]);
            poly(vec![k(0.14, 0.42), k(0.6, 0.42), k(0.76, 0.48), k(0.85, 0.62), k(0.86, 0.8)]);
        }
        Icon::Select => { p.circle_stroke(r.center(), s * 0.36, st); poly(vec![k(0.33, 0.51), k(0.45, 0.63), k(0.67, 0.39)]); }
        Icon::Share => {
            line(k(0.28, 0.5), k(0.72, 0.25)); line(k(0.28, 0.5), k(0.72, 0.75));
            for (x, y) in [(0.26, 0.5), (0.74, 0.24), (0.74, 0.76)] { p.circle_filled(k(x, y), s * 0.11, c); }
        }
        Icon::Star => closed((0..10).map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 10.0;
            let d = if i % 2 == 0 { 0.4 } else { 0.18 };
            k(0.5 + d * a.cos(), 0.53 + d * a.sin())
        }).collect()),
        Icon::Trash => {
            line(k(0.16, 0.26), k(0.84, 0.26));
            poly(vec![k(0.38, 0.25), k(0.41, 0.14), k(0.59, 0.14), k(0.62, 0.25)]);
            poly(vec![k(0.24, 0.27), k(0.29, 0.86), k(0.71, 0.86), k(0.76, 0.27)]);
            line(k(0.42, 0.42), k(0.43, 0.7)); line(k(0.58, 0.42), k(0.57, 0.7));
        }
    }
}
