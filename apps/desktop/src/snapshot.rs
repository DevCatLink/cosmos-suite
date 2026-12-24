//! Test-only software renderer: runs egui headless, rasterises its triangles on the CPU and saves PNGs,
//! so the widgets' look can be checked without a screen.

#![cfg(test)]

use std::collections::HashMap;
use std::path::PathBuf;

/// Draw `f` into a `w`×`h` RGBA8 image over a wallpaper-like gradient (pixels_per_point 1).
pub fn render(w: u32, h: u32, f: impl FnMut(&mut egui::Ui)) -> Vec<u8> { render_with(w, h, |_| {}, f) }

/// `render`, with `setup` run on the context first (to put a widget's state in egui memory).
pub fn render_with(w: u32, h: u32, setup: impl FnOnce(&egui::Context), mut f: impl FnMut(&mut egui::Ui)) -> Vec<u8> {
    let ctx = egui::Context::default();
    crate::theme::apply_theme(&ctx);
    setup(&ctx);
    let mut tex: HashMap<egui::TextureId, (usize, usize, Vec<egui::Color32>)> = HashMap::new();
    let mut prims = Vec::new();
    // the first frame loads the fonts; the second is the one drawn
    for _ in 0..2 {
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| f(ui));
        for (id, ds) in &out.textures_delta.set { for d in ds.iter() { apply(&mut tex, *id, d); } }
        out.textures_delta.clear();
        prims = ctx.tessellate(out.shapes, out.pixels_per_point);
    }
    let mut px = background(w, h);
    for p in &prims {
        let egui::epaint::Primitive::Mesh(m) = &p.primitive else { continue };
        let t = tex.get(&m.texture_id);
        for tri in m.indices.chunks_exact(3) {
            let v = [&m.vertices[tri[0] as usize], &m.vertices[tri[1] as usize], &m.vertices[tri[2] as usize]];
            raster(&mut px, w, h, p.clip_rect, v, t);
        }
    }
    px.iter().flat_map(|c| c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

fn apply(tex: &mut HashMap<egui::TextureId, (usize, usize, Vec<egui::Color32>)>, id: egui::TextureId, d: &egui::epaint::ImageDelta) {
    let egui::ImageData::Color(img) = &d.image;
    let [iw, ih] = img.resolution();
    match d.pos {
        None => { tex.insert(id, (iw, ih, img.pixels().to_vec())); }
        Some([x0, y0]) => if let Some((tw, _, pix)) = tex.get_mut(&id) {
            for y in 0..ih { for x in 0..iw { pix[(y0 + y) * *tw + x0 + x] = img.pixels()[y * iw + x]; } }
        },
    }
}

/// Cosmos' default look behind the cards: a dark blue-violet gradient.
fn background(w: u32, h: u32) -> Vec<[f32; 4]> {
    let (a, b) = ([0x1d, 0x2a, 0x4a], [0x3a, 0x23, 0x50]);
    let mut v = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = (x as f32 / w.max(1) as f32 + y as f32 / h.max(1) as f32) / 2.0;
            v.push([0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t) / 255.0).into_iter().chain([1.0]).collect::<Vec<_>>().try_into().unwrap());
        }
    }
    v
}

fn sample(t: &(usize, usize, Vec<egui::Color32>), u: f32, v: f32) -> [f32; 4] {
    // bilinear, clamped (font atlas and images)
    let (tw, th, pix) = t;
    let fx = (u * *tw as f32 - 0.5).clamp(0.0, *tw as f32 - 1.0);
    let fy = (v * *th as f32 - 0.5).clamp(0.0, *th as f32 - 1.0);
    let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(tw - 1), (y0 + 1).min(th - 1));
    let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
    let get = |x: usize, y: usize| pix[y * tw + x].to_array().map(|c| c as f32 / 255.0);
    let (p00, p10, p01, p11) = (get(x0, y0), get(x1, y0), get(x0, y1), get(x1, y1));
    [0, 1, 2, 3].map(|i| (p00[i] * (1.0 - ax) + p10[i] * ax) * (1.0 - ay) + (p01[i] * (1.0 - ax) + p11[i] * ax) * ay)
}

