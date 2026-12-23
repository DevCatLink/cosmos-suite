//! Monochrome vector icons for the tool rail and the layer list. Drawn with the painter so they
//! never show up as letters or tofu boxes, whatever icon font Windows has, and they share one
//! stroke weight like One UI's line icons.

use egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

use crate::app::Tool;

/// Which picture to draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon { Tool(Tool), Adjust, Pixel, Image, Photo }

/// Draw `icon` centred in `r` (designed on a 24 × 24 grid, scaled to fit).
pub fn paint(p: &Painter, r: Rect, icon: Icon, col: Color32) {
    let s = r.width().min(r.height()) / 24.0;
    let o = r.center() - vec2(12.0 * s, 12.0 * s);
    let at = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let st = Stroke::new(1.7 * s.max(0.75), col);
    let line = |a: (f32, f32), b: (f32, f32)| { p.line_segment([at(a.0, a.1), at(b.0, b.1)], st); };
    let poly = |pts: &[(f32, f32)], closed: bool| {
        let v: Vec<Pos2> = pts.iter().map(|q| at(q.0, q.1)).collect();
        p.add(if closed { egui::Shape::closed_line(v, st) } else { egui::Shape::line(v, st) });
    };
    match icon {
        Icon::Tool(Tool::Move) => {
            // four-way arrow
            line((12.0, 3.0), (12.0, 21.0));
            line((3.0, 12.0), (21.0, 12.0));
            for (a, b, c) in [((9.0, 6.0), (12.0, 3.0), (15.0, 6.0)), ((9.0, 18.0), (12.0, 21.0), (15.0, 18.0)),
                              ((6.0, 9.0), (3.0, 12.0), (6.0, 15.0)), ((18.0, 9.0), (21.0, 12.0), (18.0, 15.0))] {
                poly(&[a, b, c], false);
            }
        }
        Icon::Tool(Tool::Crop) => {
            poly(&[(7.0, 2.5), (7.0, 17.0), (21.5, 17.0)], false);
            poly(&[(2.5, 7.0), (17.0, 7.0), (17.0, 21.5)], false);
        }
        Icon::Tool(Tool::Brush) => {
            // handle + ferrule + bristle tip
            line((20.5, 3.5), (11.5, 12.5));
            p.add(egui::Shape::convex_polygon(vec![at(10.0, 11.0), at(13.0, 14.0), at(9.5, 17.5), at(6.5, 14.5)], Color32::TRANSPARENT, st));
            poly(&[(6.5, 14.5), (4.0, 17.5), (3.0, 21.0), (6.5, 20.0), (9.5, 17.5)], false);
        }
        Icon::Tool(Tool::Eraser) => {
            p.add(egui::Shape::convex_polygon(vec![at(14.0, 3.5), at(21.0, 10.5), at(12.0, 19.5), at(5.0, 12.5)], Color32::TRANSPARENT, st));
            p.add(egui::Shape::convex_polygon(vec![at(5.0, 12.5), at(8.5, 9.0), at(15.5, 16.0), at(12.0, 19.5)], col.gamma_multiply(0.55), Stroke::NONE));
            line((7.0, 21.0), (20.0, 21.0));
        }
        Icon::Tool(Tool::Clone) => {
            // rubber stamp
            p.circle_stroke(at(12.0, 6.5), 3.5 * s, st);
            line((10.5, 10.0), (10.0, 14.0));
            line((13.5, 10.0), (14.0, 14.0));
            p.rect_stroke(Rect::from_min_max(at(4.0, 14.0), at(20.0, 18.0)), 2.0 * s, st, egui::StrokeKind::Middle);
            line((5.0, 21.0), (19.0, 21.0));
        }
        Icon::Tool(Tool::Heal) => {
            // adhesive bandage (spot heal)
            let c = at(12.0, 12.0);
            let (u, w) = (vec2(1.0, -1.0).normalized(), vec2(1.0, 1.0).normalized());
            let (hl, hw) = (10.5 * s, 4.5 * s);
            let pts = vec![c - u * hl - w * hw, c + u * hl - w * hw, c + u * hl + w * hw, c - u * hl + w * hw];
            p.add(egui::Shape::closed_line(pts, st));
            p.add(egui::Shape::closed_line(vec![c - u * 3.5 * s - w * hw, c + u * 3.5 * s - w * hw, c + u * 3.5 * s + w * hw, c - u * 3.5 * s + w * hw], st));
            for d in [-1.2f32, 1.2] { p.circle_filled(c + u * d * s + w * 0.0, 0.9 * s, col); }
        }
        Icon::Tool(Tool::Select) => {
            // marching-ants rectangle
            let r = Rect::from_min_max(at(4.0, 5.0), at(20.0, 19.0));
            let dash = |a: Pos2, b: Pos2| {
                let n = ((b - a).length() / (3.2 * s)).floor().max(1.0) as usize;
                for i in (0..n).step_by(2) {
                    let t0 = i as f32 / n as f32;
                    let t1 = ((i + 1) as f32 / n as f32).min(1.0);
                    p.line_segment([a + (b - a) * t0, a + (b - a) * t1], st);
                }
            };
            dash(r.left_top(), r.right_top());
            dash(r.right_top(), r.right_bottom());
            dash(r.right_bottom(), r.left_bottom());
            dash(r.left_bottom(), r.left_top());
        }
        Icon::Tool(Tool::Gradient) => {
            // a square that fades from filled to empty
            let r = Rect::from_min_max(at(4.0, 4.0), at(20.0, 20.0));
            let mut m = egui::Mesh::default();
            for (q, c) in [(r.left_top(), col), (r.right_top(), col), (r.right_bottom(), Color32::TRANSPARENT), (r.left_bottom(), Color32::TRANSPARENT)] { m.colored_vertex(q, c); }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            p.add(m);
            p.rect_stroke(r, 2.5 * s, st, egui::StrokeKind::Middle);
        }
        Icon::Tool(Tool::Text) => {
            poly(&[(5.0, 7.5), (5.0, 4.5), (19.0, 4.5), (19.0, 7.5)], false);
            line((12.0, 4.5), (12.0, 19.5));
            line((9.0, 19.5), (15.0, 19.5));
        }
        Icon::Tool(Tool::WhiteBalance) => {
            // eyedropper
            line((4.0, 20.0), (5.5, 18.5));
            poly(&[(5.5, 18.5), (13.0, 11.0)], false);
            line((9.0, 7.0), (17.0, 15.0));
            p.circle_stroke(at(17.0, 7.0), 3.4 * s, st);
            line((11.0, 9.0), (5.5, 14.5));
            line((5.5, 14.5), (5.5, 18.5));
        }
        Icon::Tool(Tool::Zoom) => {
            p.circle_stroke(at(10.5, 10.5), 6.5 * s, st);
            line((15.2, 15.2), (21.0, 21.0));
            line((7.5, 10.5), (13.5, 10.5));
            line((10.5, 7.5), (10.5, 13.5));
        }
        Icon::Adjust => {
            // half-filled circle = adjustment (like Affinity/Photoshop)
            p.circle_stroke(at(12.0, 12.0), 8.0 * s, st);
            let mut pts = vec![at(12.0, 4.0)];
            for i in 0..=16 {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 16.0;
                pts.push(at(12.0 + 8.0 * a.cos(), 12.0 + 8.0 * a.sin()));
            }
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        Icon::Pixel => paint(p, r, Icon::Tool(Tool::Brush), col),
        Icon::Image | Icon::Photo => {
            p.rect_stroke(Rect::from_min_max(at(3.5, 5.0), at(20.5, 19.0)), 2.5 * s, st, egui::StrokeKind::Middle);
            poly(&[(4.0, 17.5), (9.5, 11.5), (13.5, 15.5), (16.0, 13.0), (20.0, 17.0)], false);
            p.circle_filled(at(15.5, 9.0), 1.6 * s, col);
        }
    }
}
