//! Right Ctrl tap or the Print key → Cosmos Select.
//!
//! Only a *lone tap* counts: Right Ctrl pressed and released within the tap window, with no other
//! key and no mouse click in between. Right Ctrl+C / V / … behave exactly as before: the hook only
//! watches them. AltGr (which Windows reports as a fake *Left*
//! Ctrl + Right Alt) never touches this.
//!
//! Print on its own is the one key kept from Windows, which would open its Snipping Tool with it
//! (and then doesn't deliver a registered Print shortcut to us). Alt+, Ctrl+, Shift+ and Win+Print
//! pass untouched.
//!
//! A WH_KEYBOARD_LL hook runs on its own thread with its own message loop (so a busy UI thread can
//! never stall typing). The callback is tiny: atomics only, no allocation, no locks. A mouse hook is installed only while Right Ctrl is held, so mouse moves
//! cost nothing the rest of the time. Low-level hooks cannot see keys while an elevated (admin)
//! window has focus; the normal shortcut still works there.

use std::sync::Mutex;
use std::sync::mpsc::channel;
use std::thread::JoinHandle;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::Relaxed};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RWIN, VK_SHIFT, VK_SNAPSHOT};
use windows::Win32::UI::WindowsAndMessaging::*;

static TARGET: AtomicIsize = AtomicIsize::new(0);
static TARGET_MSG: AtomicU32 = AtomicU32::new(0);
/// What the hook looks for (either can be off).
static RCTRL: AtomicBool = AtomicBool::new(false);
static PRINT: AtomicBool = AtomicBool::new(false);
/// We kept this press of Print from Windows: its repeats and its release too.
static PRINT_TAKEN: AtomicBool = AtomicBool::new(false);
static TAP_MS: AtomicU32 = AtomicU32::new(400);
/// The hook thread, set by itself while its hook is installed (0 = none).
static THREAD: AtomicU32 = AtomicU32::new(0);
/// The same thread for `install` / `uninstall`, which wait for it.
static HANDLE: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
/// Tick (ms, | 1 so it is never 0) when Right Ctrl went down; 0 = up.
static DOWN_AT: AtomicU32 = AtomicU32::new(0);
/// When the last down event of Right Ctrl arrived (it repeats while the key is held).
static LAST_DOWN: AtomicU32 = AtomicU32::new(0);
/// Windows repeats a held key after at most 1 s, then many times a second. A longer pause means the
/// release never reached us (an elevated window or the lock screen had it).
const REPEAT_GAP_MS: u32 = 1200;
/// Another key or a click happened while Right Ctrl was down.
static DIRTY: AtomicBool = AtomicBool::new(false);

// cost accounting (only with --perf): linear 0.25 µs buckets up to 64 µs, the last one is "more"
pub static MEASURE: AtomicBool = AtomicBool::new(false);
static QPF: AtomicU64 = AtomicU64::new(0);
static EVENTS: AtomicU64 = AtomicU64::new(0);
static SUM_NS: AtomicU64 = AtomicU64::new(0);
static MAX_NS: AtomicU64 = AtomicU64::new(0);
const BUCKETS: usize = 257;
static HIST: [AtomicU32; BUCKETS] = [const { AtomicU32::new(0) }; BUCKETS];

const MOUSE_ON: u32 = WM_APP + 1;
const MOUSE_OFF: u32 = WM_APP + 2;

/// Watch for a Right Ctrl tap and / or the Print key; they post `msg` to `hwnd`. Neither: stop.
pub fn configure(hwnd: HWND, msg: u32, rctrl: bool, tap_ms: u32, print: bool) {
    RCTRL.store(rctrl, Relaxed);
    PRINT.store(print, Relaxed);
    if rctrl || print { install(hwnd, msg, tap_ms); } else { uninstall(); }
}

