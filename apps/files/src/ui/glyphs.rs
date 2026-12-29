//! Our own vector icons for folders and file types, in the style of Samsung My Files (One UI 9):
//! an amber two-tone folder, and a rounded page with a folded corner in the colour of its type
//! (pictures, video, music, PDF, documents, sheets, slides, text, code, scripts, archives, apps,
//! libraries, fonts, disk images, Cosmos projects, shortcuts) with a white symbol and, when there's
//! room, the extension. Everything is drawn with egui shapes and egui's built-in font, so a tile
//! never depends on a system icon font, the shell's image lists or COM — it is never blank.
//! Shell images are only used on top of these: thumbnails (photos, videos) and a program's own
//! icon (.exe, .lnk…), see view.rs.

use egui::{Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::fs::Entry;

/// What a file is, for its glyph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph { Image, Video, Audio, Pdf, Doc, Sheet, Slides, Text, Code, Script, Archive, App, Library, Font, Disk, Project, Link, Generic }

/// One UI My Files folder amber (SUITE.md: Files' accent) and the darker back of the folder.
const FOLDER_FRONT: Color32 = Color32::from_rgb(0xFF, 0xB3, 0x3E);
const FOLDER_BACK: Color32 = Color32::from_rgb(0xD9, 0x8A, 0x1C);
const SYMBOL: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
const PROMPT: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x84);

pub fn of_ext(x: &str) -> Glyph {
    use crate::fs::{AUDIO_EXT, IMAGE_EXT, RAW_EXT, VIDEO_EXT};
    if IMAGE_EXT.contains(&x) || RAW_EXT.contains(&x) || matches!(x, "psd" | "svg" | "galaxyphoto") { return Glyph::Image; }
    if VIDEO_EXT.contains(&x) { return Glyph::Video; }
    if AUDIO_EXT.contains(&x) || matches!(x, "mid" | "midi" | "aiff" | "aif") { return Glyph::Audio; }
    match x {
        "pdf" => Glyph::Pdf,
        "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "rtf" | "pages" | "wpd" | "hwp" | "epub" => Glyph::Doc,
        "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" | "numbers" => Glyph::Sheet,
        "ppt" | "pptx" | "pptm" | "odp" | "key" => Glyph::Slides,
        "txt" | "md" | "markdown" | "log" | "ini" | "cfg" | "conf" | "nfo" | "srt" | "vtt" | "rst" => Glyph::Text,
        "bat" | "cmd" | "ps1" | "psm1" | "psd1" | "sh" | "bash" | "zsh" | "vbs" | "reg" | "ahk" => Glyph::Script,
        "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "java" | "kt" | "go" | "py" | "rb" | "php" | "lua" | "js" | "mjs"
        | "ts" | "tsx" | "jsx" | "json" | "jsonl" | "xml" | "html" | "htm" | "css" | "scss" | "toml" | "yaml" | "yml"
        | "sql" | "swift" | "dart" | "hlsl" | "glsl" | "wgsl" | "gradle" | "properties" | "plist" | "gitignore"
        | "gitattributes" | "editorconfig" | "lock" | "manifest" | "rc" | "cmake" | "mk" => Glyph::Code,
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "lz" | "lzma" => Glyph::Archive,
        "exe" | "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" | "apk" | "aab" | "appref-ms" | "scr" | "com" => Glyph::App,
        "dll" | "sys" | "ocx" | "drv" | "so" | "dylib" | "lib" | "a" | "o" | "obj" | "pdb" | "mui" | "cpl" | "msc" | "efi" => Glyph::Library,
        "ttf" | "otf" | "ttc" | "woff" | "woff2" | "fon" => Glyph::Font,
        "iso" | "img" | "vhd" | "vhdx" | "vmdk" | "wim" | "esd" | "dmg" => Glyph::Disk,
        "galaxyvideo" | "splice" | "galaxymotion" | "splicemotion" => Glyph::Project,
        "lnk" | "url" | "website" => Glyph::Link,
        _ => Glyph::Generic,
    }
}

