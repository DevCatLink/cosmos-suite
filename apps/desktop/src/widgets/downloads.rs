//! Downloads: the newest files in the Downloads folder (or one chosen in the options).

use std::path::{Path, PathBuf};

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::{Action, Data, MONTHS, local_parts, recent};

#[derive(Clone, Debug, PartialEq)]
pub struct Item { pub path: PathBuf, pub name: String, pub size: u64, pub modified_ms: i64 }

/// A scan belongs to a folder, never to the position of a widget in the layout.
#[derive(Default)]
pub struct Cache {
    pub items: std::collections::BTreeMap<PathBuf, Vec<Item>>,
    pub generation: u64,
    pub poll: bool,
}

impl Cache {
    pub fn sync(&mut self, dirs: &std::collections::BTreeSet<PathBuf>) -> bool {
        if self.items.keys().eq(dirs.iter()) { return false; }
        self.generation = self.generation.wrapping_add(1);
        self.items.retain(|dir, _| dirs.contains(dir));
        for dir in dirs { self.items.entry(dir.clone()).or_default(); }
        true
    }

    pub fn slot(&mut self, generation: u64, dir: &Path) -> Option<&mut Vec<Item>> {
        if generation != self.generation { return None; }
        self.items.get_mut(dir)
    }

    fn list(&self, dir: &Path) -> &[Item] {
        self.items.get(dir).map(Vec::as_slice).unwrap_or_default()
    }
}

/// Not finished yet, or not ours to show.
pub fn skip(name: &str) -> bool {
    let l = name.to_lowercase();
    l == "desktop.ini" || l.starts_with('.') || [".crdownload", ".part", ".partial", ".tmp", ".download", ".opdownload"].iter().any(|e| l.ends_with(e))
}

/// The folder in the options if it exists, else the user's Downloads folder.
pub fn folder(opt: &str) -> Option<PathBuf> {
    let o = opt.trim();
    if !o.is_empty() { let p = PathBuf::from(o); return p.is_dir().then_some(p); }
    crate::grid::shell::known_path(&windows::Win32::UI::Shell::FOLDERID_Downloads).filter(|p| p.is_dir())
}

/// The `n` newest files (not folders, not hidden or system), newest first.
pub fn scan(dir: &Path, n: usize) -> Vec<Item> {
    use std::os::windows::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<Item> = rd.filter_map(|e| e.ok()).filter_map(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        if skip(&name) { return None; }
        let m = e.metadata().ok()?;
        if !m.is_file() || m.file_attributes() & 0x6 != 0 { return None; }
        let ms = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
        Some(Item { path: e.path(), name, size: m.len(), modified_ms: ms })
    }).collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.modified_ms));
    v.truncate(n);
    v
}

/// "180 KB", "48 MB", "1.5 GB", "98 GB", "1.8 TB" (binary units, as Windows shows them).
pub fn file_size(bytes: u64) -> String {
    const GIB: f64 = (1u64 << 30) as f64;
    let b = bytes as f64;
    if bytes < 1 << 20 { format!("{} KB", (b / 1024.0).round() as u64) }
    else if b < GIB { format!("{} MB", (b / (1u64 << 20) as f64).round() as u64) }
    else if b < 10.0 * GIB { format!("{:.1} GB", b / GIB) }
    else if b < 1024.0 * GIB { format!("{} GB", (b / GIB).round() as u64) }
    else { format!("{:.1} TB", b / GIB / 1024.0) }
}

pub fn age_parts(secs: i64, days: i64, wd: u32, d: u32, m: u32) -> String {
    let s = secs.max(0);
    if s < 60 { return "just now".into(); }
    if s < 3600 { return format!("{} min ago", s / 60); }
    if days <= 0 || s < 6 * 3600 { return format!("{} h ago", s / 3600); }
    if days == 1 { return "yesterday".into(); }
    if days < 7 { return ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][wd.min(6) as usize].into(); }
    format!("{d} {}", MONTHS[(m.clamp(1, 12) - 1) as usize])
}

