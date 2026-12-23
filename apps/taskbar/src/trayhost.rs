//! Our own hidden icons while Explorer runs. Shell_NotifyIcon finds its receiver with
//! FindWindow("Shell_TrayWnd"), so a window of that class above Explorer's in the z-order gets
//! every icon message first. We keep a copy for our flyout (tray.rs) and pass each message on to
//! Explorer unchanged, so Windows' own tray stays complete and takes over the moment we stop: no
//! code goes into Explorer and nothing is stored. The method RetroBar/ManagedShell use.
//!
//! The window has a thread of its own: apps wait inside Shell_NotifyIcon until we answer.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::tray::Tray;

/// Posted to the bar when the icons changed.
pub const WM_TRAY: u32 = WM_APP + 37;
/// Our window's title: tells it from Explorer's, also for another process (`--restore`).
const TITLE: PCWSTR = w!("Cosmos Taskbar tray");
const CLASS: PCWSTR = w!("Shell_TrayWnd");
const T_TOP: usize = 1;
const T_REPORT: usize = 2;

static HOST: AtomicIsize = AtomicIsize::new(0);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// How many `direct` calls are running: stay below Explorer's window meanwhile.
static PAUSED: AtomicI32 = AtomicI32::new(0);
/// Held while our window raises itself, so `direct` never starts in the middle of that.
static RAISING: Mutex<()> = Mutex::new(());
/// When we last asked every app for its icons (GetTickCount64).
static ASKED: AtomicU64 = AtomicU64::new(0);
static TRAY: Mutex<Tray> = Mutex::new(Tray { icons: Vec::new(), balloons: Vec::new() });

/// The icons (also in shell mode, where the UI thread's own window fills them).
pub fn icons() -> MutexGuard<'static, Tray> { TRAY.lock().unwrap_or_else(|e| e.into_inner()) }

/// Explorer's taskbar window, never ours.
pub fn explorer_tray() -> Option<HWND> {
    let mut prev: Option<HWND> = None;
    for _ in 0..16 {
        let h = unsafe { FindWindowExW(None, prev, CLASS, None) }.ok().filter(|h| !h.is_invalid())?;
        if !is_host(h) { return Some(h); }
        prev = Some(h);
    }
    None
}

fn is_host(h: HWND) -> bool {
    if h.0 as isize == HOST.load(Ordering::Relaxed) { return true; }
    let mut b = [0u16; 32];
    let n = unsafe { InternalGetWindowText(h, &mut b) }.max(0) as usize;
    unsafe { TITLE.as_wide() == &b[..n.min(b.len())] }
}

fn tick() -> u64 { unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } }

/// This "TaskbarCreated" is our own request for the icons: Explorer didn't restart.
pub fn asked_just_now() -> bool { let t = ASKED.load(Ordering::Relaxed); t != 0 && tick().saturating_sub(t) < 3000 }

/// Start or stop to match `on` (cheap to repeat).
pub fn set(on: bool, target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    if on {
        if RUNNING.swap(true, Ordering::SeqCst) { return; }
        let r = std::thread::Builder::new().name("tray-host".into()).spawn(|| {
            unsafe { run() };
            HOST.store(0, Ordering::SeqCst);
            RUNNING.store(false, Ordering::SeqCst);
        });
        if let Err(e) = r { RUNNING.store(false, Ordering::SeqCst); crate::modules::log(&format!("tray: no thread for the hidden icons ({e})")); }
    } else {
        let h = HOST.load(Ordering::SeqCst);
        if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_CLOSE, WPARAM(0), LPARAM(0)); } }
    }
}

/// Is our window for the icons running?
pub fn on() -> bool { HOST.load(Ordering::Relaxed) != 0 }

/// Explorer raised its taskbar: be found first again.
pub fn raise() {
    let h = HOST.load(Ordering::Relaxed);
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_TIMER, WPARAM(T_TOP), LPARAM(0)); } }
}

