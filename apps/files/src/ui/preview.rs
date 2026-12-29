//! Preview pane: picture (images, PDF first page, video poster frame), highlighted text/code,
//! folder counts, file details, and buttons into the sibling Cosmos Suite apps.

use std::path::Path;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, RichText, Sense, Ui, vec2};

use super::*;
use crate::app::App;
use crate::fs::Kind;
use crate::fs::size::{Sizer, State};
use crate::preview::Content;

pub fn ui(ui: &mut Ui, app: &mut App) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 26, glass(bg(2), app));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(16.0)).layout(egui::Layout::top_down(egui::Align::Min)));
    let Some(pv) = &app.preview else {
        ui.vertical_centered(|ui| {
            ui.add_space(rect.height() * 0.3);
            ui.label(RichText::new(ic::PREVIEW).size(30.0).color(MUTED));
            ui.add_space(8.0);
            ui.label(RichText::new("Select a file to preview it").color(MUTED));
        });
        return;
    };
    let path = pv.path.clone();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    ui.add(egui::Label::new(bold(name, 17.0)).truncate());
    ui.add_space(8.0);
    let w = ui.available_width();
    let kind = crate::app::kind_of_path(&path);
    let is_dir = matches!(pv.content, Some(Content::Folder { .. }));
    match (&pv.content, &pv.tex) {
        (None, _) => { let (r, _) = ui.allocate_exact_size(vec2(w, 160.0), Sense::hover()); spinner(&ui, r.center(), 12.0); }
        (Some(Content::Text { truncated, .. }), _) => {
            if let Some(job) = &pv.job {
                let h = (ui.available_height() - 170.0).max(120.0);
                egui::Frame::new().fill(bg(1)).corner_radius(16).inner_margin(12).show(&mut ui, |ui| {
                    egui::ScrollArea::both().id_salt("pv_text").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                        ui.add(egui::Label::new(job.clone()).extend());
                    });
                });
                if *truncated { ui.label(RichText::new("Showing the first 256 KB").size(11.5).color(MUTED)); }
            }
        }
        (Some(Content::Folder { files, folders, more }), _) => {
            let (r, _) = ui.allocate_exact_size(vec2(w, 112.0), Sense::hover());
            super::glyphs::folder(ui.painter(), Rect::from_center_size(r.center(), vec2(96.0, 96.0)), 1.0);
            ui.add_space(8.0);
            let plus = if *more { "+" } else { "" };
            card_line(&mut ui, ic::FOLDER, &format!("{folders}{plus} folders · {files}{plus} files"));
        }
        (Some(Content::Nothing), _) => {
            // the type's glyph, big, so the pane never looks empty
            let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            let ext = path.file_name().and_then(|n| crate::fs::archive::shown_ext(&n.to_string_lossy())).unwrap_or(&ext);
            let (r, _) = ui.allocate_exact_size(vec2(w, 120.0), Sense::hover());
            super::glyphs::file(ui.painter(), Rect::from_center_size(r.center(), vec2(104.0, 104.0)), ext, 1.0);
            ui.add_space(8.0);
            card_line(&mut ui, ic::PREVIEW, "No preview for this file");
        }
        (Some(_), Some(tex)) => {
            let size = tex.resolution_vec2();
            let max_h = 280.0f32.min(ui.available_height() - 180.0).max(120.0);
            let sc = (w / size.x).min(max_h / size.y).min(2.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, size.y * sc), Sense::hover());
            let ir = egui::Rect::from_center_size(r.center(), size * sc);
            egui::Image::new((tex.id(), size)).corner_radius(16).paint_at(&ui, ir);
            if kind == Kind::Video { super::glyphs::play_badge(ui.painter(), ir.center(), 22.0); }
        }
        (Some(_), None) => card_line(&mut ui, ic::PREVIEW, "No preview for this file"),
    }
    ui.add_space(16.0);
    // details
    // size and date come from the listing (no disk access on the UI thread)
    let entry = { let p = app.pane(); p.selected().first().map(|&i| p.shown()[i as usize].clone()) };
    let mut facts: Vec<(String, String)> = Vec::new();
    match &pv.content {
        Some(Content::Image { w, h, .. }) => facts.push(("Dimensions".into(), format!("{w} × {h}"))),
        Some(Content::Pdf { pages, .. }) => facts.push(("Pages".into(), pages.to_string())),
        Some(Content::Video { secs, .. }) if *secs > 0.0 => facts.push(("Length".into(), duration(*secs))),
        _ => {}
    }
    if let Some(e) = &entry {
        if !is_dir && !e.is_dir() { facts.push(("Size".into(), crate::fs::size_label(e.size))); }
        facts.push(("Type".into(), app.icons.type_name(e)));
        facts.push(("Modified".into(), crate::fs::date_label(e.mtime)));
    }
    // a folder's size is counted in the background
    let size = app.sizer.as_ref().filter(|s| s.path == path).map(|s| s.totals());
    if let Some(t) = size {
        let n = |n: u64, what: &str| format!("{} {what}{}", crate::fs::grouped(n), if n == 1 { "" } else { "s" });
        let s = crate::fs::size_label(t.bytes);
        facts.insert(0, ("Size".into(), match t.state { State::Done => s, State::Counting => format!("{s} so far…"), State::Stopped => format!("at least {s}") }));
        facts.insert(1, ("Contents".into(), format!("{}, {}", n(t.files, "file"), n(t.folders, "folder"))));
        if t.online > 0 { facts.push(("Only online".into(), crate::fs::size_label(t.online))); }
        if t.unread > 0 && t.state != State::Counting { facts.push(("Left out".into(), format!("{} (locked or only online)", n(t.unread, "folder")))); }
    }
    // the folder is only news for search results (otherwise the address bar shows it)
    if app.pane().search.is_some() { facts.push(("Folder".into(), path.parent().map(|p| p.display().to_string()).unwrap_or_default())); }
    egui::Grid::new("facts").num_columns(2).spacing(vec2(12.0, 8.0)).show(&mut ui, |ui| {
        for (k, v) in facts {
            ui.label(RichText::new(k).size(12.0).color(MUTED));
            ui.add(egui::Label::new(RichText::new(v).size(12.5)).truncate());
            ui.end_row();
        }
    });
    if entry.as_ref().is_some_and(|e| e.is_dir()) && app.pane().archive.is_none() {
        ui.add_space(12.0);
        match size.map(|t| t.state) {
            Some(State::Counting) => if chip(&mut ui, "Stop counting", false).clicked() && let Some(s) = &app.sizer { s.stop(); },
            Some(State::Done) => {}
            // a network folder, or stopped (one that is only online isn't offered: counting would fetch it)
            _ => if entry.as_ref().is_some_and(|e| e.attrs & crate::fs::size::RECALL == 0) && chip(&mut ui, "Count the size", false).clicked() {
                app.sizer = Some(Sizer::start(path.clone(), std::time::Duration::ZERO));
            },
        }
    }
    ui.add_space(12.0);
    summary(&mut ui, app);
    // open in the sibling apps
    let arg = vec![path.display().to_string()];
    ui.horizontal_wrapped(|ui| {
        if !is_dir && accent_pill(ui, "  Open  ").clicked() { app.run("open"); }
        let real = app.pane().archive.is_none();
        let installed = |stem: &str| real && crate::shell::installed(stem);
        match kind {
            Kind::Video => if installed("GalaxyGallery") && chip(ui, "Play in Cosmos Gallery", false).clicked() { app.launch("GalaxyGallery", arg.clone()); },
            Kind::Image | Kind::Raw => {
                if installed("GalaxyGallery") && chip(ui, "Cosmos Gallery", false).clicked() { app.launch("GalaxyGallery", arg.clone()); }
                if installed("GalaxyPhoto") && chip(ui, "Edit in Cosmos Photo", false).clicked() { app.launch("GalaxyPhoto", arg.clone()); }
            }
            _ => {}
        }
    });
}

