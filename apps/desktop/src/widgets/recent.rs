//! Recent files from Windows' Recent folder (%APPDATA%\Microsoft\Windows\Recent, the list File
//! Explorer's Home uses): newest shortcuts first, resolved to their files on a worker. The folder is
//! watched; a change re-reads the list at most once a minute and only while the widget is visible.

use std::path::PathBuf;

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Interface};

use crate::config::WidgetCfg;
use crate::jobs::{Update, send};
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

#[derive(Clone, Debug)]
pub struct Item { pub name: String, pub path: PathBuf }

pub fn folder() -> Option<PathBuf> { std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent")) }

pub fn icon_key(p: &std::path::Path) -> String { format!("file:{}", p.to_string_lossy().to_lowercase()) }

fn resolve(lnk: &std::path::Path) -> Option<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 520];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        let s = crate::util::from_wide(&buf);
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

/// Read the list (worker thread).
pub fn scan() {
    let Some(dir) = folder() else { return };
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut lnks: Vec<(std::time::SystemTime, PathBuf)> = rd.filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    lnks.sort_by_key(|l| std::cmp::Reverse(l.0));
    let mut out = Vec::new();
    for (_, l) in lnks.into_iter().take(40) {
        if out.len() >= 12 { break; }
        // file targets only (folders are Cosmos Files' business), and only ones that still exist
        let Some(t) = resolve(&l) else { continue };
        if !t.is_file() { continue; }
        out.push(Item { name: t.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), path: t });
    }
    send(Update::Recent(out));
}

/// Show a file in Cosmos Files, else open its folder.
pub fn show_in_folder(path: &std::path::Path) -> Action {
    if crate::util::sibling_exe("GalaxyFiles").is_some() { Action::Sibling("GalaxyFiles", format!("--select {}", crate::util::quote(&path.to_string_lossy()))) }
    else { Action::Open(path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()) }
}

pub fn draw(ui: &mut Ui, r: Rect, _w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    super::header(ui, ic::RECENT, "Recent files");
    let top = r.top() + 26.0;
    if d.recent.is_empty() {
        ui.painter().text(pos2(r.left(), top + 6.0), Align2::LEFT_TOP, "Nothing opened lately", theme::font(13.0), p.muted);
        return;
    }
    let row_h = 34.0;
    let n = (((r.bottom() - top) / row_h).floor() as usize).max(1);
    for (i, it) in d.recent.iter().take(n).enumerate() {
        let row = Rect::from_min_size(pos2(r.left() - 6.0, top + i as f32 * row_h), vec2(r.width() + 12.0, row_h - 2.0));
        let resp = ui.interact(row, ui.scope_id().with(("recent", i)), egui::Sense::click());
        if resp.hovered() { ui.painter().rect_filled(row, 10.0, Color32::from_white_alpha(20)); }
        let ir = Rect::from_center_size(pos2(row.left() + 20.0, row.center().y), vec2(22.0, 22.0));
        if let Some(t) = d.icons.get(&icon_key(&it.path)) { egui::Image::new((t.id, ir.size())).paint_at(ui, ir); }
        ui.painter().text(pos2(row.left() + 40.0, row.center().y), Align2::LEFT_CENTER, super::elide(&it.name, row.width() - 48.0, 13.0), theme::font(13.0), p.text);
        if resp.clicked() { out.push(Action::Open(it.path.to_string_lossy().to_string())); }
        if resp.secondary_clicked() { out.push(show_in_folder(&it.path)); }
        resp.on_hover_text(format!("{}\nRight-click: show in folder", it.path.display()));
    }
}
