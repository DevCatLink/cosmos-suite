//! "More options": the real Windows shell context menu (IContextMenu / 2 / 3), so every shell
//! extension (7-Zip, Defender, OneDrive, Terminal, "Send to", "Open with" …) still works.
//! Also the window subclass that menu needs: owner-drawn submenus are drawn by the extension via
//! HandleMenuMsg2, and we catch WM_DEVICECHANGE there (SD card inserted/removed).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, PSTR};

thread_local! {
    static ACTIVE: RefCell<Option<(Option<IContextMenu2>, Option<IContextMenu3>)>> = const { RefCell::new(None) };
}

// not exported by the windows crate (CMIC_MASK_UNICODE = SEE_MASK_UNICODE)
const CMIC_MASK_UNICODE: u32 = 0x0000_4000;

/// A drive was added or removed (set by the window subclass).
pub static DEVICES_CHANGED: AtomicBool = AtomicBool::new(false);

/// winit's window procedure, which ours forwards to. Classic GWLP_WNDPROC subclassing (user32
/// only): SetWindowSubclass would need comctl32 v6 and therefore an application manifest.
static WINIT_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            let handled = ACTIVE.with(|a| {
                let a = a.borrow();
                let (cm2, cm3) = a.as_ref()?;
                let mut r = LRESULT(0);
                unsafe {
                    if let Some(c) = cm3 { if c.HandleMenuMsg2(msg, wp, lp, Some(&mut r)).is_ok() { return Some(r); } }
                    if let Some(c) = cm2 { if c.HandleMenuMsg(msg, wp, lp).is_ok() { return Some(LRESULT(0)); } }
                }
                None
            });
            if let Some(r) = handled { return r; }
        }
        WM_DEVICECHANGE => { DEVICES_CHANGED.store(true, Ordering::Relaxed); crate::wake(); }
        _ => {}
    }
    let prev = WINIT_PROC.load(Ordering::Relaxed);
    unsafe {
        let prev: WNDPROC = std::mem::transmute(prev);
        CallWindowProcW(prev, hwnd, msg, wp, lp)
    }
}

pub fn install(hwnd: HWND) {
    unsafe {
        let old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT as usize as isize);
        WINIT_PROC.store(old, Ordering::Relaxed);
    }
}

/// What the user picked that we handle ourselves (our view does renames and folder navigation).
pub enum Picked { None, Done, Rename, OpenFolder }

/// Show the shell menu for `items`, or for the folder background of `background` when `items` is
/// empty, at screen position `pt`. `extended` = Shift held (shows "Copy as path", "Open PowerShell"…).
pub fn show(hwnd: HWND, items: &[PathBuf], background: Option<&Path>, pt: (i32, i32), extended: bool) -> Picked {
    unsafe {
        let cm: Option<IContextMenu> = if !items.is_empty() {
            super::item_array(items).and_then(|a| a.BindToHandler(None, &BHID_SFUIObject).ok())
        } else if let Some(dir) = background {
            super::shell_item(dir)
                .and_then(|i| i.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject).ok())
                .and_then(|sf| sf.CreateViewObject::<IContextMenu>(hwnd).ok())
        } else { None };
        let Some(cm) = cm else { return Picked::None };
        let Ok(menu) = CreatePopupMenu() else { return Picked::None };
        let mut flags = CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME;
        if extended { flags |= CMF_EXTENDEDVERBS; }
        if cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags).is_err() { let _ = DestroyMenu(menu); return Picked::None; }
        ACTIVE.with(|a| *a.borrow_mut() = Some((cm.cast().ok(), cm.cast().ok())));
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.0, pt.1, hwnd, None).0 as u32;
        ACTIVE.with(|a| *a.borrow_mut() = None);
        let mut picked = Picked::None;
        if cmd > 0 {
            let id = (cmd - 1) as usize;
            let mut verb = [0u8; 64];
            let v = if cm.GetCommandString(id, GCS_VERBA, None, PSTR(verb.as_mut_ptr()), verb.len() as u32).is_ok() {
                String::from_utf8_lossy(&verb[..verb.iter().position(|&c| c == 0).unwrap_or(0)]).to_ascii_lowercase()
            } else { String::new() };
            let folder_open = items.len() == 1 && items[0].is_dir() && matches!(v.as_str(), "open" | "explore");
            if v == "rename" { picked = Picked::Rename; }
            else if folder_open { picked = Picked::OpenFolder; }
            else {
                let dir = HSTRING::from(background.or(items.first().and_then(|p| p.parent())).map(|p| p.as_os_str()).unwrap_or_default());
                let shift = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0;
                let ctrl = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0;
                let mut mask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE;
                if shift { mask |= CMIC_MASK_SHIFT_DOWN; }
                if ctrl { mask |= CMIC_MASK_CONTROL_DOWN; }
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: mask,
                    hwnd,
                    lpVerb: PCSTR(id as *const u8),
                    lpVerbW: PCWSTR(id as *const u16),
                    lpDirectoryW: PCWSTR(dir.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: POINT { x: pt.0, y: pt.1 },
                    ..Default::default()
                };
                let _ = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
                picked = Picked::Done;
            }
        }
        let _ = DestroyMenu(menu);
        picked
    }
}