/// PDF summary from Cosmos Index (instant first, "Better summary" for the LLM one).
fn summary(ui: &mut Ui, app: &mut App) {
    let Some(pv) = &mut app.preview else { return };
    if pv.summary_rx.is_none() && pv.summary.is_none() && !pv.summary_failed { return; }
    let mut better = false;
    egui::Frame::new().fill(bg(3)).corner_radius(20).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("\u{E8BD}").color(accent_text()));
            ui.label(bold("Summary", 13.5));
            if let Some(s) = &pv.summary { ui.label(RichText::new(format!("· {}", s.source)).size(12.0).color(MUTED)); }
        });
        ui.add_space(4.0);
        match (&pv.summary, pv.summary_rx.is_some()) {
            (Some(s), loading) => {
                egui::ScrollArea::vertical().id_salt("summary").max_height(160.0).show(ui, |ui| { ui.label(RichText::new(&s.text).size(12.5)); });
                // (the page count is already in the facts above)
                if loading { ui.label(RichText::new("Writing a better summary on this device…").size(11.5).color(accent_text())); }
                else if !pv.summary_better && s.quick { ui.add_space(4.0); better = chip(ui, "Better summary", false).clicked(); }
            }
            (None, true) => { ui.label(RichText::new("Summarizing…").size(12.0).color(MUTED)); }
            (None, false) => { ui.label(RichText::new("Cosmos Index couldn't summarize this PDF.").size(12.0).color(MUTED)); }
        }
    });
    ui.add_space(16.0);
    if better {
        pv.summary_better = true;
        pv.summary_rx = Some(crate::index::summary(pv.path.clone(), true));
    }
}

