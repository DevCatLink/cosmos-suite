//! DaVinci Resolve-style keyboard shortcuts and Windows file dialogs.

use std::path::PathBuf;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::app::{App, Leave, Tab, Tool};
use crate::model::FadeKind;

pub fn handle(ctx: &egui::Context, app: &mut App) {
    // Shortcuts work everywhere except while typing (project name, Inspector numbers, search),
    // recording a new shortcut, or navigating the keyframe menu (it uses Up/Down/Enter itself).
    if ctx.text_edit_focused() || app.key_listen.is_some() || app.menu_open() { return; }
    // a drag holds on to the clips and tracks it started with: nothing may replace them under it
    let dragging = ctx.input(|i| i.pointer.any_down());
    for action in app.keymap.triggered(ctx) {
        if dragging && matches!(action, "undo" | "redo" | "delete" | "ripple_delete" | "split" | "open" | "overwrite" | "append" | "save_as" | "cut" | "paste" | "paste_attributes" | "marker") { continue; }
        run(action, app);
    }
}

/// Run a shortcut action by id (see keymap::ACTIONS).
pub fn run(action: &str, app: &mut App) {
    match action {
        "play_pause" => app.toggle_play(),
        "stop" => app.stop(),
        "forward" => { let s = if app.playing && app.speed > 0.0 { (app.speed * 2.0).min(8.0) } else { 1.0 }; app.play(s); }
        "reverse" => { let s = if app.playing && app.speed < 0.0 { (app.speed * 2.0).max(-8.0) } else { -1.0 }; app.play(s); }
        "prev_frame" => app.step_frames(-1.0),
        "next_frame" => app.step_frames(1.0),
        "back_1s" => app.step_frames(-app.proj.fps.round()),
        "fwd_1s" => app.step_frames(app.proj.fps.round()),
        "prev_edit" => app.jump_edit(false),
        "next_edit" => app.jump_edit(true),
        "go_start" => { app.stop(); app.seek(0.0); }
        "go_end" => { app.stop(); app.seek(app.proj.end()); }
        "mark_in" => app.mark.0 = Some(app.playhead),
        "mark_out" => app.mark.1 = Some(app.playhead),
        "tool_select" => app.tool = Tool::Select,
        "tool_trim" => app.tool = Tool::Trim,
        "tool_blade" => app.tool = Tool::Blade,
        "split" => app.split(),
        "snapping" => app.snapping = !app.snapping,
        "linked" => app.linked = !app.linked,
        // with keyframes selected on the timeline, Delete / Backspace remove those instead of clips
        "ripple_delete" | "delete" if !app.kf_sel.is_empty() => app.kf_delete_selected(),
        "ripple_delete" => app.delete_selected(true),
        "delete" => app.delete_selected(false),
        "keyframe" => app.kf_toggle(),
        "next_key" => app.kf_jump(true),
        "prev_key" => app.kf_jump(false),
        "enable" => app.toggle_enable(),
        "dissolve" => { for id in app.sel.clone() { app.add_transition(id, FadeKind::Dissolve, None); } }
        "select_all" => app.sel = app.proj.clips.iter().map(|c| c.id).collect(),
        "deselect" => { app.sel.clear(); app.kf_sel.clear(); }
        "copy" => app.copy(),
        "cut" => app.cut(),
        "paste" => app.paste(),
        "paste_attributes" => app.ask_attributes(),
        "marker" => app.marker_wanted = true, // the timeline knows where the menu goes
        "prev_marker" => app.jump_marker(false),
        "next_marker" => app.jump_marker(true),
        "undo" => app.undo(),
        "redo" => app.redo(),
        "overwrite" | "append" => {
            // overwrite at the playhead / append at the end, using the newest media
            if let Some(mi) = app.lib.items.iter().rposition(|m| m.ready) {
                app.snapshot();
                let t = if action == "append" { app.proj.end() } else { app.playhead };
                if let Some(id) = app.place_media(mi, t, None, None) { app.sel = vec![id]; } else { app.hist.cancel_last(); }
            }
        }
        "skim" => app.toggle_skim(),
        "fit" => app.fit_request = true,
        "zoom_in" => app.px_per_sec = (app.px_per_sec * 1.4).min(1200.0),
        "zoom_out" => app.px_per_sec = (app.px_per_sec / 1.4).max(2.0),
        "page_media" => app.focus_tab(Tab::Library),
        "page_edit" => app.focus_tab(Tab::Timeline),
        "page_deliver" => app.focus_tab(Tab::Deliver),
        "perf_hud" => app.perf_hud = !app.perf_hud,
        "settings" => app.settings_open = !app.settings_open,
        "import" => { let p = pick_files(); app.import_paths(p); }
        "open" => open(app),
        "save" => save(app, false),
        "save_as" => save(app, true),
        _ => {}
    }
}