/// Run `f` with Explorer's taskbar window found first again. AppBar calls (SHAppBarMessage) use
/// the same FindWindow and must reach Explorer itself: passed on by us, it answered but reserved
/// nothing, and maximized windows went under the bar (0.3.4.7).
pub fn direct<R>(f: impl FnOnce() -> R) -> R {
    { let _g = RAISING.lock().unwrap_or_else(|e| e.into_inner()); PAUSED.fetch_add(1, Ordering::SeqCst); }
    let h = HOST.load(Ordering::SeqCst);
    if h != 0 {
        let h = HWND(h as _);
        unsafe {
            if FindWindowW(CLASS, None).unwrap_or_default() == h {
                let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }
    let r = f();
    if PAUSED.fetch_sub(1, Ordering::SeqCst) == 1 { raise(); }
    r
}

unsafe fn run() {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&c); // (fails harmlessly the second time)
        // (not topmost yet: keep_first does that, unless an AppBar call is running)
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, TITLE, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None) else {
            crate::modules::log("tray: Windows refused the window for the hidden icons");
            return;
        };
        // sandboxed apps may talk to Explorer's window; the same goes for ours
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        HOST.store(h.0 as isize, Ordering::SeqCst);
        keep_first(h);
        SetTimer(Some(h), T_TOP, 2000, None);
        SetTimer(Some(h), T_REPORT, 6000, None);
        // apps answer this by adding their icons again
        ASKED.store(tick(), Ordering::Relaxed);
        crate::shellmode::broadcast_taskbar_created();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 { DispatchMessageW(&m); }
        // Explorer has every icon as well: ours can go
        let mut t = icons();
        *t = Tray::default();
    }
}

fn keep_first(h: HWND) {
    let _g = RAISING.lock().unwrap_or_else(|e| e.into_inner());
    if PAUSED.load(Ordering::SeqCst) > 0 { return; } // `direct` raises us afterwards
    unsafe {
        if FindWindowW(CLASS, None).unwrap_or_default() != h {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}

/// Hand a message to Explorer as if it had gone there directly.
fn forward(msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(x) = explorer_tray() else { return LRESULT(0) };
    let mut r = 0usize;
    // (a hanging Explorer must not hang every app with a tray icon)
    unsafe { SendMessageTimeoutW(x, msg, w, l, SMTO_ABORTIFHUNG, 4000, Some(&mut r)); }
    LRESULT(r as isize)
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            let theirs = forward(msg, w, l);
            // ours second and without holding the lock while Explorer works. A bug in here must
            // never unwind into Windows, nor cost an app its icon.
            let (ours, changed) = std::panic::catch_unwind(|| {
                let cds = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
                let mut t = icons();
                let r = t.on_copydata(cds, true);
                t.balloons.clear(); // Explorer turns them into notifications, which we show already
                r
            }).unwrap_or((LRESULT(0), false));
            if changed { unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), WM_TRAY, WPARAM(0), LPARAM(0)); } }
            // Explorer refuses a second "add" of an icon it has; for the app it worked
            if theirs.0 == 0 && changed { ours } else { theirs }
        }
        WM_ACTIVATEAPP | WM_COMMAND => forward(msg, w, l),
        WM_TIMER if w.0 == T_TOP => { keep_first(h); LRESULT(0) }
        WM_TIMER if w.0 == T_REPORT => {
            unsafe { let _ = KillTimer(Some(h), T_REPORT); }
            let owners: Vec<isize> = icons().icons.iter().map(|t| t.hwnd).collect();
            let names: Vec<String> = owners.iter().map(|&o| crate::shell::window_exe(HWND(o as _)).rsplit('\\').next().unwrap_or("").to_string()).collect();
            crate::modules::log(&format!("tray: {} icons for our hidden icons: {}", names.len(), names.join(", ")));
            LRESULT(0)
        }
        WM_CLOSE => { unsafe { let _ = DestroyWindow(h); } LRESULT(0) }
        WM_DESTROY => { unsafe { PostQuitMessage(0); } LRESULT(0) }
        _ if msg >= WM_USER => forward(msg, w, l),
        _ => unsafe { DefWindowProcW(h, msg, w, l) },
    }
}
