//! Watching clicks/taps (ripples in the video) and keys (the optional keystroke overlay) while a
//! recording runs. Low-level hooks on their own thread with its own message loop, installed only
//! for the length of a recording and only for what is switched on. They never swallow, change or
//! inject input: every callback ends in CallNextHookEx and does nothing but note a timestamp.
//!
//! Finger taps reach the mouse hook as the mouse clicks Windows synthesises for touch (marked with
//! the MI_WP_SIGNATURE in dwExtraInfo), so they get the One UI blue ripple; pen and mouse clicks
//! get a white one. Touch drags that apps consume as gestures do not produce clicks.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug)]
pub struct Tap { pub x: i32, pub y: i32, pub t: i64, pub touch: bool }

static TAPS: Mutex<VecDeque<Tap>> = Mutex::new(VecDeque::new());
/// (generation, thread id of the running hook thread or 0). `stop` raises the generation, so a hook
/// thread that was still starting sees it is no longer wanted and never keeps its hooks.
static THREAD: Mutex<(u32, u32)> = Mutex::new((0, 0));
static KEY_HWND: AtomicIsize = AtomicIsize::new(0);
static KEY_MSG: AtomicU32 = AtomicU32::new(0);

/// Install the hooks (`taps`: mouse; `keys`: keyboard, posting `msg` with (vk, modifier bits) to `hwnd`).
pub fn start(taps: bool, keys: Option<(HWND, u32)>) {
    stop();
    if !taps && keys.is_none() { return; }
    TAPS.lock().unwrap().clear();
    if let Some((h, m)) = keys { KEY_HWND.store(h.0 as isize, Relaxed); KEY_MSG.store(m, Relaxed); } else { KEY_HWND.store(0, Relaxed); }
    let keys = keys.is_some();
    let generation = THREAD.lock().unwrap().0;
    let _ = std::thread::Builder::new().name("input-hooks".into()).stack_size(64 * 1024).spawn(move || unsafe {
        // low-level hooks that answer late are dropped by Windows: keep this thread snappy
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let inst = GetModuleHandleW(None).ok().map(|m| m.into());
        let m = if taps { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), inst, 0).ok() } else { None };
        let k = if keys { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), inst, 0).ok() } else { None };
        let mut msg = MSG::default();
        // creates this thread's message queue, so `stop` can post to it from here on
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let wanted = {
            let mut t = THREAD.lock().unwrap();
            if t.0 == generation { t.1 = GetCurrentThreadId(); }
            t.0 == generation
        };
        if wanted { while GetMessageW(&mut msg, None, 0, 0).as_bool() {} }
        if let Some(h) = m { let _ = UnhookWindowsHookEx(h); }
        if let Some(h) = k { let _ = UnhookWindowsHookEx(h); }
    });
}

pub fn stop() {
    let t = {
        let mut g = THREAD.lock().unwrap();
        g.0 = g.0.wrapping_add(1);
        std::mem::take(&mut g.1)
    };
    if t != 0 { unsafe { let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0)); } }
    KEY_HWND.store(0, Relaxed);
}

/// Taps newer than `since` (QPC 100 ns), oldest first. Older ones are forgotten.
pub fn taps_since(since: i64, out: &mut Vec<Tap>) {
    out.clear();
    if let Ok(mut q) = TAPS.lock() {
        while q.front().is_some_and(|t| t.t < since) { q.pop_front(); }
        out.extend(q.iter().copied());
    }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        let m = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        const MI_WP_SIGNATURE: usize = 0xFF51_5700;
        let extra = m.dwExtraInfo;
        // pen clicks carry the signature too; bit 7 set marks touch
        let touch = extra & 0xFFFF_FF00 == MI_WP_SIGNATURE && extra & 0x80 != 0;
        // never block the hook: if the record thread holds the lock, this tap is skipped
        if let Ok(mut q) = TAPS.try_lock() {
            if q.len() > 32 { q.pop_front(); }
            q.push_back(Tap { x: m.pt.x, y: m.pt.y, t: crate::sys::qpc_100ns(), touch });
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// Modifier bits posted with a key: 1 Ctrl, 2 Alt, 4 Shift, 8 Win.
unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let hwnd = KEY_HWND.load(Relaxed);
        if hwnd != 0 {
            let down = |v: VIRTUAL_KEY| unsafe { GetAsyncKeyState(v.0 as i32) } < 0;
            let mods = (down(VK_CONTROL) as usize) | (down(VK_MENU) as usize) << 1 | (down(VK_SHIFT) as usize) << 2
                | ((down(VK_LWIN) || down(VK_RWIN)) as usize) << 3;
            unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), KEY_MSG.load(Relaxed), WPARAM(k.vkCode as usize), LPARAM(mods as isize)); }
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stopping right after starting (a recording cancelled at once) must not leave a hook thread.
    #[test]
    fn stop_overtaking_start_leaves_nothing_running() {
        for i in 0..50 {
            start(true, None);
            if i % 2 == 0 { std::thread::sleep(std::time::Duration::from_millis(3)); }
            stop();
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(THREAD.lock().unwrap().1, 0);
        start(true, None);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_ne!(THREAD.lock().unwrap().1, 0);
        stop();
        assert_eq!(THREAD.lock().unwrap().1, 0);
    }
}