fn raster(px: &mut [[f32; 4]], w: u32, h: u32, clip: egui::Rect, v: [&egui::epaint::Vertex; 3], t: Option<&(usize, usize, Vec<egui::Color32>)>) {
    let (a, b, c) = (v[0].pos, v[1].pos, v[2].pos);
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-6 { return; }
    let x0 = a.x.min(b.x).min(c.x).max(clip.min.x).max(0.0).floor() as i32;
    let x1 = a.x.max(b.x).max(c.x).min(clip.max.x).min(w as f32).ceil() as i32;
    let y0 = a.y.min(b.y).min(c.y).max(clip.min.y).max(0.0).floor() as i32;
    let y1 = a.y.max(b.y).max(c.y).min(clip.max.y).min(h as f32).ceil() as i32;
    let col = v.map(|x| x.color.to_array().map(|c| c as f32 / 255.0));
    for y in y0..y1 {
        for x in x0..x1 {
            let (px_, py) = (x as f32 + 0.5, y as f32 + 0.5);
            if !clip.contains(egui::pos2(px_, py)) { continue; }
            let w0 = ((b.x - px_) * (c.y - py) - (b.y - py) * (c.x - px_)) / area;
            let w1 = ((c.x - px_) * (a.y - py) - (c.y - py) * (a.x - px_)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 { continue; }
            let mut s = [0, 1, 2, 3].map(|i| col[0][i] * w0 + col[1][i] * w1 + col[2][i] * w2);
            if let Some(t) = t {
                let u = v[0].uv.x * w0 + v[1].uv.x * w1 + v[2].uv.x * w2;
                let vv = v[0].uv.y * w0 + v[1].uv.y * w1 + v[2].uv.y * w2;
                let tc = sample(t, u, vv);
                s = [0, 1, 2, 3].map(|i| s[i] * tc[i]);
            }
            // premultiplied "over"
            let d = &mut px[(y as u32 * w + x as u32) as usize];
            for i in 0..4 { d[i] = s[i] + d[i] * (1.0 - s[3]); }
        }
    }
}

/// Save as `<SNAPSHOT_DIR>\<name>.png` (default `target\snapshots` in this app's folder).
pub fn save(name: &str, w: u32, h: u32, rgba: &[u8]) -> PathBuf {
    let dir = std::env::var("SNAPSHOT_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("snapshots"));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{name}.png"));
    std::fs::write(&p, png(w, h, rgba)).expect("snapshot written");
    p
}

/// PNG bytes (8-bit RGBA, stored deflate blocks).
pub fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(rgba.len() + h as usize);
    for row in rgba.chunks((w * 4) as usize) { raw.push(0); raw.extend_from_slice(row); }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = if raw.is_empty() { vec![&[][..]] } else { raw.chunks(65_535).collect() };
    for (i, b) in blocks.iter().enumerate() {
        z.push(if i + 1 == blocks.len() { 1 } else { 0 });
        let n = b.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &x in &raw { s1 = (s1 + x as u32) % 65_521; s2 = (s2 + s1) % 65_521; }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    for (kind, data) in [(&b"IHDR"[..], ihdr), (&b"IDAT"[..], z), (&b"IEND"[..], Vec::new())] {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = kind.to_vec();
        c.extend_from_slice(&data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    }
    out
}

fn crc32(b: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &x in b {
        c ^= x as u32;
        for _ in 0..8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; }
    }
    !c
}

/// One widget as on the desktop: its card (if it has one) and content at `w`×`h` cells
/// (108 px cells, 12 px gaps), with 16 px of wallpaper around it. Returns (width, height, rgba).
pub fn widget(cfg: &mut crate::config::WidgetCfg, d: &mut crate::widgets::Data) -> (u32, u32, Vec<u8>) { widget_with(cfg, d, |_| {}) }

/// `widget`, with `setup` run on the context first.
pub fn widget_with(cfg: &mut crate::config::WidgetCfg, d: &mut crate::widgets::Data, setup: impl FnOnce(&egui::Context)) -> (u32, u32, Vec<u8>) {
    let span = |n: u8| n as f32 * 108.0 + (n.max(1) - 1) as f32 * crate::cells::GAP;
    let (cw, ch) = (span(cfg.w), span(cfg.h));
    let (iw, ih) = ((cw + 32.0) as u32, (ch + 32.0) as u32);
    let rect = egui::Rect::from_min_size(egui::pos2(16.0, 16.0), egui::vec2(cw, ch));
    let mut out = Vec::new();
    let img = render_with(iw, ih, setup, |ui| {
        if cfg.kind.has_card() { crate::widgets::card(ui, rect); }
        crate::widgets::draw(ui, rect, cfg, d, &mut out);
    });
    (iw, ih, img)
}

