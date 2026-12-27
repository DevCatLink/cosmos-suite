//! Photo frame: a random photo from Cosmos Gallery's shared index (using its cached, upright
//! thumbnails, so nothing big is decoded) or from a chosen folder. Changes every N minutes (only
//! while visible) or on the ↻ button; tap opens the photo in Cosmos Gallery. Cloud-only
//! (OneDrive "online-only") files are never read, so the frame never downloads anything.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Align2, Rect, Ui, pos2, vec2};

use crate::config::{PhotoSource, WidgetCfg};
use crate::jobs::{Update, send};
use crate::textures::Tex;
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

#[derive(Default)]
pub struct Slot {
    pub tex: Option<Tex>,
    pub path: Option<PathBuf>,
    pub next_at: Option<Instant>,
    pub loading: bool,
    pub failed: bool,
}

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "webp", "bmp", "gif", "tif", "tiff", "avif"];

fn is_cloud_only(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    // RECALL_ON_DATA_ACCESS | RECALL_ON_OPEN | OFFLINE
    std::fs::metadata(p).map(|m| m.file_attributes() & (0x0040_0000 | 0x0004_0000 | 0x1000) != 0).unwrap_or(true)
}

/// Pick and decode the next picture (worker thread).
pub fn pick(id: u32, source: PhotoSource, folder: String, px_w: u32, px_h: u32, current: Option<PathBuf>) {
    let r = match source {
        PhotoSource::Gallery => from_gallery(px_w, px_h, current.as_deref()),
        PhotoSource::Folder => from_folder(Path::new(&folder), px_w, px_h, current.as_deref()),
    };
    match r {
        Some((img, path)) => send(Update::Photo { id, img: Some(img), path: Some(path) }),
        None => send(Update::Photo { id, img: None, path: None }),
    }
}

fn from_gallery(px_w: u32, px_h: u32, current: Option<&Path>) -> Option<(crate::textures::Image, PathBuf)> {
    let f = std::fs::File::open(crate::util::suite_dir().join("Gallery").join("index.jsonl")).ok()?;
    // reservoir-sample a few candidate lines without parsing the whole index
    let mut pool: Vec<String> = Vec::new();
    let mut seen = 0u64;
    for line in std::io::BufReader::with_capacity(1 << 16, f).lines().skip(1).map_while(Result::ok) {
        if line.contains("\"junk\"") || line.contains("\"cloud\":true") || line.contains("\"kind\":\"video\"") { continue; }
        seen += 1;
        if pool.len() < 6 { pool.push(line); } else {
            let j = (crate::util::rand_u64() % seen) as usize;
            if j < 6 { pool[j] = line; }
        }
    }
    for line in pool {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let path = PathBuf::from(v["path"].as_str().unwrap_or_default());
        if Some(path.as_path()) == current { continue; }
        let thumb = PathBuf::from(v["thumb"].as_str().unwrap_or_default());
        // big frames use the original (if it is local), small ones the 384-px cached thumbnail
        let original_ok = v["kind"].as_str() == Some("image") && px_w.max(px_h) > 400 && path.is_file() && !is_cloud_only(&path);
        let img = if original_ok { crate::wic::load_file(&path, px_w, px_h) } else { None }
            .or_else(|| thumb.is_file().then(|| crate::wic::load_file(&thumb, px_w, px_h)).flatten());
        if let Some(img) = img { return Some((img, path)); }
    }
    None
}

fn from_folder(dir: &Path, px_w: u32, px_h: u32, current: Option<&Path>) -> Option<(crate::textures::Image, PathBuf)> {
    let files: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXT.contains(&e.to_ascii_lowercase().as_str())))
        .collect();
    if files.is_empty() { return None; }
    for _ in 0..6 {
        let p = &files[(crate::util::rand_u64() % files.len() as u64) as usize];
        if files.len() > 1 && Some(p.as_path()) == current { continue; }
        if is_cloud_only(p) { continue; }
        if let Some(img) = crate::wic::load_file(p, px_w, px_h) { return Some((img, p.clone())); }
    }
    None
}

/// Open a photo in Cosmos Gallery, else the default viewer.
pub fn open(path: &Path) -> Action {
    if crate::util::sibling_exe("GalaxyGallery").is_some() {
        Action::Sibling("GalaxyGallery", crate::util::quote(&path.to_string_lossy()))
    } else {
        Action::Open(path.to_string_lossy().to_string())
    }
}

pub fn draw(ui: &mut Ui, card: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let slot = d.photos.get(&w.id);
    let resp = ui.interact(card, ui.scope_id().with(("photo", w.id)), egui::Sense::click());
    match slot.and_then(|s| s.tex) {
        Some(t) => {
            // "cover": crop the image to the card's aspect
            let (iw, ih) = (t.w as f32, t.h as f32);
            let (cw, ch) = (card.width(), card.height());
            let s = (cw / iw).max(ch / ih);
            let (uw, uh) = ((cw / s / iw).min(1.0), (ch / s / ih).min(1.0));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(uw, uh));
            egui::Image::new((t.id, card.size())).uv(uv).corner_radius(theme::CARD_RADIUS as u8).paint_at(ui, card);
            // not `hovered`: over the button the picture itself isn't, and the button would go away under the pointer
            if resp.contains_pointer() {
                let b = super::round_button(ui, card.right_top() + vec2(-24.0, 24.0), 15.0, "\u{E72C}", false);
                if b.clicked() { out.push(Action::NextPhoto(w.id)); }
                b.on_hover_text("Next photo");
            }
            if resp.clicked() && let Some(path) = slot.and_then(|s| s.path.as_ref()) { out.push(open(path)); }
        }
        None => {
            let inner = card.shrink(16.0);
            ui.painter().text(inner.left_top(), Align2::LEFT_TOP, ic::PHOTO, theme::font(22.0), p.accent_text);
            let msg = if slot.is_some_and(|s| s.loading) { "Loading…" } else if w.opts.photo_source == PhotoSource::Folder { "No photos in this folder" } else { "Open Cosmos Gallery once to find your photos" };
            ui.painter().text(inner.left_top() + vec2(0.0, 34.0), Align2::LEFT_TOP, super::elide(msg, inner.width() * 2.0, 13.0), theme::font(13.0), p.muted);
            if resp.clicked() { out.push(Action::Settings(Some(w.id))); }
        }
    }
}
