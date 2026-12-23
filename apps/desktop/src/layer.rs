//! Where our windows live in the desktop's window tree.
//!
//! Two layers, chosen for robustness:
//!
//! 1. **Wallpaper layer** (only for our own wallpapers): a child window inside the desktop's
//!    *WorkerW*, i.e. behind Explorer's icons and in front of the Windows wallpaper. Progman is
//!    asked to create that WorkerW with the undocumented message 0x052C (the technique wallpaper
//!    engines use; written from scratch here). Two layouts exist:
//!    - Windows 11 24H2 and newer Insider builds: the WorkerW is a *child of Progman*, below
//!      SHELLDLL_DefView (the icon view).
//!    - Older builds: a *top-level* WorkerW that sits right behind the top-level window holding
//!      SHELLDLL_DefView.
//!
//!    Nothing in this layer can receive input (the icon view sits on top of it), so it is used
//!    for pixels only.
//!
//! 2. **Widget/icon layer**: a normal top-level tool window per monitor, *owned* by the window
//!    that hosts SHELLDLL_DefView (Progman on 24H2+, a WorkerW before). An owned window always
//!    stays directly above its owner, so it sits above the desktop and below every app, and it
//!    comes along when "Show desktop" (Win+D) raises the desktop. It receives input normally — no
//!    input forwarding or hooks. When "Replace desktop icons" is off, its window region is cut to
//!    the widget cards so clicks everywhere else reach Explorer's icons.
//!
//! Explorer restarts (TaskbarCreated), display and DPI changes rebuild both layers.
//!
//! **Without Explorer** (Cosmos Shell runs instead) there is no Progman, WorkerW or icon view.
//! Both layers are then plain windows at the bottom of the Z order: widgets and icons, our own
//! wallpaper, and last Cosmos Shell's wallpaper window ([`z_spot`]).

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

fn find(parent: Option<HWND>, after: Option<HWND>, class: windows::core::PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(parent, after, class, None) }.ok().filter(|h| !h.is_invalid())
}

pub fn progman() -> Option<HWND> { unsafe { FindWindowW(w!("Progman"), None) }.ok().filter(|h| !h.is_invalid()) }

/// Explorer isn't the shell: nobody hosts our layers (kept up to date by the app).
pub static NO_EXPLORER: AtomicBool = AtomicBool::new(false);

/// Cosmos Shell's wallpaper window, once it is shown. (Cosmos Taskbar makes the window before it
/// knows whether it becomes the shell, so a hidden one says nothing.)
pub fn shell_backdrop() -> Option<HWND> {
    unsafe { FindWindowW(w!("GalaxyStudio.Shell.Desktop"), None) }.ok().filter(|h| !h.is_invalid() && unsafe { IsWindowVisible(*h) }.as_bool())
}

fn above(h: HWND) -> Option<HWND> { unsafe { GetWindow(h, GW_HWNDPREV) }.ok().filter(|p| !p.is_invalid()) }

/// Where one of our desktop windows goes in the Z order (what to insert it after); None = it is
/// there already. Normally the very bottom. Without Explorer: our wallpaper right above Galaxy
/// Shell's, and the widget windows right above both.
pub fn z_spot(h: HWND, wall: bool) -> Option<HWND> {
    if !NO_EXPLORER.load(Ordering::Relaxed) { return Some(HWND_BOTTOM); }
    let Some(mut base) = shell_backdrop().or_else(|| if wall { None } else { crate::safety::wall() }) else { return Some(HWND_BOTTOM) };
    if !wall {
        let mut p = base;
        for _ in 0..16 {
            let Some(up) = above(p) else { break };
            if crate::safety::is_wall(up) { base = up; }
            p = up;
        }
    }
    // already in the row of our windows of this kind above it (one per monitor)? Then stay.
    let spot = above(base);
    let mut p = spot;
    while let Some(up) = p {
        if up == h { return None; }
        if !(if wall { crate::safety::is_wall(up) } else { crate::is_screen(up) }) { break; }
        p = above(up);
    }
    match spot {
        // (after a topmost window we would become topmost ourselves)
        Some(p) if unsafe { GetWindowLongPtrW(p, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0 => Some(p),
        _ => Some(HWND_TOP),
    }
}

/// Without Explorer: let our wallpaper window own the widget window in front of it. Windows then
/// always keeps the widgets above it. (The owner takes its windows along when it is destroyed:
/// [`leave_wall`] first.)
pub fn own_by_wall(hwnd: HWND, wall: HWND) { unsafe { SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, wall.0 as isize); } }

/// Undo [`own_by_wall`] (an owner of Explorer's stays).
pub fn leave_wall(hwnd: HWND) {
    if unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(crate::safety::is_wall) { unsafe { SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0); } }
}