fn install(hwnd: HWND, msg: u32, tap_ms: u32) {
    TARGET.store(hwnd.0 as isize, Relaxed);
    TARGET_MSG.store(msg, Relaxed);
    TAP_MS.store(tap_ms, Relaxed);
    let mut handle = HANDLE.lock().unwrap_or_else(|e| e.into_inner());
    if handle.is_some() { return; }
    DOWN_AT.store(0, Relaxed);
    PRINT_TAKEN.store(false, Relaxed);
    let mut f = 0i64;
    unsafe { let _ = QueryPerformanceFrequency(&mut f); }
    QPF.store(f.max(1) as u64, Relaxed);
    // wait until the hook is in (or failed), so an `uninstall` right after this finds the thread
    let (ready, installed) = channel();
    let thread = std::thread::Builder::new().name("rctrl-hook".into()).stack_size(64 * 1024).spawn(move || unsafe {
        // low-level hooks that answer late are dropped by Windows: keep this thread snappy
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let inst = GetModuleHandleW(None).ok().map(|m| m.into());
        let Ok(kb) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), inst, 0) else { return };
        let mut mouse: Option<HHOOK> = None;
        let mut msg = MSG::default();
        // gives the thread its message queue before anyone posts to it
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        THREAD.store(GetCurrentThreadId(), Relaxed);
        let _ = ready.send(());
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            match msg.message {
                MOUSE_ON if mouse.is_none() => mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), inst, 0).ok(),
                MOUSE_OFF => { if let Some(m) = mouse.take() { let _ = UnhookWindowsHookEx(m); } }
                _ => {}
            }
        }
        if let Some(m) = mouse.take() { let _ = UnhookWindowsHookEx(m); }
        let _ = UnhookWindowsHookEx(kb);
        THREAD.store(0, Relaxed);
    });
    if installed.recv().is_ok() { *handle = thread.ok(); }
}

pub fn set_tap_ms(ms: u32) { TAP_MS.store(ms, Relaxed); }

/// Stop watching.
pub fn uninstall() {
    let Some(thread) = HANDLE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    post_thread(WM_QUIT);
    let _ = thread.join();
}

fn now_ticks() -> u64 {
    let mut c = 0i64;
    unsafe { let _ = QueryPerformanceCounter(&mut c); }
    c as u64
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let measure = MEASURE.load(Relaxed);
    let t0 = if measure { now_ticks() } else { 0 };
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let down = w.0 as u32 == WM_KEYDOWN || w.0 as u32 == WM_SYSKEYDOWN;
        if k.vkCode == VK_SNAPSHOT.0 as u32 {
            let alone = PRINT.load(Relaxed) && (cfg!(test) || k.flags.0 & LLKHF_INJECTED.0 == 0)
                && ![VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().any(held);
            let (keep, open) = print_event(down, alone, PRINT_TAKEN.load(Relaxed));
            PRINT_TAKEN.store(keep && down, Relaxed);
            if DOWN_AT.load(Relaxed) != 0 { DIRTY.store(true, Relaxed); }
            if open { post_target(); }
            if keep { return LRESULT(1); }
        } else if RCTRL.load(Relaxed) && k.vkCode == VK_RCONTROL.0 as u32 {
            let at = DOWN_AT.load(Relaxed);
            if down {
                let last = LAST_DOWN.swap(k.time, Relaxed);
                if new_press(at, last, k.time) {
                    DOWN_AT.store(k.time | 1, Relaxed);
                    DIRTY.store(false, Relaxed);
                    post_thread(MOUSE_ON);
                }
            } else if at != 0 {
                DOWN_AT.store(0, Relaxed);
                post_thread(MOUSE_OFF);
                let held = k.time.wrapping_sub(at);
                if !DIRTY.load(Relaxed) && held <= TAP_MS.load(Relaxed) {
                    post_target();
                }
            }
        } else if down && DOWN_AT.load(Relaxed) != 0 {
            DIRTY.store(true, Relaxed);
        }
    }
    let r = unsafe { CallNextHookEx(None, code, w, l) };
    if measure { record(now_ticks().wrapping_sub(t0)); }
    r
}

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        match w.0 as u32 {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => DIRTY.store(true, Relaxed),
            _ => {}
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn post_target() {
    unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Relaxed) as _)), TARGET_MSG.load(Relaxed), WPARAM(0), LPARAM(0)); }
}

fn held(k: VIRTUAL_KEY) -> bool { unsafe { GetAsyncKeyState(k.0 as i32) < 0 } }

/// Print went down or up. `alone`: ours to take; `taken`: we already took this press.
/// Returns (keep it from Windows, open the selection).
fn print_event(down: bool, alone: bool, taken: bool) -> (bool, bool) {
    if down { (alone || taken, alone && !taken) } else { (taken, false) }
}

/// Is this down event a new press, not the auto-repeat of a held key?
fn new_press(down_at: u32, last_down: u32, now: u32) -> bool {
    down_at == 0 || now.wrapping_sub(last_down) > REPEAT_GAP_MS
}