pub fn age(now_ms: i64, ms: i64) -> String {
    use crate::widgets::month::{days_from_civil, weekday};
    let (ny, nm, nd, ..) = local_parts(now_ms);
    let (y, m, d, ..) = local_parts(ms);
    let days = days_from_civil(ny as i32, nm as u32, nd as u32) - days_from_civil(y as i32, m as u32, d as u32);
    age_parts((now_ms - ms) / 1000, days, weekday(y as i32, m as u32, d as u32), d as u32, m as u32)
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    super::header(ui, "\u{E896}", "Downloads");
    let top = r.top() + 26.0;
    let Some(dir) = folder(&w.opts.folder) else {
        ui.painter().text(pos2(r.left(), top + 6.0), Align2::LEFT_TOP, "That folder isn't there any more.\nChoose another in the options.", theme::font(13.0), p.muted);
        return;
    };
    let items = d.downloads.list(&dir);
    if items.is_empty() {
        ui.painter().text(pos2(r.left(), top + 6.0), Align2::LEFT_TOP, "Nothing downloaded yet", theme::font(13.0), p.muted);
        return;
    }
    let now = crate::util::now_ms();
    let row_h = 38.0;
    let n = (((r.bottom() - top) / row_h).floor() as usize).max(1);
    for (i, it) in items.iter().take(n).enumerate() {
        let row = Rect::from_min_size(pos2(r.left() - 6.0, top + i as f32 * row_h), vec2(r.width() + 12.0, row_h - 2.0));
        let resp = ui.interact(row, ui.scope_id().with(("download", i)), egui::Sense::click());
        if resp.hovered() { ui.painter().rect_filled(row, 10.0, Color32::from_white_alpha(20)); }
        let ir = Rect::from_center_size(pos2(row.left() + 20.0, row.center().y), vec2(24.0, 24.0));
        if let Some(t) = d.icons.get(&recent::icon_key(&it.path)) { egui::Image::new((t.id, ir.size())).paint_at(ui, ir); }
        let fresh = now - it.modified_ms < 10 * 60_000;
        let meta = format!("{} · {}", file_size(it.size), age(now, it.modified_ms));
        let x = row.left() + 42.0;
        ui.painter().text(pos2(x, row.top() + 3.0), Align2::LEFT_TOP, super::elide(&it.name, row.right() - x - 8.0, 13.0), theme::font(13.0), p.text);
        ui.painter().text(pos2(x, row.top() + 20.0), Align2::LEFT_TOP, meta, theme::font(11.0), if fresh { theme::GOOD } else { p.muted });
        if resp.clicked() { out.push(Action::Open(it.path.to_string_lossy().to_string())); }
        if resp.secondary_clicked() { out.push(recent::show_in_folder(&it.path)); }
        resp.on_hover_text(format!("{}\nRight-click: show in folder", it.path.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn skips_partial_downloads_and_desktop_ini() {
        for n in ["a.crdownload", "b.PART", "c.partial", "d.tmp", "e.download", "desktop.ini", "Desktop.ini", ".hidden"] { assert!(skip(n), "{n}"); }
        for n in ["a.zip", "Rechnung.pdf", "setup.exe", "notes"] { assert!(!skip(n), "{n}"); }
    }

    #[test]
    fn scans_files_newest_first() {
        let dir = std::env::temp_dir().join(format!("cosmos-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let base = SystemTime::now() - Duration::from_secs(3600);
        for (i, n) in ["old.txt", "mid.zip", "new.pdf", "half.crdownload"].iter().enumerate() {
            let f = std::fs::File::create(dir.join(n)).unwrap();
            std::io::Write::write_all(&mut &f, &vec![0u8; 10 * (i + 1)]).unwrap();
            f.set_modified(base + Duration::from_secs(60 * i as u64)).unwrap();
        }
        let v = scan(&dir, 10);
        let names: Vec<&str> = v.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["new.pdf", "mid.zip", "old.txt"]);
        assert_eq!(v[0].size, 30);
        assert_eq!(scan(&dir, 2).len(), 2);
        assert!(scan(&dir.join("missing"), 5).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_sizes() {
        assert_eq!(file_size(0), "0 KB");
        assert_eq!(file_size(184_000), "180 KB");
        assert_eq!(file_size(120 << 20), "120 MB");
        assert_eq!(file_size(3 << 30), "3.0 GB");
    }

    #[test]
    fn ages() {
        assert_eq!(age_parts(20, 0, 3, 24, 12), "just now");
        assert_eq!(age_parts(12 * 60, 0, 3, 24, 12), "12 min ago");
        assert_eq!(age_parts(2 * 3600 + 100, 0, 3, 24, 12), "2 h ago");
        assert_eq!(age_parts(3 * 3600, 1, 2, 23, 12), "3 h ago", "late last night still counts in hours");
        assert_eq!(age_parts(20 * 3600, 1, 2, 23, 12), "yesterday");
        assert_eq!(age_parts(50 * 3600, 2, 1, 22, 12), "Tue");
        assert_eq!(age_parts(30 * 86400, 30, 3, 24, 11), "24 Nov");
        assert_eq!(age_parts(-50, 0, 3, 24, 12), "just now", "clock skew");
    }

    #[test]
    fn folders_are_independent_and_late_scans_are_ignored() {
        let (a, b) = (PathBuf::from("a"), PathBuf::from("b"));
        let mut cache = Cache::default();
        cache.sync(&[a.clone(), b.clone()].into());
        let old = cache.generation;
        for dir in [&a, &b] {
            cache.slot(old, dir).unwrap().push(Item {
                path: dir.join("same.txt"), name: "same.txt".into(), size: 1, modified_ms: 0,
            });
        }
        assert_eq!(cache.list(&a)[0].path, a.join("same.txt"));
        assert_eq!(cache.list(&b)[0].path, b.join("same.txt"));
        cache.sync(&[b.clone()].into());
        assert!(cache.list(&a).is_empty());
        assert_eq!(cache.list(&b).len(), 1);
        cache.sync(&[a.clone(), b.clone()].into());
        assert!(cache.slot(old, &a).is_none());
        assert!(cache.list(&a).is_empty());
    }

    #[test]
    fn snapshot() {
        let mut data = crate::widgets::Data::default();
        let now = crate::util::now_ms();
        let dl = folder("").unwrap();
        *data.downloads.items.entry(dl.clone()).or_default() = [("Rechnung-2026-12.pdf", 184_000u64, 4), ("cosmos-suite-0.5.zip", 48 << 20, 95), ("photo-beach.jpg", 3 << 20, 1500), ("setup.exe", 120 << 20, 40 * 60 * 24 * 3)]
            .iter().map(|(n, s, min)| Item { path: dl.join(n), name: n.to_string(), size: *s, modified_ms: now - *min as i64 * 60_000 }).collect();
        let mut c = crate::snapshot::cfg(crate::config::Kind::Downloads, 4, 3);
        let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut data);
        crate::snapshot::save("downloads-4x3", iw, ih, &img);
    }

    #[test]
    fn default_folder_exists() {
        assert!(folder("").is_some_and(|p| p.is_dir()));
        assert_eq!(folder("Z:\\nowhere\\x"), None);
    }
}
