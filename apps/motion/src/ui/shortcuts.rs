//! Keyboard shortcut dispatch (After Effects defaults, see keymap.rs) and Windows file dialogs.

use std::path::PathBuf;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, w};

use crate::app::{App, Dialog, Res, Tool};
use crate::model::*;

pub fn handle(ctx: &egui::Context, app: &mut App) {
    if ctx.egui_wants_keyboard_input() || app.key_listen.is_some() || app.dialog.is_some() || app.picker.is_some() { return; }
    for action in app.keymap.triggered(ctx) { run(action, app); }
}

/// Run a shortcut action by id (see keymap::ACTIONS).
pub fn run(action: &str, app: &mut App) {
    match action {
        "tool_select" => app.tool = Tool::Select,
        "tool_hand" => app.tool = Tool::Hand,
        "tool_anchor" => app.tool = Tool::Anchor,
        "tool_shape" => {
            if app.tool == Tool::Shape {
                let i = ShapeKind::ALL.iter().position(|k| *k == app.shape_kind).unwrap_or(0);
                app.shape_kind = ShapeKind::ALL[(i + 1) % ShapeKind::ALL.len()];
                app.status = format!("Shape tool: {}", app.shape_kind.name());
            }
            app.tool = Tool::Shape;
        }
        "tool_pen" => { app.tool = Tool::Pen; app.pen = None; }
        "tool_text" => app.tool = Tool::Text,
        "play" => app.toggle_play(),
        "ram_preview" => app.ram_preview(),
        "prev_frame" => app.step(-1.0),
        "next_frame" => app.step(1.0),
        "back_10" => app.step(-10.0),
        "fwd_10" => app.step(10.0),
        "go_start" => { app.stop(); app.seek(0.0); }
        "go_end" => { app.stop(); let d = app.comp().duration; app.seek(d); }
        "prev_key" => app.jump_key(false),
        "next_key" => app.jump_key(true),
        "work_start" => { let t = app.time; let c = app.comp_mut(); c.work[0] = t.min(c.work[1] - c.frame()).max(0.0); }
        "work_end" => { let t = app.time; let c = app.comp_mut(); c.work[1] = (t + c.frame()).max(c.work[0] + c.frame()).min(c.duration); }
        "reveal_pos" => app.reveal_props("pos"),
        "reveal_scale" => app.reveal_props("scale"),
        "reveal_rot" => app.reveal_props("rot"),
        "reveal_opacity" => app.reveal_props("opacity"),
        "reveal_anchor" => app.reveal_props("anchor"),
        "reveal_keys" => app.reveal_props("keys"),
        "reveal_masks" => app.reveal_props("masks"),
        "reveal_fx" => app.reveal_props("fx"),
        "graph" => app.tl.graph = !app.tl.graph,
        "snapping" => { app.tl.snapping = !app.tl.snapping; app.status = format!("Snapping {}", if app.tl.snapping { "on" } else { "off" }); }
        "tl_zoom_in" => app.tl.px_per_sec = (app.tl.px_per_sec * 1.4).min(4000.0),
        "tl_zoom_out" => app.tl.px_per_sec = (app.tl.px_per_sec / 1.4).max(4.0),
        "easy_ease" => app.ease(true, true),
        "ease_in" => app.ease(true, false),
        "ease_out" => app.ease(false, true),
        "hold" => app.toggle_hold(),
        "linear" => app.set_interp(Interp::Linear),
        "duplicate" => app.duplicate(),
        "split" => app.split(),
        "delete" => app.delete(),
        "trim_in" => app.trim(true, false),
        "trim_out" => app.trim(false, false),
        "move_in" => app.trim(true, true),
        "move_out" => app.trim(false, true),
        "precompose" => app.precompose(),
        "new_solid" => app.dialog = Some(Dialog::Solid { name: "Solid".into(), color: [0.549, 0.424, 1.0, 1.0] }),
        "new_null" => { app.new_null(); }
        "new_adjust" => { app.new_adjustment(); }
        "nudge_left" => app.nudge(-1.0, 0.0),
        "nudge_right" => app.nudge(1.0, 0.0),
        "nudge_up" => app.nudge(0.0, -1.0),
        "nudge_down" => app.nudge(0.0, 1.0),
        "nudge_left10" => app.nudge(-10.0, 0.0),
        "nudge_right10" => app.nudge(10.0, 0.0),
        "nudge_up10" => app.nudge(0.0, -10.0),
        "nudge_down10" => app.nudge(0.0, 10.0),
        "select_all" => app.select_all(),
        "deselect" => { app.sel.clear(); app.keysel.clear(); }
        "copy" => app.copy(),
        "cut" => { app.copy(); app.delete(); }
        "paste" => app.paste(),
        "undo" => app.undo(),
        "redo" => app.redo(),
        "new_comp" => app.dialog = Some(super::dialogs::comp_dialog(app, None)),
        "comp_settings" => { let id = app.comp_id; app.dialog = Some(super::dialogs::comp_dialog(app, Some(id))); }
        "render_queue" => app.add_to_queue(false),
        "res_full" => { app.view.res = Res::Full; app.frame_dirty = true; }
        "res_half" => { app.view.res = Res::Half; app.frame_dirty = true; }
        "res_quarter" => { app.view.res = Res::Quarter; app.frame_dirty = true; }
        "fit" => { app.view.zoom = None; app.view.pan = egui::Vec2::ZERO; }
        "zoom_in" => app.view.zoom = Some((app.view.zoom.unwrap_or(0.5) * 1.25).min(16.0)),
        "zoom_out" => app.view.zoom = Some((app.view.zoom.unwrap_or(0.5) / 1.25).max(0.05)),
        "transparency" => { app.view.checker = !app.view.checker; app.frame_dirty = true; }
        "guides" => app.view.guides = !app.view.guides,
        "perf_hud" => app.perf_hud = !app.perf_hud,
        "import" => app.picker = Some(galaxy_picker::Picker::open(galaxy_picker::Filter::All, true)),
        "open" => open(app),
        "save" => save(app, false),
        "save_as" => save(app, true),
        "settings" => app.settings_open = !app.settings_open,
        _ => {}
    }
}