impl Glyph {
    fn color(self) -> Color32 {
        match self {
            Glyph::Image => Color32::from_rgb(0xF2, 0x59, 0x6E),
            Glyph::Video => Color32::from_rgb(0x8C, 0x6C, 0xFF),
            Glyph::Audio => Color32::from_rgb(0xFF, 0x7A, 0x45),
            Glyph::Pdf => Color32::from_rgb(0xF0, 0x4B, 0x43),
            Glyph::Doc => Color32::from_rgb(0x3E, 0x91, 0xFF),
            Glyph::Sheet => Color32::from_rgb(0x2F, 0xB0, 0x68),
            Glyph::Slides => Color32::from_rgb(0xFF, 0x8A, 0x3D),
            Glyph::Text => Color32::from_rgb(0x8A, 0x8A, 0x93),
            Glyph::Code => Color32::from_rgb(0x1F, 0xA3, 0xC6),
            Glyph::Script => Color32::from_rgb(0x3A, 0x3A, 0x42),
            Glyph::Archive => Color32::from_rgb(0xC0, 0x8C, 0x3A),
            Glyph::App => Color32::from_rgb(0x5B, 0x6C, 0xFF),
            Glyph::Library => Color32::from_rgb(0x6A, 0x6A, 0x74),
            Glyph::Font => Color32::from_rgb(0xD1, 0x6B, 0xA5),
            Glyph::Disk => Color32::from_rgb(0x6F, 0x84, 0x96),
            Glyph::Project => Color32::from_rgb(0x7A, 0x52, 0xF0),
            Glyph::Link => Color32::from_rgb(0x1F, 0xA8, 0xFF),
            Glyph::Generic => Color32::from_rgb(0x55, 0x55, 0x5E),
        }
    }

    /// Show the extension under the symbol (where the type is better told by its name).
    fn labelled(self) -> bool { !matches!(self, Glyph::Image | Glyph::Video | Glyph::Audio | Glyph::App | Glyph::Link | Glyph::Font) }
}

/// The glyph of a listing entry (folder or file) inside `rect` (kept square-ish, centred).
pub fn entry(p: &Painter, rect: Rect, e: &Entry, alpha: f32) {
    if e.is_dir() { folder(p, rect, alpha); } else { file(p, rect, crate::fs::archive::shown_ext(&e.key).unwrap_or(e.ext()), alpha); }
}

/// Amber One UI folder: darker back with a tab, lighter front, filling `rect`'s width.
pub fn folder(p: &Painter, rect: Rect, alpha: f32) {
    let s = rect.width().min(rect.height() / 0.8);
    let (w, h) = (s, s * 0.8);
    let r = Rect::from_center_size(rect.center(), vec2(w, h));
    let rad = (s * 0.09).max(1.5);
    let back = FOLDER_BACK.gamma_multiply(alpha);
    // tab (top left) and the back sheet
    let tab = Rect::from_min_size(r.min, vec2(w * 0.44, h * 0.3));
    p.rect_filled(tab, rad, back);
    p.rect_filled(Rect::from_min_max(pos2(r.left(), r.top() + h * 0.12), r.max), rad, back);
    // front, a little lower so the back shows above it
    let front = Rect::from_min_max(pos2(r.left(), r.top() + h * 0.24), r.max);
    p.rect_filled(front, rad, FOLDER_FRONT.gamma_multiply(alpha));
    // soft highlight along the front's top edge (One UI's folders have a lit lip)
    if s >= 28.0 {
        let lip = Rect::from_min_size(front.min + vec2(rad, 0.0), vec2(front.width() - 2.0 * rad, (s * 0.025).max(1.0)));
        p.rect_filled(lip, 0, Color32::from_rgba_unmultiplied(255, 236, 200, (90.0 * alpha) as u8));
    }
}

/// Page with a folded corner in the type's colour, its symbol, and the extension when it fits.
pub fn file(p: &Painter, rect: Rect, ext: &str, alpha: f32) {
    let g = of_ext(ext);
    let s = rect.height().min(rect.width() / 0.78);
    let (w, h) = (s * 0.78, s);
    let r = Rect::from_center_size(rect.center(), vec2(w, h));
    let col = g.color().gamma_multiply(alpha);
    let fold = s * 0.27;
    let rad = (s * 0.09).max(1.5);
    p.add(Shape::convex_polygon(page_outline(r, rad, fold), col, Stroke::NONE));
    // the folded corner, lighter
    let ear = lerp_color(g.color(), Color32::WHITE, 0.38).gamma_multiply(alpha);
    p.add(Shape::convex_polygon(vec![pos2(r.right() - fold, r.top()), pos2(r.right(), r.top() + fold), pos2(r.right() - fold + rad * 0.5, r.top() + fold), pos2(r.right() - fold, r.top() + fold - rad * 0.5)], ear, Stroke::NONE));
    // the symbol sits in the page below the fold; the label (if any) at the bottom
    let label = g.labelled() && s >= 40.0 && !ext.is_empty();
    let inner = Rect::from_min_max(pos2(r.left() + w * 0.18, r.top() + fold + s * 0.04), pos2(r.right() - w * 0.18, r.bottom() - s * if label { 0.30 } else { 0.12 }));
    let fg = if g == Glyph::Script { PROMPT } else { SYMBOL }.gamma_multiply(alpha);
    symbol(p, g, inner, s, fg, col);
    if label {
        let text = ext.to_uppercase();
        let text: String = text.chars().take(5).collect();
        let max_w = w * 0.8;
        let mut size = s * 0.15;
        let bold = egui::FontFamily::Name("bold".into());
        let mut gal = p.layout_no_wrap(text.clone(), FontId::new(size, bold.clone()), SYMBOL);
        if gal.size().x > max_w { size *= max_w / gal.size().x; gal = p.layout_no_wrap(text, FontId::new(size, bold), SYMBOL); }
        let at = pos2(r.center().x - gal.size().x / 2.0, r.bottom() - s * 0.08 - gal.size().y);
        p.galley(at, gal, SYMBOL.gamma_multiply(alpha * 0.95));
    }
}