/// Put our windows back in their places without Explorer, should anything have moved them
/// (costs nothing when they are there).
pub fn keep_order(windows: &[HWND]) {
    if !NO_EXPLORER.load(Ordering::Relaxed) { return; }
    for h in windows { unsafe { let _ = SetWindowPos(*h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
}

/// Show a wallpaper window at the bottom of the Z order (no WorkerW without Explorer).
pub fn place_at_bottom(hwnd: HWND, r: RECT) -> bool {
    unsafe { SetWindowPos(hwnd, Some(HWND_BOTTOM), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW) }.is_ok()
}

/// Ask Progman to create the wallpaper WorkerW (no-op if it exists).
fn spawn_worker(progman: HWND) {
    let mut r = 0usize;
    unsafe {
        // 0x052C with wParam 0xD / lParam 0x1 is what the shell uses to start the wallpaper
        // transition; it leaves a WorkerW behind. SMTO_NORMAL with a timeout: never hang on Explorer.
        let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(0x1), SMTO_NORMAL, 1000, Some(&mut r));
        let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0), LPARAM(0), SMTO_NORMAL, 1000, Some(&mut r));
    }
}

/// Top-level window that hosts SHELLDLL_DefView (the icon view): Progman or a WorkerW. Folder windows
/// and Open/Save dialogs have such a view too: those are not the desktop.
pub fn defview_host() -> Option<HWND> {
    if let Some(p) = progman() && find(Some(p), None, w!("SHELLDLL_DefView")).is_some() { return Some(p); }
    let mut found: Option<HWND> = None;
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let mut b = [0u16; 16];
            let n = GetClassNameW(h, &mut b).max(0) as usize;
            if b[..n] == *w!("WorkerW").as_wide() && IsWindowVisible(h).as_bool()
                && FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None).is_ok_and(|d| !d.is_invalid()) {
                *(l.0 as *mut Option<HWND>) = Some(h);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)); }
    found
}

/// SHELLDLL_DefView and its SysListView32 (Explorer's icons).
pub fn defview() -> Option<(HWND, Option<HWND>)> {
    let host = defview_host()?;
    let dv = find(Some(host), None, w!("SHELLDLL_DefView"))?;
    Some((dv, find(Some(dv), None, w!("SysListView32"))))
}

/// The WorkerW our wallpaper window goes into (creating it if needed).
pub fn wallpaper_worker() -> Option<HWND> {
    let progman = progman()?;
    spawn_worker(progman);
    // Windows 11 24H2+: WorkerW is Progman's child, behind the DefView.
    if let Some(w) = find(Some(progman), None, w!("WorkerW")) { return Some(w); }
    // Older layout: the WorkerW right after (behind) the top-level window holding the DefView.
    let host = defview_host()?;
    if host == progman { return None; }
    find(None, Some(host), w!("WorkerW"))
}

/// True when the WorkerW is Progman's child (24H2+ layout).
pub fn is_child_layout(worker: HWND) -> bool { unsafe { GetParent(worker) }.ok().is_some_and(|p| Some(p) == progman()) }

/// Put a window into the WorkerW, covering `screen` (screen coordinates).
pub fn attach_to_worker(hwnd: HWND, worker: HWND, screen: RECT) -> bool {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_STYLE, ((style & !WS_POPUP.0) | WS_CHILD.0) as isize);
        if SetParent(hwnd, Some(worker)).is_err() { return false; }
        // child coordinates are relative to the WorkerW's client area
        let mut pts = [windows::Win32::Foundation::POINT { x: screen.left, y: screen.top }];
        windows::Win32::Graphics::Gdi::MapWindowPoints(None, Some(worker), &mut pts);
        SetWindowPos(hwnd, Some(HWND_TOP), pts[0].x, pts[0].y, screen.right - screen.left, screen.bottom - screen.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW).is_ok()
    }
}

/// Make `hwnd` owned by the DefView host so it stays right above the desktop.
pub fn own_by_desktop(hwnd: HWND) -> bool {
    let Some(host) = defview_host() else { return false };
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, host.0 as isize);
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    true
}

/// Are Explorer's desktop icons currently shown?
pub fn explorer_icons_visible() -> Option<bool> {
    let (_, lv) = defview()?;
    Some(lv.is_some_and(|l| unsafe { IsWindowVisible(l) }.as_bool()))
}

/// Explorer's own "Show desktop icons" toggle (the menu command it uses itself; it also updates
/// HKCU\...\Explorer\Advanced\HideIcons). Only sent when the state differs.
pub fn set_explorer_icons(show: bool) -> bool {
    let Some((dv, _)) = defview() else { return false };
    if explorer_icons_visible() == Some(show) { return true; }
    let mut r = 0usize;
    unsafe { let _ = SendMessageTimeoutW(dv, WM_COMMAND, WPARAM(0x7402), LPARAM(0), SMTO_ABORTIFHUNG, 1500, Some(&mut r)); }
    true
}