pub fn save(app: &mut App, save_as: bool) {
    let path = match (&app.project_path, save_as) {
        (Some(p), false) => Some(p.clone()),
        _ => save_dialog(&format!("{}.galaxymotion", app.proj.name)),
    };
    if let Some(p) = path { app.save(p); }
}

/// Ctrl+O / More → Open: asks to save unsaved changes first.
pub fn open(app: &mut App) { app.pending_open = None; app.pending_copy = false; app.request(crate::app::AfterSave::Open); }

pub fn open_dialog() -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let specs = [COMDLG_FILTERSPEC { pszName: w!("Cosmos Motion project"), pszSpec: w!("*.galaxymotion") }];
        let _ = d.SetFileTypes(&specs);
        d.Show(None).ok()?;
        result_path(&d.GetResult().ok()?)
    }
}

/// Music and other files with only sound (the media window shows photos and videos).
pub fn import_sound(app: &mut App) {
    let files = pick_sounds().unwrap_or_default();
    if !files.is_empty() { app.import(files, false); app.focus_tab(crate::ui::Tab::Project); }
}

fn pick_sounds() -> Option<Vec<PathBuf>> {
    let all: Vec<String> = crate::media::SOUND_EXT.iter().map(|e| format!("*.{e}")).collect();
    let all = HSTRING::from(all.join(";"));
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Sound"), pszSpec: windows::core::PCWSTR(all.as_ptr()) }]);
        d.SetOptions(d.GetOptions().ok()? | FOS_ALLOWMULTISELECT).ok()?;
        d.Show(None).ok()?;
        let r = d.GetResults().ok()?;
        Some((0..r.GetCount().ok()?).filter_map(|i| result_path(&r.GetItemAt(i).ok()?)).collect())
    }
}

/// Where is this file now?
pub fn find_file(name: &str) -> Option<PathBuf> {
    let name = HSTRING::from(name);
    let name = windows::core::PCWSTR(name.as_ptr());
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: name, pszSpec: name }, COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") }]);
        d.Show(None).ok()?;
        result_path(&d.GetResult().ok()?)
    }
}

unsafe fn result_path(it: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let p = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

pub fn pick_folder() -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let o = d.GetOptions().ok()?;
        d.SetOptions(o | FOS_PICKFOLDERS).ok()?;
        d.Show(None).ok()?;
        result_path(&d.GetResult().ok()?)
    }
}

fn save_dialog(name: &str) -> Option<PathBuf> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let specs = [COMDLG_FILTERSPEC { pszName: w!("Cosmos Motion project"), pszSpec: w!("*.galaxymotion") }];
        let _ = d.SetFileTypes(&specs);
        let _ = d.SetDefaultExtension(w!("galaxymotion"));
        let _ = d.SetFileName(&HSTRING::from(name));
        d.Show(None).ok()?;
        result_path(&d.GetResult().ok()?)
    }
}