fn post_thread(msg: u32) {
    let t = THREAD.load(Relaxed);
    if t != 0 { unsafe { let _ = PostThreadMessageW(t, msg, WPARAM(0), LPARAM(0)); } }
}

fn record(ticks: u64) {
    let ns = ticks.saturating_mul(1_000_000_000) / QPF.load(Relaxed).max(1);
    EVENTS.fetch_add(1, Relaxed);
    SUM_NS.fetch_add(ns, Relaxed);
    MAX_NS.fetch_max(ns, Relaxed);
    HIST[((ns / 250) as usize).min(BUCKETS - 1)].fetch_add(1, Relaxed);
}

pub struct Stats { pub events: u64, pub avg_us: f64, pub p99_us: f64, pub max_us: f64 }

/// Callback cost since the last call (the counters restart). p99 is the upper edge of its
/// 0.25 µs bucket.
pub fn stats() -> Stats {
    let events = EVENTS.swap(0, Relaxed);
    let sum = SUM_NS.swap(0, Relaxed);
    let max = MAX_NS.swap(0, Relaxed);
    let mut p99 = 0.0;
    let want = (events as f64 * 0.99).ceil() as u64;
    let mut acc = 0u64;
    let mut found = events == 0;
    for (i, h) in HIST.iter().enumerate() {
        acc += h.swap(0, Relaxed) as u64;
        if !found && acc >= want { p99 = (i as f64 + 1.0) * 0.25; found = true; }
    }
    Stats { events, avg_us: if events > 0 { sum as f64 / events as f64 / 1000.0 } else { 0.0 }, p99_us: p99, max_us: max as f64 / 1000.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// There is one hook per process: tests that install it take turns.
    static ONE_HOOK: Mutex<()> = Mutex::new(());

    #[test]
    fn missed_release_does_not_eat_the_next_tap() {
        assert!(new_press(0, 0, 5000));
        assert!(!new_press(5001, 5000, 5500), "first repeat");
        assert!(!new_press(5001, 9000, 9033), "held for long");
        assert!(new_press(5001, 5000, 60_000), "the release was missed");
        assert!(!new_press(u32::MAX, u32::MAX - 10, 20), "tick counter wrapped");
    }

    #[test]
    fn print_opens_once_and_combinations_pass() {
        assert_eq!(print_event(true, true, false), (true, true), "pressed");
        assert_eq!(print_event(true, true, true), (true, false), "repeats while held");
        assert_eq!(print_event(false, true, true), (true, false), "released");
        assert_eq!(print_event(true, false, false), (false, false), "Alt+Print and the like");
        assert_eq!(print_event(false, true, false), (false, false), "release of a press that passed");
    }

    #[test]
    fn install_and_uninstall_in_quick_succession() {
        let _alone = ONE_HOOK.lock().unwrap();
        for _ in 0..50 {
            install(HWND::default(), WM_APP, 400);
            assert_ne!(THREAD.load(Relaxed), 0);
            uninstall();
            assert_eq!(THREAD.load(Relaxed), 0);
        }
    }

    /// Real key events (sent by the test) through the installed hook.
    #[test]
    fn print_key_through_windows() {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let key = |vk: VIRTUAL_KEY, up: bool| unsafe {
            let ki = KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
            SendInput(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }], size_of::<INPUT>() as i32);
        };
        let _alone = ONE_HOOK.lock().unwrap();
        unsafe {
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap();
            let opened = || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                let (mut n, mut m) = (0, MSG::default());
                while PeekMessageW(&mut m, Some(hwnd), WM_APP + 9, WM_APP + 9, PM_REMOVE).as_bool() { n += 1; }
                n
            };
            configure(hwnd, WM_APP + 9, false, 400, true);
            key(VK_SNAPSHOT, false);
            key(VK_SNAPSHOT, false);
            key(VK_SNAPSHOT, true);
            assert_eq!(opened(), 1, "one press with a repeat");
            assert!(!PRINT_TAKEN.load(Relaxed));
            for with in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN] {
                key(with, false);
                key(VK_SNAPSHOT, false);
                key(VK_SNAPSHOT, true);
                key(with, true);
            }
            assert_eq!(opened(), 0, "combinations belong to Windows");
            configure(hwnd, WM_APP + 9, false, 400, false);
            key(VK_SNAPSHOT, false);
            key(VK_SNAPSHOT, true);
            assert_eq!(opened(), 0, "switched off");
            let _ = DestroyWindow(hwnd);
        }
    }
}
