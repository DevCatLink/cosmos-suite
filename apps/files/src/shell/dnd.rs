//! OLE drag & drop with every other app.
//! - In: our IDropTarget accepts files (CF_HDROP) from Explorer, the desktop, mail… and drops them on
//!   the folder under the pointer (a folder row/tile, a sidebar place, a pane's background, or the
//!   Recycle Bin). Windows' drag images are shown through IDropTargetHelper.
//! - Out: once an internal drag leaves our window it becomes a real shell drag (SHDoDragDrop with the
//!   shell's own data object), so files can be dropped into Explorer, the desktop, mail and chat.
//!
//! Drops are executed by the UI thread through IFileOperation (Undo, conflict dialog). We report
//! DROPEFFECT_COPY to the drag source even when we move, so a source never deletes its originals
//! itself (our move runs asynchronously; a source-side delete could race it).

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows::core::{Ref, implement};

/// Where a drop goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Target { Folder(PathBuf), RecycleBin, /** the sidebar's Pinned section */ Pin }

/// What a drop does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How { Move, Copy, Link }

/// Drop zones of the last frame, in egui points (the UI rewrites the list every frame).
pub static ZONES: Mutex<Vec<(egui::Rect, Target)>> = Mutex::new(Vec::new());
/// egui points per pixel (f32 bits), for converting OLE screen coordinates.
pub static PPP: AtomicU32 = AtomicU32::new(0x3F80_0000);

pub struct Dropped { pub paths: Vec<PathBuf>, pub target: Target, pub how: How, /** dragged with the right button: ask what to do */ pub ask: bool }

#[derive(Default)]
pub struct Hover { pub pos: Option<egui::Pos2>, pub target: Option<Target> }

/// What is being dragged over us right now (UI highlights the target) and finished drops.
pub static HOVER: Mutex<Hover> = Mutex::new(Hover { pos: None, target: None });
pub static DROPPED: Mutex<Vec<Dropped>> = Mutex::new(Vec::new());

