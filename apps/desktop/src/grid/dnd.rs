//! OLE drag & drop for the icon grid.
//! - In: our IDropTarget forwards every drag to the *shell's* drop target under the pointer — the
//!   Desktop folder for empty space, or the item (folder, Recycle Bin, app, shortcut) — so move vs.
//!   copy, shortcuts, the Recycle Bin and conflict dialogs behave exactly like Explorer's desktop.
//!   Windows' drag images are shown through IDropTargetHelper.
//! - Our own icons dragged onto empty space are just moved (free placement); nothing is forwarded.
//! - Out: SHDoDragDrop with the shell's data object, so icons can be dropped into any app.

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows::core::{Ref, implement};

/// Icon hit zones of the last frame (points) → item key; written by the grid view.
pub static ZONES: Mutex<Vec<(egui::Rect, String)>> = Mutex::new(Vec::new());
/// egui points per pixel (f32 bits).
pub static PPP: AtomicU32 = AtomicU32::new(0x3F80_0000);
/// A drag started by us is in progress.
pub static SELF_DRAG: AtomicBool = AtomicBool::new(false);

/// Something is being dragged over us, or we are dragging.
pub fn dragging() -> bool { SELF_DRAG.load(Ordering::Relaxed) || HOVER.lock().unwrap().is_some() }

/// Hover state for the view (highlight the target; draw nothing else).
pub static HOVER: Mutex<Option<String>> = Mutex::new(None);

/// What happened at a drop (handled by the app afterwards).
pub enum Dropped {
    /// Our own icons dropped on empty space at this point (move them there).
    Move { pos: egui::Pos2 },
    /// Files from elsewhere dropped on empty space: place these names near the point.
    Placed { names: Vec<String>, pos: egui::Pos2 },
}
pub static DROPPED: Mutex<Vec<Dropped>> = Mutex::new(Vec::new());

thread_local! {
    static HELPER: Option<IDropTargetHelper> = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
    /// The drag in progress (OLE calls the drop target on our own thread only).
    static DATA: RefCell<Option<IDataObject>> = const { RefCell::new(None) };
    static FWD: RefCell<Option<Fwd>> = const { RefCell::new(None) };
}

struct Fwd { key: Option<String>, target: IDropTarget }

#[implement(IDropTarget)]
pub struct DropTarget { hwnd: isize }

fn point(hwnd: isize, pt: &POINTL) -> egui::Pos2 {
    let mut p = POINT { x: pt.x, y: pt.y };
    unsafe { let _ = ScreenToClient(HWND(hwnd as _), &mut p); }
    let ppp = f32::from_bits(PPP.load(Ordering::Relaxed)).max(0.5);
    egui::pos2(p.x as f32 / ppp, p.y as f32 / ppp)
}

fn hit(pos: egui::Pos2) -> Option<String> {
    ZONES.lock().unwrap().iter().rev().find(|(r, _)| r.contains(pos)).map(|z| z.1.clone())
}

fn file_names(d: &IDataObject) -> Vec<String> {
    let fmt = FORMATETC { cfFormat: 15 /* CF_HDROP */, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let mut out = Vec::new();
    unsafe {
        let Ok(mut m) = d.GetData(&fmt) else { return out };
        let h = HDROP(m.u.hGlobal.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        for i in 0..n {
            let mut buf = [0u16; 520];
            let len = DragQueryFileW(h, i, Some(&mut buf)) as usize;
            let p = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len]));
            if let Some(f) = p.file_name() { out.push(f.to_string_lossy().to_lowercase()); }
        }
        ReleaseStgMedium(&mut m);
    }
    out
}