pub fn save(app: &mut App, save_as: bool) {
    let path = match (&app.project_path, save_as) {
        (Some(p), false) => Some(p.clone()),
        _ => save_dialog(&format!("{}.galaxyvideo", app.proj.name)),
    };
    if let Some(p) = path { app.save(p); }
}

/// Main window handle, so Windows dialogs are owned by it (modal, always in front of it).
pub static OWNER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn owner() -> windows::Win32::Foundation::HWND {
    windows::Win32::Foundation::HWND(OWNER.load(std::sync::atomic::Ordering::Relaxed) as *mut _)
}

pub fn open(app: &mut App) {
    if let Some(p) = pick(false, &[(w!("Cosmos Studio project"), w!("*.galaxyvideo;*.splice"))]).into_iter().next() { app.leave(Leave::Open { path: p, same_view: false }); }
}

pub fn pick_files() -> Vec<PathBuf> {
    pick(true, &[
        (w!("Video, audio and images"), w!("*.mp4;*.mov;*.m4v;*.mkv;*.avi;*.wmv;*.3gp;*.webm;*.mp3;*.m4a;*.wav;*.aac;*.flac;*.wma;*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.heic;*.webp;*.tif;*.tiff")),
        (w!("All files"), w!("*.*")),
    ])
}

/// Where is this file now?
pub fn find_file(name: &str) -> Option<PathBuf> {
    let name = windows::core::HSTRING::from(name);
    pick(false, &[(PCWSTR(name.as_ptr()), PCWSTR(name.as_ptr())), (w!("All files"), w!("*.*"))]).into_iter().next()
}

fn pick(multi: bool, filters: &[(PCWSTR, PCWSTR)]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        let specs: Vec<COMDLG_FILTERSPEC> = filters.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: *n, pszSpec: *s }).collect();
        let _ = d.SetFileTypes(&specs);
        if multi && let Ok(o) = d.GetOptions() { let _ = d.SetOptions(o | FOS_ALLOWMULTISELECT); }
        if show(&d).is_err() { return out; }
        if let Ok(items) = d.GetResults() {
            for i in 0..items.GetCount().unwrap_or(0) {
                if let Ok(it) = items.GetItemAt(i)
                    && let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        out.push(PathBuf::from(p.to_string().unwrap_or_default()));
                        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                    }
            }
        }
    }
    out
}

pub fn pick_folder() -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let o = d.GetOptions().ok()?;
        d.SetOptions(o | FOS_PICKFOLDERS).ok()?;
        show(&d).ok()?;
        let it = d.GetResult().ok()?;
        let p = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Open a file dialog over the window; waiting for the answer is no freeze (hang.rs).
fn show(d: &IFileDialog) -> windows::core::Result<()> {
    let was = crate::hang::at(crate::hang::At::Dialog);
    let r = unsafe { d.Show(Some(owner())) };
    // a frame can run behind the dialog and end the watch on this one, which is fine
    crate::hang::back(was);
    r
}

fn save_dialog(name: &str) -> Option<PathBuf> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let specs = [COMDLG_FILTERSPEC { pszName: w!("Cosmos Studio project"), pszSpec: w!("*.galaxyvideo") }];
        let _ = d.SetFileTypes(&specs);
        let _ = d.SetDefaultExtension(w!("galaxyvideo"));
        let _ = d.SetFileName(&HSTRING::from(name));
        show(&d).ok()?;
        let it = d.GetResult().ok()?;
        let p = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}