thread_local! {
    static HELPER: Option<IDropTargetHelper> = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
    /// Dragged with the right mouse button (Drop itself doesn't say).
    static RIGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SOURCES: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[implement(IDropTarget)]
struct DropTarget { hwnd: isize }

fn files_of(d: &IDataObject) -> Vec<PathBuf> {
    let fmt = FORMATETC { cfFormat: 15, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe {
        let Ok(mut m) = d.GetData(&fmt) else { return Vec::new() };
        let paths = super::clip::hdrop_paths(HDROP(m.u.hGlobal.0));
        ReleaseStgMedium(&mut m);
        paths
    }
}

fn hit(hwnd: isize, pt: &POINTL) -> (egui::Pos2, Option<Target>) {
    let mut p = POINT { x: pt.x, y: pt.y };
    unsafe { let _ = ScreenToClient(HWND(hwnd as _), &mut p); }
    let ppp = f32::from_bits(PPP.load(Ordering::Relaxed)).max(0.5);
    let pos = egui::pos2(p.x as f32 / ppp, p.y as f32 / ppp);
    // the last zone added is the top-most (folder rows are added after their pane's background)
    let t = ZONES.lock().unwrap().iter().rev().find(|(r, _)| r.contains(pos)).map(|z| z.1.clone());
    (pos, t)
}

/// Copy or move? Ctrl = copy, Shift = move, both or Alt = a shortcut, otherwise move on the same drive and copy across drives
/// (Explorer's rule). Never onto itself or into one of the dragged folders.
fn effect(keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT, target: &Option<Target>, sources: &[PathBuf]) -> DROPEFFECT {
    let Some(t) = target else { return DROPEFFECT_NONE };
    if sources.is_empty() { return DROPEFFECT_NONE; }
    let dst = match t {
        Target::RecycleBin => return if allowed.0 & DROPEFFECT_MOVE.0 != 0 { DROPEFFECT_MOVE } else { DROPEFFECT_NONE },
        Target::Pin => return if sources.iter().all(|s| s.is_dir()) { if allowed.0 & DROPEFFECT_LINK.0 != 0 { DROPEFFECT_LINK } else { DROPEFFECT_COPY } } else { DROPEFFECT_NONE },
        Target::Folder(d) => d,
    };
    let lower = |p: &std::path::Path| p.as_os_str().to_string_lossy().to_lowercase();
    let dl = lower(dst);
    if sources.iter().any(|s| { let sl = lower(s); dl == sl || dl.starts_with(&format!("{sl}\\")) || s.parent().is_some_and(|p| lower(p) == dl) }) {
        return DROPEFFECT_NONE;
    }
    let link = keys.0 & 0x20 != 0 || keys.0 & 0xC == 0xC;
    let want = if link && allowed.0 & DROPEFFECT_LINK.0 != 0 { DROPEFFECT_LINK }
        else if keys.0 & 0x8 != 0 { DROPEFFECT_COPY }
        else if keys.0 & 0x4 != 0 { DROPEFFECT_MOVE }
        else {
            let root = |p: &str| p.chars().take(2).collect::<String>();
            if root(&lower(&sources[0])) == root(&dl) && !dl.starts_with("\\\\") { DROPEFFECT_MOVE } else { DROPEFFECT_COPY }
        };
    if allowed.0 & want.0 != 0 { want } else if allowed.0 & DROPEFFECT_COPY.0 != 0 { DROPEFFECT_COPY } else { DROPEFFECT_NONE }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = data.as_ref().map(files_of).unwrap_or_default();
        let (pos, t) = hit(self.hwnd, pt);
        let e = unsafe { effect(keys, *eff, &t, &files) };
        *HOVER.lock().unwrap() = Hover { pos: Some(pos), target: t };
        SOURCES.with(|s| *s.borrow_mut() = files);
        RIGHT.set(keys.0 & 0x2 != 0);
        unsafe {
            *eff = e;
            HELPER.with(|h| if let (Some(h), Some(d)) = (h, data.as_ref()) { let _ = h.DragEnter(HWND(self.hwnd as _), d, &POINT { x: pt.x, y: pt.y }, e); });
        }
        crate::wake();
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let (pos, t) = hit(self.hwnd, pt);
        let e = SOURCES.with(|s| unsafe { effect(keys, *eff, &t, &s.borrow()) });
        {
            let mut h = HOVER.lock().unwrap();
            h.pos = Some(pos);
            h.target = t;
        }
        unsafe {
            *eff = e;
            HELPER.with(|h| if let Some(h) = h { let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, e); });
        }
        crate::wake();
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        *HOVER.lock().unwrap() = Hover::default();
        HELPER.with(|h| if let Some(h) = h { unsafe { let _ = h.DragLeave(); } });
        crate::wake();
        Ok(())
    }
    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = data.as_ref().map(files_of).unwrap_or_default();
        let (_, t) = hit(self.hwnd, pt);
        let e = unsafe { effect(keys, *eff, &t, &files) };
        unsafe {
            HELPER.with(|h| if let (Some(h), Some(d)) = (h, data.as_ref()) { let _ = h.Drop(d, &POINT { x: pt.x, y: pt.y }, e); });
        }
        *HOVER.lock().unwrap() = Hover::default();
        if let Some(target) = t.filter(|_| e != DROPEFFECT_NONE) {
            DROPPED.lock().unwrap().push(Dropped { paths: files, target, how: if e == DROPEFFECT_COPY { How::Copy } else if e == DROPEFFECT_LINK { How::Link } else { How::Move }, ask: RIGHT.get() });
            unsafe { *eff = DROPEFFECT_COPY; }
        } else {
            unsafe { *eff = DROPEFFECT_NONE; }
        }
        crate::wake();
        Ok(())
    }
}

/// Accept drops on the window (needs OleInitialize on this thread).
pub fn register(hwnd: HWND) {
    let t: IDropTarget = DropTarget { hwnd: hwnd.0 as isize }.into();
    unsafe { let _ = RegisterDragDrop(hwnd, &t); }
}

/// Start a real shell drag of these files (blocks until the drop; Windows runs the loop).
/// `copy_only`: never let the target move them.
pub fn drag_out(hwnd: HWND, paths: &[PathBuf], copy_only: bool) {
    let Some(arr) = super::item_array(paths) else { return };
    unsafe {
        let Ok(data) = arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) else { return };
        let _ = SHDoDragDrop(Some(hwnd), &data, None, if copy_only { DROPEFFECT_COPY } else { DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0) });
    }
}
