//! The Copilot key of newer laptops opens the helper.
//!
//! The keyboard sends that key as Win + Shift + F23, and Windows would open Copilot. A keyboard hook takes F23 out
//! and sends F24 in its place; F24 is registered as a hotkey of our window, with and without Win and Shift, because
//! another program with a keyboard hook may have held those back. The detour matters: only a real hotkey lets a
//! background program come to the front. The window is told about the key as well, and opens by itself if the hotkey
//! doesn't arrive.
//!
//! Windows drops a hook without a word when it answers late a few times, for example while the PC signs in and is
//! very busy. So the hook is put in place again every half minute.
//!
//! The hook looks at nothing but F23 and passes every other key on at once. It runs on its own thread, so a busy
//! window can't slow down typing, and only while the setting is on.
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::channel;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The hook's thread while it is installed, else 0.
static THREAD: AtomicU32 = AtomicU32::new(0);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static SEEN: AtomicBool = AtomicBool::new(false);
/// Sent to our window for every press of the key.
pub const WM_COPILOT: u32 = WM_APP + 40;

/// The key has been pressed since the helper started.
pub fn seen() -> bool { SEEN.load(Relaxed) }

/// False: Windows refused the hook.
pub fn watch(on: bool, window: HWND) -> bool {
    WINDOW.store(window.0 as isize, Relaxed);
    let running = THREAD.load(Relaxed);
    if on == (running != 0) { return true; }
    if !on {
        THREAD.store(0, Relaxed);
        unsafe { return PostThreadMessageW(running, WM_QUIT, WPARAM(0), LPARAM(0)).is_ok(); }
    }
    let (ready, installed) = channel();
    std::thread::spawn(move || unsafe {
        // Windows drops hooks that answer late
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // creates the queue that WM_QUIT is posted to
        let place = || SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), GetModuleHandleW(None).ok().map(|m| m.into()), 0);
        let hook = place();
        if hook.is_ok() { THREAD.store(GetCurrentThreadId(), Relaxed); }
        let _ = ready.send(hook.is_ok());
        let Ok(mut hook) = hook else { return };
        let _ = SetTimer(None, 0, 30_000, None);
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_TIMER && let Ok(new) = place() {
                let _ = UnhookWindowsHookEx(hook); // fails if Windows had dropped it
                hook = new;
            }
        }
        let _ = UnhookWindowsHookEx(hook);
    });
    installed.recv().unwrap_or(false)
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            if k.vkCode == VK_F23.0 as u32 {
                // no ordinary keyboard has an F23, so it is the Copilot key whatever else is held
                let up = k.flags.contains(LLKHF_UP);
                // The programs that hook the keyboard too get to see the key; only Windows doesn't. Cosmos Taskbar needs
                // it: without it, Win going down and up looks like the Windows key alone, which opens Start.
                CallNextHookEx(None, code, w, l);
                static DOWN: AtomicBool = AtomicBool::new(false);
                // a held key repeats: once is enough, or the window would open and close in turns
                if DOWN.swap(!up, Relaxed) && !up { return LRESULT(1); }
                let key = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_F24, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
                SendInput(&[key], size_of::<INPUT>() as i32);
                if !up {
                    SEEN.store(true, Relaxed);
                    let _ = PostMessageW(Some(HWND(WINDOW.load(Relaxed) as _)), WM_COPILOT, WPARAM(0), LPARAM(0));
                }
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}