/// Outline of a page whose top-right corner is cut off by the fold (convex).
fn page_outline(r: Rect, rad: f32, fold: f32) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(24);
    arc(&mut pts, pos2(r.left() + rad, r.top() + rad), rad, 180.0, 270.0); // top left
    pts.push(pos2(r.right() - fold, r.top()));
    pts.push(pos2(r.right(), r.top() + fold));
    arc(&mut pts, pos2(r.right() - rad, r.bottom() - rad), rad, 0.0, 90.0); // bottom right
    arc(&mut pts, pos2(r.left() + rad, r.bottom() - rad), rad, 90.0, 180.0); // bottom left
    pts
}

/// Quarter-circle points (degrees, screen coordinates: y down) appended to `pts`.
fn arc(pts: &mut Vec<Pos2>, c: Pos2, r: f32, from: f32, to: f32) {
    const N: usize = 5;
    for i in 0..=N {
        let a = (from + (to - from) * i as f32 / N as f32).to_radians();
        pts.push(c + vec2(a.cos(), a.sin()) * r);
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// The white symbol of a type, fitted into `b` (`s` = page height, for stroke widths; `page` =
/// the page colour, for holes).
fn symbol(p: &Painter, g: Glyph, b: Rect, s: f32, fg: Color32, page: Color32) {
    let sq = Rect::from_center_size(b.center(), vec2(b.width().min(b.height()), b.width().min(b.height())));
    let (c, d) = (sq.center(), sq.width());
    let sw = (s * 0.055).max(1.2);
    let stroke = Stroke::new(sw, fg);
    let at = |x: f32, y: f32| pos2(sq.left() + x * d, sq.top() + y * d);
    match g {
        Glyph::Image => {
            p.circle_filled(at(0.72, 0.28), d * 0.12, fg);
            p.add(Shape::convex_polygon(vec![at(0.0, 0.95), at(0.36, 0.42), at(0.72, 0.95)], fg, Stroke::NONE));
            p.add(Shape::convex_polygon(vec![at(0.42, 0.95), at(0.68, 0.6), at(1.0, 0.95)], fg, Stroke::NONE));
        }
        Glyph::Video => {
            p.add(Shape::convex_polygon(vec![at(0.22, 0.1), at(0.9, 0.5), at(0.22, 0.9)], fg, Stroke::NONE));
        }
        Glyph::Audio => {
            p.circle_filled(at(0.3, 0.8), d * 0.17, fg);
            p.line_segment([at(0.45, 0.8), at(0.45, 0.08)], stroke);
            p.add(Shape::line(vec![at(0.45, 0.08), at(0.8, 0.22), at(0.8, 0.42)], stroke));
        }
        Glyph::Pdf | Glyph::Doc | Glyph::Text => {
            // lines of text; PDFs and documents get a heading line
            let rows = if d < 14.0 { 3 } else { 4 };
            for i in 0..rows {
                let y = 0.12 + i as f32 * (0.76 / (rows - 1) as f32);
                let end = if i == rows - 1 { 0.6 } else if i == 0 && g != Glyph::Text { 0.7 } else { 1.0 };
                p.line_segment([at(0.0, y), at(end, y)], Stroke::new(if i == 0 && g != Glyph::Text { sw * 1.5 } else { sw }, fg));
            }
        }
        Glyph::Sheet => {
            let grid = Rect::from_min_max(at(0.0, 0.1), at(1.0, 0.9));
            p.rect_stroke(grid, sw, stroke, egui::StrokeKind::Inside);
            p.line_segment([pos2(grid.left(), grid.center().y), pos2(grid.right(), grid.center().y)], stroke);
            p.line_segment([pos2(grid.left() + grid.width() * 0.4, grid.top()), pos2(grid.left() + grid.width() * 0.4, grid.bottom())], stroke);
        }
        Glyph::Slides => {
            let scr = Rect::from_min_max(at(0.0, 0.12), at(1.0, 0.72));
            p.rect_stroke(scr, sw, stroke, egui::StrokeKind::Inside);
            p.line_segment([at(0.5, 0.72), at(0.5, 0.92)], stroke);
            p.add(Shape::convex_polygon(vec![at(0.38, 0.3), at(0.66, 0.42), at(0.38, 0.54)], fg, Stroke::NONE));
        }
        Glyph::Code => {
            p.add(Shape::line(vec![at(0.3, 0.2), at(0.0, 0.5), at(0.3, 0.8)], stroke));
            p.add(Shape::line(vec![at(0.7, 0.2), at(1.0, 0.5), at(0.7, 0.8)], stroke));
            p.line_segment([at(0.58, 0.12), at(0.42, 0.88)], stroke);
        }
        Glyph::Script => {
            // a terminal prompt ">_"
            p.add(Shape::line(vec![at(0.05, 0.22), at(0.42, 0.5), at(0.05, 0.78)], Stroke::new(sw * 1.2, fg)));
            p.line_segment([at(0.52, 0.82), at(0.98, 0.82)], Stroke::new(sw * 1.2, fg));
        }
        Glyph::Archive => {
            // zipper teeth down the middle and the pull
            let tw = d * 0.16;
            for i in 0..4 {
                let y = sq.top() + d * (0.02 + i as f32 * 0.14);
                let x = if i % 2 == 0 { c.x - tw } else { c.x };
                p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(tw, d * 0.12)), 1, fg);
            }
            let pull = Rect::from_min_size(pos2(c.x - tw * 1.1, sq.top() + d * 0.6), vec2(tw * 2.2, d * 0.34));
            p.rect_filled(pull, (tw * 0.5) as u8, fg);
        }
        Glyph::App => {
            let k = d * 0.44;
            for (x, y) in [(0.0, 0.0), (0.56, 0.0), (0.0, 0.56), (0.56, 0.56)] {
                p.rect_filled(Rect::from_min_size(at(x, y), vec2(k, k)), (k * 0.3) as u8, fg);
            }
        }
        Glyph::Library => {
            // a cog: teeth around a ring, hole in the middle
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                p.circle_filled(c + vec2(a.cos(), a.sin()) * d * 0.38, d * 0.11, fg);
            }
            p.circle_filled(c, d * 0.36, fg);
            p.circle_filled(c, d * 0.15, page);
        }
        Glyph::Font => {
            let gal = p.layout_no_wrap("Aa".into(), FontId::new(d * 0.7, egui::FontFamily::Name("bold".into())), fg);
            p.galley(c - gal.size() / 2.0, gal, fg);
        }
        Glyph::Disk => {
            p.circle_stroke(c, d * 0.45, Stroke::new(sw * 1.3, fg));
            p.circle_filled(c, d * 0.13, fg);
        }
        Glyph::Project => {
            // a clapperboard
            let body = Rect::from_min_max(at(0.0, 0.38), at(1.0, 0.92));
            p.rect_filled(body, (d * 0.08) as u8, fg);
            p.add(Shape::convex_polygon(vec![at(0.0, 0.3), at(0.92, 0.06), at(0.98, 0.24), at(0.04, 0.46)], fg, Stroke::NONE));
        }
        Glyph::Link => {
            // arrow out of a box
            p.add(Shape::line(vec![at(0.45, 0.1), at(0.05, 0.1), at(0.05, 0.95), at(0.9, 0.95), at(0.9, 0.55)], stroke));
            p.line_segment([at(0.4, 0.6), at(0.95, 0.05)], stroke);
            p.add(Shape::line(vec![at(0.6, 0.05), at(0.95, 0.05), at(0.95, 0.4)], stroke));
        }
        Glyph::Generic => {}
    }
}

/// A small white play triangle in a dark circle (video thumbnails), font-free.
pub fn play_badge(p: &Painter, c: Pos2, r: f32) {
    p.circle_filled(c, r, Color32::from_black_alpha(140));
    let k = r * 0.5;
    p.add(Shape::convex_polygon(vec![c + vec2(-k * 0.7, -k), c + vec2(k * 1.1, 0.0), c + vec2(-k * 0.7, k)], Color32::WHITE, Stroke::NONE));
}