fn card_line(ui: &mut Ui, icon: &str, text: &str) {
    egui::Frame::new().fill(bg(3)).corner_radius(20).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon).size(16.0).color(accent_text()));
            ui.label(RichText::new(text).size(13.0));
        });
    });
}

fn duration(s: f64) -> String {
    let s = s.round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

// ---------------------------------------------------------------- simple highlighting

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait", "match", "if", "else", "for", "while", "loop", "return",
    "break", "continue", "in", "as", "const", "static", "self", "Self", "true", "false", "None", "Some", "Ok", "Err", "async", "await",
    "function", "var", "class", "def", "import", "from", "export", "default", "new", "this", "null", "undefined", "void", "int", "float",
    "double", "char", "bool", "string", "public", "private", "protected", "namespace", "using", "include", "define", "typedef", "switch",
    "case", "try", "catch", "throw", "finally", "lambda", "yield", "with", "pass", "elif", "not", "and", "or", "is", "end", "then", "local",
    "where", "type", "interface", "extends", "implements", "package", "func", "go", "defer", "SELECT", "FROM", "WHERE", "INSERT", "UPDATE",
];

/// Comments, strings, numbers and keywords coloured; good enough for code at a glance.
pub fn highlight(text: &str, path: &Path) -> LayoutJob {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let hash_comments = matches!(ext.as_str(), "py" | "sh" | "bash" | "ps1" | "psm1" | "toml" | "yaml" | "yml" | "rb" | "ini" | "cfg" | "conf" | "gitignore" | "properties");
    let plain = matches!(ext.as_str(), "txt" | "log" | "md" | "markdown" | "csv" | "tsv" | "srt" | "vtt" | "");
    let font = FontId::monospace(12.0);
    let fmt = |c: Color32| TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let (c_text, c_kw, c_str, c_com, c_num) = (Color32::from_rgb(226, 227, 232), accent_text(), Color32::from_rgb(245, 192, 122), Color32::from_rgb(110, 112, 121), Color32::from_rgb(200, 162, 255));
    let mut job = LayoutJob::default();
    // cap the laid-out size: a preview doesn't need more than ~2,000 lines
    let text: String = text.lines().take(2000).collect::<Vec<_>>().join("\n");
    if plain { job.append(&text, 0.0, fmt(c_text)); return job; }
    let b = text.as_bytes();
    let mut i = 0;
    let mut plain_start = 0;
    let flush = |job: &mut LayoutJob, s: usize, e: usize| if e > s { job.append(&text[s..e], 0.0, fmt(c_text)); };
    while i < b.len() {
        let c = b[i];
        let (end, color) = if (c == b'/' && b.get(i + 1) == Some(&b'/')) || (hash_comments && c == b'#') || (c == b'-' && b.get(i + 1) == Some(&b'-') && ext == "sql") {
            (text[i..].find('\n').map(|n| i + n).unwrap_or(b.len()), c_com)
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            (text[i + 2..].find("*/").map(|n| i + n + 4).unwrap_or(b.len()), c_com)
        } else if c == b'"' || c == b'\'' || c == b'`' {
            let mut j = i + 1;
            while j < b.len() && b[j] != c && b[j] != b'\n' { if b[j] == b'\\' { j += 1; } j += 1; }
            ((j + 1).min(b.len()), c_str)
        } else if c.is_ascii_digit() && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b'_') { j += 1; }
            (j, c_num)
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') { j += 1; }
            if KEYWORDS.contains(&&text[i..j]) { (j, c_kw) } else { i = j; continue; }
        } else {
            i += 1;
            // keep multi-byte characters whole
            while i < b.len() && !text.is_char_boundary(i) { i += 1; }
            continue;
        };
        flush(&mut job, plain_start, i);
        let end = end.max(i + 1).min(b.len());
        let mut e = end;
        while e < b.len() && !text.is_char_boundary(e) { e += 1; }
        job.append(&text[i..e], 0.0, fmt(color));
        i = e;
        plain_start = e;
    }
    flush(&mut job, plain_start, b.len());
    job
}
