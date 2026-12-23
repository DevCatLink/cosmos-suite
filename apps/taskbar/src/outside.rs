//! A click anywhere outside an open pop-up closes it. Losing the foreground already does that for
//! most clicks, but not for the bar itself (it never takes the focus), for windows that don't take it
//! either, or when Windows refused our pop-up the foreground (over some games). So while a pop-up is
//! open, and only then, a mouse hook tells the bar about button presses. It never keeps one: every
//! click goes on to the window under it.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A mouse button went down: wparam 1 = the left one, lparam = the window under it (top-level).
pub const WM_PRESSED: u32 = WM_APP + 38;
const WM_WANT: u32 = WM_APP + 1;

static WANT: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static START: OnceLock<()> = OnceLock::new();

/// Watch (a pop-up is open) or stop. Cheap to call again with the same answer.
pub fn watch(target: HWND, on: bool) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    if WANT.swap(on, Ordering::SeqCst) == on { return; }
    // its own thread: a busy bar must never hold up the mouse
    START.get_or_init(|| { let _ = std::thread::Builder::new().name("mouse-hook".into()).spawn(|| unsafe { run() }); });
    // (a thread that isn't up yet reads WANT itself when it starts)
    let t = THREAD.load(Ordering::SeqCst);
    if t != 0 { unsafe { let _ = PostThreadMessageW(t, WM_WANT, WPARAM(0), LPARAM(0)); } }
}

unsafe fn run() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut m = MSG::default();
        // makes the message queue, so nothing posted to this thread gets lost
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        let mut h = HHOOK::default();
        loop {
            let want = WANT.load(Ordering::SeqCst);
            if want && h.is_invalid() {
                match SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0) {
                    Ok(new) => h = new,
                    Err(e) => crate::modules::log(&format!("popups: Windows refused the mouse hook ({e})")),
                }
            } else if !want && !h.is_invalid() {
                let _ = UnhookWindowsHookEx(h);
                h = HHOOK::default();
            }
            // the hook itself is called inside GetMessageW
            loop {
                if GetMessageW(&mut m, None, 0, 0).0 <= 0 { return; }
                if m.message == WM_WANT && m.hwnd.is_invalid() { break; }
            }
        }
    }
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
            let p: POINT = (*(l.0 as *const MSLLHOOKSTRUCT)).pt;
            let at = under(p);
            let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), WM_PRESSED, WPARAM((w.0 as u32 == WM_LBUTTONDOWN) as usize), LPARAM(at.0 as isize));
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// The top-level window at a point of the screen.
pub fn under(p: POINT) -> HWND { unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) } }

/// Belongs to the pop-up although it's a window of its own: our menus and dialogs, and the touch
/// keyboard someone types with.
pub fn belongs(h: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    if pid == std::process::id() { return matches!(crate::shell::class_of(h).as_str(), "#32768" | "#32770"); }
    let exe = crate::shell::window_exe(h).to_lowercase();
    exe.ends_with(r"\textinputhost.exe") || exe.ends_with(r"\tabtip.exe")
}