/// A widget config for snapshots.
pub fn cfg(kind: crate::config::Kind, w: u8, h: u8) -> crate::config::WidgetCfg {
    crate::config::WidgetCfg { id: 1, kind, cell: Some([0, 0]), x: 0.0, y: 0.0, w, h, monitor: String::new(), opts: Default::default(), home: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_red_square() {
        let img = render(40, 40, |ui| {
            ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(30.0, 30.0)), 0.0, egui::Color32::RED);
        });
        let px = |x: usize, y: usize| { let i = (y * 40 + x) * 4; [img[i], img[i + 1], img[i + 2], img[i + 3]] };
        assert_eq!(px(20, 20), [255, 0, 0, 255]);
        assert_ne!(px(2, 2)[..3], [255, 0, 0], "background is not red");
        assert_eq!(px(2, 2)[3], 255, "opaque background");
    }

    #[test]
    fn text_leaves_light_pixels() {
        let img = render(120, 40, |ui| { ui.label(egui::RichText::new("Hello").size(24.0).color(egui::Color32::WHITE)); });
        let bright = img.chunks(4).filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200).count();
        assert!(bright > 20, "text drawn ({bright} bright pixels)");
    }

    #[test]
    fn png_has_signature_and_size() {
        let b = png(3, 2, &[0u8; 24]);
        assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&b[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(b[16..20].try_into().unwrap()), 3);
        assert_eq!(u32::from_be_bytes(b[20..24].try_into().unwrap()), 2);
    }

    #[test]
    fn existing_widgets_render_for_a_look() {
        // the renderer on widgets that already exist: the PNGs are looked at by hand
        let mut d = crate::widgets::Data::default();
        for (k, w, h, name) in [(crate::config::Kind::Clock, 4, 2, "clock-4x2"), (crate::config::Kind::Notes, 2, 2, "notes-2x2")] {
            let mut c = cfg(k, w, h);
            c.opts.text = "Milk\nCall the tax office".into();
            let (iw, ih, img) = widget(&mut c, &mut d);
            let p = save(name, iw, ih, &img);
            assert!(p.exists());
        }
    }
    #[test]
    fn every_kind_draws() {
        // every kind at its default size, with nothing loaded yet: no panic, and something drawn
        let mut d = crate::widgets::Data::default();
        for k in crate::config::Kind::ALL {
            let (w, h) = k.default_size();
            let mut c = cfg(k, w, h);
            let (_, _, img) = widget(&mut c, &mut d);
            let lit = img.chunks(4).filter(|p| p[0] > 150 && p[1] > 150 && p[2] > 150).count();
            assert!(lit > 0 || !k.has_card(), "{:?} drew nothing", k);
        }
    }

    /// The nine new widgets with sample content, side by side in one picture (widgets-all.png).
    #[test]
    fn contact_sheet() {
        use crate::config::Kind;
        let now = crate::util::now_ms();
        let mut d = crate::widgets::Data::default();
        for (t, ms) in [(12, 14), (11, 13), (13, 15), (12, 16), (14, 13), (12, 14)] { d.ping.push(Some(Some(t / 10)), Some(ms)); }
        for c in ["https://example.com/notes", "Meeting at 14:00, room 2", "1 240 × 19 %"] { d.clips.push(c); }
        let dl = std::path::PathBuf::from(r"C:\Users\x\Downloads");
        *d.downloads.items.entry(crate::widgets::downloads::folder("").unwrap_or_default()).or_default() = [("Invoice-2026-12.pdf", 182_000, 3), ("cosmos-suite.zip", 48_200_000, 40), ("Setup-Moonlight.exe", 64_500_000, 300)].iter()
            .map(|(n, sz, min)| crate::widgets::downloads::Item { path: dl.join(n), name: n.to_string(), size: *sz, modified_ms: now - min * 60_000 }).collect();
        let mut sheet: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        for k in [Kind::Month, Kind::Timer, Kind::Todo, Kind::Countdown, Kind::Calc, Kind::Links, Kind::Internet, Kind::Downloads, Kind::Clipboard] {
            let (w, h) = k.default_size();
            let mut c = cfg(k, w, h);
            match k {
                Kind::Todo => { for t in ["Call the tax office", "Buy milk", "Back up the NAS"] { crate::widgets::todo::add(&mut c.opts.todos, t); } }
                Kind::Countdown => { c.opts.text = "Holiday".into(); c.opts.date = "2027-01-06".into(); }
                Kind::Timer => c.opts.timer = Some(crate::widgets::timer::TimerState::start(2, now - 7 * 60_000)),
                Kind::Links => { for (n, t) in [("Mail", "mail.example.com"), ("GitHub", "github.com"), ("Projects", "D:\\Projects")] { crate::widgets::links::add(&mut c.opts.links, n, t).unwrap(); } }
                _ => {}
            }
            sheet.push(widget(&mut c, &mut d));
        }
        // two columns, rows as tall as their tallest picture
        let (cw, gap) = (sheet.iter().map(|s| s.0).max().unwrap(), 8u32);
        let rows: Vec<u32> = sheet.chunks(2).map(|r| r.iter().map(|s| s.1).max().unwrap()).collect();
        let (w, h) = (cw * 2 + gap, rows.iter().sum::<u32>() + gap * (rows.len() as u32 - 1));
        let mut out = vec![0u8; (w * h * 4) as usize];
        let mut y0 = 0;
        for (ri, pair) in sheet.chunks(2).enumerate() {
            for (ci, (iw, ih, img)) in pair.iter().enumerate() {
                let x0 = ci as u32 * (cw + gap);
                for y in 0..*ih { for x in 0..*iw {
                    let (s, t) = (((y * iw + x) * 4) as usize, (((y0 + y) * w + x0 + x) * 4) as usize);
                    out[t..t + 4].copy_from_slice(&img[s..s + 4]);
                } }
            }
            y0 += rows[ri] + gap;
        }
        assert!(save("widgets-all", w, h, &out).exists());
    }
}