impl DropTarget_Impl {
    /// Point the forwarded drag at the shell target under `pos` (Leave old, Enter new).
    fn retarget(&self, pos: egui::Pos2, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: &mut DROPEFFECT) {
        let mut key = hit(pos);
        let own = SELF_DRAG.load(Ordering::Relaxed);
        if own && key.as_ref().is_some_and(|k| super::is_selected(k)) { key = None; } // onto itself = just move
        let same = FWD.with(|f| f.borrow().as_ref().is_some_and(|f| f.key == key));
        *HOVER.lock().unwrap() = key.clone();
        if !same {
            if let Some(f) = FWD.with(|f| f.borrow_mut().take()) { unsafe { let _ = f.target.DragLeave(); } }
            // our own icons onto empty space: no shell target, we move them ourselves
            if !(own && key.is_none()) {
                let item = key.as_deref().and_then(super::item_by_key);
                if (key.is_none() || item.is_some())
                    && let (Some(t), Some(d)) = (super::shell::drop_target(HWND(self.hwnd as _), item.as_ref()), DATA.with(|d| d.borrow().clone())) {
                    let mut e = *eff;
                    unsafe { let _ = t.DragEnter(&d, keys, *pt, &mut e); }
                    FWD.with(|f| *f.borrow_mut() = Some(Fwd { key: key.clone(), target: t }));
                }
            }
        }
        let target = FWD.with(|f| f.borrow().as_ref().map(|f| f.target.clone()));
        match target {
            Some(t) => unsafe { let mut e = *eff; if t.DragOver(keys, *pt, &mut e).is_ok() { *eff = e } else { *eff = DROPEFFECT_NONE } },
            None if own && key.is_none() => *eff = DROPEFFECT_MOVE,
            None => *eff = DROPEFFECT_NONE,
        }
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        DATA.with(|d| *d.borrow_mut() = data.as_ref().cloned());
        let pos = point(self.hwnd, pt);
        unsafe {
            let mut e = *eff;
            self.retarget(pos, keys, pt, &mut e);
            *eff = e;
            HELPER.with(|h| if let (Some(h), Some(d)) = (h, data.as_ref()) { let _ = h.DragEnter(HWND(self.hwnd as _), d, &POINT { x: pt.x, y: pt.y }, e); });
        }
        crate::jobs::wake();
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let pos = point(self.hwnd, pt);
        unsafe {
            let mut e = *eff;
            self.retarget(pos, keys, pt, &mut e);
            *eff = e;
            HELPER.with(|h| if let Some(h) = h { let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, e); });
        }
        crate::jobs::wake();
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        if let Some(f) = FWD.with(|f| f.borrow_mut().take()) { unsafe { let _ = f.target.DragLeave(); } }
        DATA.with(|d| *d.borrow_mut() = None);
        *HOVER.lock().unwrap() = None;
        HELPER.with(|h| if let Some(h) = h { unsafe { let _ = h.DragLeave(); } });
        crate::jobs::wake();
        Ok(())
    }
    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let pos = point(self.hwnd, pt);
        let own = SELF_DRAG.load(Ordering::Relaxed);
        let fwd = FWD.with(|f| f.borrow_mut().take());
        unsafe {
            HELPER.with(|h| if let (Some(h), Some(d)) = (h, data.as_ref()) { let _ = h.Drop(d, &POINT { x: pt.x, y: pt.y }, *eff); });
            match (fwd, data.as_ref()) {
                (Some(f), Some(d)) => {
                    if f.key.is_none() { DROPPED.lock().unwrap().push(Dropped::Placed { names: file_names(d), pos }); }
                    let mut e = *eff;
                    let _ = f.target.Drop(d, keys, *pt, &mut e);
                    *eff = e;
                }
                _ if own => { DROPPED.lock().unwrap().push(Dropped::Move { pos }); *eff = DROPEFFECT_MOVE; }
                _ => *eff = DROPEFFECT_NONE,
            }
        }
        DATA.with(|d| *d.borrow_mut() = None);
        *HOVER.lock().unwrap() = None;
        crate::jobs::wake();
        Ok(())
    }
}

/// Accept drops on the window (OLE is initialised on this thread).
pub fn register(hwnd: HWND) {
    let t: IDropTarget = DropTarget { hwnd: hwnd.0 as isize }.into();
    unsafe { let _ = RegisterDragDrop(hwnd, &t); }
}

pub fn revoke(hwnd: HWND) { unsafe { let _ = RevokeDragDrop(hwnd); } }

/// Drag these items out (blocks in Windows' drag loop until the drop).
pub fn drag_out(hwnd: HWND, data: &IDataObject) {
    SELF_DRAG.store(true, Ordering::Relaxed);
    unsafe { let _ = SHDoDragDrop(Some(hwnd), data, None, DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0)); }
    SELF_DRAG.store(false, Ordering::Relaxed);
}
