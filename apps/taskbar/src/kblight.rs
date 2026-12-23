//! The keyboard's backlight on Samsung laptops: the "Keyboard light" tile of the Control Center.
//!
//! Samsung's background program keeps the level in the registry (users may read it) and steps it with
//! the Fn key: off, 30 %, 60 %, 100 %, off … There is no other open way to set it, so a switch presses
//! that same key until the wanted level is there. Samsung's pipe, driver and registry values are left
//! alone. If the program doesn't answer a press, no second one is sent.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{PCWSTR, w};

const KEY: PCWSTR = w!(r"SOFTWARE\Samsung\SamsungSettings\ModuleKeyboardBacklightLevel");
pub const LEVELS: [&str; 4] = ["Off", "30 %", "60 %", "100 %"];

/// What the tile shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    /// 0 to 3; while a switch is on its way, the level it goes to.
    pub level: u8,
    /// Samsung's program answered the last key press (or none was sent yet).
    pub answers: bool,
}

struct State { want: Option<u8>, busy: bool, answers: bool, error: Option<String> }
static STATE: std::sync::Mutex<State> = std::sync::Mutex::new(State { want: None, busy: false, answers: true, error: None });
fn state() -> std::sync::MutexGuard<'static, State> { STATE.lock().unwrap_or_else(|e| e.into_inner()) }

/// None: no Samsung laptop with such a keyboard.
pub fn read() -> Option<Now> {
    let level = level()?;
    let st = state();
    Some(Now { level: st.want.unwrap_or(level), answers: st.answers })
}

/// What went wrong with the last switch, once.
pub fn take_error() -> Option<String> { state().error.take() }

/// Go to `level`, on a thread of its own. Of several quick taps only the last one counts.
pub fn set(level: u8) {
    let mut st = state();
    st.want = Some(level.min(3));
    if std::mem::replace(&mut st.busy, true) { return; }
    drop(st);
    if std::thread::Builder::new().name("kblight".into()).spawn(work).is_err() { let mut st = state(); st.want = None; st.busy = false; }
}

fn work() {
    let mut presses = 0;
    let answered = loop {
        let now = level();
        {
            let mut st = state();
            // (checked and ended under one lock: a tap in between starts a new thread)
            if st.want == now || now.is_none() { st.want = None; st.busy = false; break true; }
        }
        // two rounds are enough for any tap in between
        if presses == 8 || !press() || !wait_for_change(now) { break false; }
        presses += 1;
    };
    let mut st = state();
    st.answers = answered;
    if !answered {
        st.want = None;
        st.busy = false;
        st.error = Some("Samsung's background program didn't answer, so the keyboard light stays as it is. Signing out and in can help.".into());
    }
    drop(st);
    crate::modules::log(&format!("keyboard light: {:?} after {presses} key presses{}", level(), if answered { "" } else { " (no answer)" }));
    changed();
}

fn wait_for_change(before: Option<u8>) -> bool {
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(30));
        if level() != before { return true; }
    }
    false
}

#[cfg(feature = "buds-test")]
static FAKE: AtomicU32 = AtomicU32::new(1);
#[cfg(feature = "buds-test")]
fn level() -> Option<u8> { Some(FAKE.load(Relaxed) as u8) }
/// Test copy: answers after 0.15 s, or never while the file "kbdead" exists.
#[cfg(feature = "buds-test")]
fn press() -> bool {
    if !std::path::Path::new(r"Z:\tmp\e2e\kbdead").exists() { std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(150)); FAKE.store((FAKE.load(Relaxed) + 1) % 4, Relaxed); changed(); }); }
    true
}

#[cfg(not(feature = "buds-test"))]
fn level() -> Option<u8> {
    let n = |name| crate::perfmode::hklm_text(KEY, name)?.trim().parse::<u32>().ok();
    if n(w!("Support")) != Some(1) { return None; }
    n(w!("Value")).filter(|v| *v <= 3).map(|v| v as u8)
}

/// The key the Fn shortcut makes: scan code E0 2C without a virtual key of its own (0xFF).
#[cfg(not(feature = "buds-test"))]
fn press() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let key = |up: KEYBD_EVENT_FLAGS| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xFF), wScan: 0x2C, dwFlags: KEYEVENTF_EXTENDEDKEY | up, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], std::mem::size_of::<INPUT>() as i32) == 2 }
}

static TARGET: (AtomicIsize, AtomicU32) = (AtomicIsize::new(0), AtomicU32::new(0));

/// Tell the taskbar to look again.
fn changed() { unsafe { let _ = PostMessageW(Some(HWND(TARGET.0.load(Relaxed) as _)), TARGET.1.load(Relaxed), WPARAM(0), LPARAM(0)); } }

/// Post `msg` to `hwnd` whenever the level changes (Fn key, Samsung Settings). Sleeps in between.
pub fn watch(hwnd: HWND, msg: u32) {
    TARGET.0.store(hwnd.0 as isize, Relaxed);
    TARGET.1.store(msg, Relaxed);
    if level().is_none() { return; }
    std::thread::Builder::new().name("kblight-watch".into()).spawn(|| {
        use windows::Win32::System::Registry::*;
        crate::power::eco_thread();
        let mut k = HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, KEY, None, KEY_NOTIFY | KEY_QUERY_VALUE, &mut k) }.is_err() { return; }
        let mut last = level();
        while unsafe { RegNotifyChangeKeyValue(k, false, REG_NOTIFY_CHANGE_LAST_SET, None, false) }.is_ok() {
            let now = level();
            // it moved, so the program is alive
            if now != last { last = now; state().answers = true; changed(); }
        }
        unsafe { let _ = RegCloseKey(k); }
    }).ok();
}
