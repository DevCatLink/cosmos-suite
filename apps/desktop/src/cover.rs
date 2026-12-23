//! Is the desktop covered? A maximized or full-screen window on a monitor hides that monitor's
//! desktop, so we stop redrawing it, pause the data fetchers it needs and the video wallpaper.
//!
//! Event-driven: out-of-context WinEvent hooks (foreground, minimize/restore, move/size end,
//! show/hide and cloak of top-level windows) plus a LOCATIONCHANGE hook limited to the *foreground*
//! app's process (re-targeted on every foreground change), which catches maximize/restore without
//! waking us for every mouse or caret move in the system. (A D3D full-screen game is a window that
//! covers the monitor, so it is caught by the same rect test.) Events are coalesced into one posted
//! message; the app re-checks ~150 ms later (after the maximize animation).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

pub const WM_COVER: u32 = WM_APP + 2;

static TARGET: AtomicIsize = AtomicIsize::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static LOC_HOOK: Cell<isize> = const { Cell::new(0) };
}

fn post() {
    if !POSTED.swap(true, Ordering::AcqRel) {
        let ok = unsafe { PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), WM_COVER, WPARAM(0), LPARAM(0)) }.is_ok();
        if !ok { ack(); }
    }
}

/// Called by the app when it handles WM_COVER.
pub fn ack() { POSTED.store(false, Ordering::Release); }

fn top_level(h: HWND) -> bool { unsafe { GetAncestor(h, GA_PARENT) == GetDesktopWindow() } }

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.is_invalid() { return; }
    match event {
        EVENT_SYSTEM_FOREGROUND => { retarget(hwnd); post(); }
        EVENT_OBJECT_LOCATIONCHANGE => if unsafe { GetForegroundWindow() } == hwnd { post() },
        EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND | EVENT_SYSTEM_MOVESIZEEND => post(),
        _ => if top_level(hwnd) { post() },
    }
}

/// Follow location changes of the foreground app only.
fn retarget(fg: HWND) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)); }
    LOC_HOOK.with(|c| {
        let old = c.replace(0);
        if old != 0 { unsafe { let _ = UnhookWinEvent(HWINEVENTHOOK(old as _)); } }
        if pid != 0 && pid != std::process::id() {
            let h = unsafe { SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT) };
            c.set(h.0 as isize);
        }
    });
}

pub struct Hooks(Vec<HWINEVENTHOOK>);

impl Hooks {
    pub fn install(target: HWND) -> Self {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let hooks = ranges.iter().map(|&(a, b)| unsafe { SetWinEventHook(a, b, None, Some(on_event), 0, 0, flags) })
            .filter(|h| !h.is_invalid()).collect();
        retarget(unsafe { GetForegroundWindow() });
        Hooks(hooks)
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.0.drain(..) { unsafe { let _ = UnhookWinEvent(h); } }
        LOC_HOOK.with(|c| { let h = c.replace(0); if h != 0 { unsafe { let _ = UnhookWinEvent(HWINEVENTHOOK(h as _)); } } });
    }
}

fn class_of(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4) }.is_ok() && c != 0
}

fn exe_of(pid: u32) -> String {
    use windows::Win32::System::Threading::*;
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 260];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        if !ok { return String::new(); }
        let p = String::from_utf16_lossy(&buf[..n as usize]);
        p.rsplit('\\').next().unwrap_or_default().to_string()
    }
}

/// For each monitor rect: the window covering it (maximized or full screen), described as
/// "class (exe) [rect]", or None when the desktop is visible.
///
/// Only windows *above* our desktop windows in the Z order count (EnumWindows walks from the top
/// and stops at the first of `ours`), and only real app windows: visible, not minimized, not
/// cloaked (UWP frames, other virtual desktops), not tool windows, not click-through or
/// non-activatable overlays.
pub fn covered(monitors: &[RECT], ours: &[HWND]) -> Vec<Option<String>> {
    struct Ctx<'a> { mons: &'a [RECT], ours: &'a [HWND], out: Vec<Option<String>>, me: u32 }
    let mut ctx = Ctx { mons: monitors, ours, out: vec![None; monitors.len()], me: std::process::id() };
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(l.0 as *mut Ctx) };
        unsafe {
            // everything below our desktop windows can't cover them
            if ctx.ours.contains(&h) { return BOOL(0); }
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || cloaked(h) { return BOOL(1); }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == ctx.me { return BOOL(1); }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 { return BOOL(1); }
            if ex & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0 && ex & WS_EX_APPWINDOW.0 == 0 { return BOOL(1); }
            let class = class_of(h);
            if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "GalaxyStudio.Shell.Desktop") { return BOOL(1); }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_err() || r.right - r.left < 64 || r.bottom - r.top < 64 { return BOOL(1); }
            let zoomed = IsZoomed(h).as_bool();
            for (i, m) in ctx.mons.iter().enumerate() {
                if ctx.out[i].is_some() { continue; }
                let full = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
                let cx = (r.left + r.right) / 2;
                let cy = (r.top + r.bottom) / 2;
                let on = cx >= m.left && cx < m.right && cy >= m.top && cy < m.bottom;
                if full || (zoomed && on) {
                    ctx.out[i] = Some(format!("{class} ({}) [{},{} {}x{}]{}", exe_of(pid), r.left, r.top, r.right - r.left, r.bottom - r.top, if zoomed { " maximized" } else { " full screen" }));
                }
            }
        }
        BOOL(1)
    }
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut _ as isize)); }
    ctx.out
}
