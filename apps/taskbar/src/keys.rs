//! Keyboard: Right Ctrl tapped on its own or the Print key starts Cosmos Select, Left Alt+Space opens the search,
//! and the Fn-key self-test log.
//!
//! The low-level keyboard hook only *observes*, with exceptions: a lone Win press (kept from
//! Windows so its Start can't open, given back when another key follows), Win+N while our notification center replaces Windows', Print on its own (Windows would open its
//! Snipping Tool; Alt+, Ctrl+, Shift+ and Win+Print pass), Alt+Tab and every key pressed while our
//! switcher is open, Win+arrow in shell mode (snap.rs), and the Space of Left Alt+Space
//! (and its key-up) is swallowed (decided in keys_logic.rs: Windows' own Alt flag and the real
//! key states must agree, so a missed Alt key-up can never turn a plain Space into Alt+Space), so the foreground app's window menu doesn't open as well. Right
//! Alt / AltGr+Space, Ctrl+Alt+Space and Win combinations pass untouched. Alt+Space isn't taken while
//! a full-screen game, a Cosmos Play stream or a remote desktop is in front, Win only not from the
//! latter two (another PC's desktop). Everything
//! else (volume/brightness/media keys, F-keys, Samsung's Fn shortcuts) is passed on
//! with CallNextHookEx exactly as before. The hook is installed only while one of these is on.
//!
//! The hook has a thread of its own. Windows waits only a moment for a low-level hook and then
//! hands the key on as if there were none, so on the UI thread a key pressed while the bar was busy
//! (drawing the Start menu it had just opened) could slip through to Windows.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Posted to the bar when Right Ctrl was tapped alone or Print pressed: Cosmos Select.
pub const WM_RCTRL_TAP: u32 = WM_APP + 20;
/// Posted to the bar when the self-test log has new entries.
pub const WM_KEYLOG: u32 = WM_APP + 21;
/// The Windows key was tapped on its own (opens the Cosmos Start menu).
pub const WM_WIN_TAP: u32 = WM_APP + 22;
/// Left Alt+Space: toggle the search.
pub const WM_ALT_SPACE: u32 = WM_APP + 23;
/// A key of the Alt+Tab switcher; WPARAM: its place in `SwitchAct::ALL`.
pub const WM_SWITCH: u32 = WM_APP + 25;
/// Win+N while our notification center replaces Windows'.
pub const WM_WIN_N: u32 = WM_APP + 24;

static TARGET: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone)]
pub struct LogEntry { pub at: Instant, pub source: &'static str, pub what: String }

struct State {
    rctrl: bool,
    /// Print on its own starts Cosmos Select; we kept its press from Windows.
    print: bool,
    print_was: crate::keys_logic::PrintState,
    print_at: Option<Instant>,
    /// Shell mode (no Explorer): a lone Win opens our Start menu, nothing to keep from Windows.
    win: bool,
    /// Cosmos Start menu with Explorer running: a lone Win is kept from Windows completely, so its
    /// own Start can't open. When another key follows, Win's press is injected first, so every
    /// Win+X shortcut (Win+D, Win+Shift+S, Win+V, Win+., Win+number…) works; Win+L locks directly.
    win_start: bool,
    win_held: bool,
    win_armed: bool,
    /// Win's press was kept from Windows .
    win_kept: bool,
    /// …and it was the right one.
    win_right: bool,
    /// Win's last press or auto-repeat (it repeats while held, so silence means released).
    win_seen: Option<Instant>,
    logging: bool,
    alt_space: bool,
    /// Left Alt is held: this event's own key from the event, the others from GetAsyncKeyState
    /// (an extra check for Left Alt+Space; it can't stick because it is resynced every event).
    lalt: bool,
    /// We swallowed this Space press: swallow its repeats and its release too.
    space_taken: bool,
    /// Win+N opens our notification center instead of Windows'.
    win_n: bool,
    n_taken: bool,
    /// Win+arrow (shell mode): the arrow keys we kept from Windows, one bit each.
    arrows: u8,
    /// Our Alt+Tab replaces Windows'; it is open; the presses it kept (their releases follow them).
    alt_tab: bool,
    switching: bool,
    switch_taken: [u64; 4],
    /// Right Ctrl pressed and nothing else since.
    armed: Option<Instant>,
    log: VecDeque<LogEntry>,
}

/// Shared by the hook's thread and the UI thread; held only for moments, never across a call that
/// can run the hook again.
static ST: Mutex<State> = Mutex::new(State { rctrl: false, print: false, print_was: crate::keys_logic::PrintState { taken: false, seen: false }, print_at: None, win: false, win_start: false, win_held: false, win_armed: false, win_kept: false, win_right: false, win_seen: None, logging: false, alt_space: false, lalt: false, space_taken: false, win_n: false, n_taken: false, arrows: 0, alt_tab: false, switching: false, switch_taken: [0; 4], armed: None, log: VecDeque::new() });

/// The state, also after a panic in the hook (which is caught there).
fn state() -> MutexGuard<'static, State> { ST.lock().unwrap_or_else(|e| e.into_inner()) }

/// For the log: Win presses the hook has seen, and how late it saw the last one (ms).
static WIN_PRESSES: AtomicU32 = AtomicU32::new(0);
static WIN_LAG: AtomicU32 = AtomicU32::new(0);
/// Windows itself registered a Win press (one we didn't keep from it).
static WIN_LEAKED: AtomicBool = AtomicBool::new(false);

/// One log line's worth of evidence on the last Win presses. Asking resets the "Windows saw" part.
pub fn win_report() -> String {
    held(VK_LWIN);
    held(VK_RWIN);
    format!("press {} seen by the hook after {} ms, Windows saw a Win press: {}", WIN_PRESSES.load(Ordering::Relaxed), WIN_LAG.load(Ordering::Relaxed),
        if WIN_LEAKED.swap(false, Ordering::Relaxed) { "yes" } else { "no" })
}

/// A key as the keyboard sends it: virtual key and scan code (many Fn keys share 0xFF), extended or not.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Key { pub vk: u32, pub scan: u32, #[serde(default)] pub ext: bool }

impl Key {
    pub fn name(self) -> String { if self.vk == 0xFF { format!("Fn key 0x{:02X}", self.scan) } else { vk_name(self.vk) } }
}

/// The extra key for Cosmos Select; and the choice of one: wanted, then the key pressed.
static EXTRA: Mutex<Option<Key>> = Mutex::new(None);
static PICKING: AtomicBool = AtomicBool::new(false);
static PICKED: Mutex<Option<Key>> = Mutex::new(None);
/// Posted to the bar: a key was picked (`picked`), or Esc ended it.
pub const WM_PICKED: u32 = WM_APP + 46;

pub fn set_extra(k: Option<Key>) { *EXTRA.lock().unwrap_or_else(|e| e.into_inner()) = k; }
fn extra() -> Option<Key> { *EXTRA.lock().unwrap_or_else(|e| e.into_inner()) }
/// A key that was pressed while choosing and can't be used (0: none), shown in the settings only.
static REFUSED: AtomicU32 = AtomicU32::new(0);
pub fn pick(on: bool) { REFUSED.store(0, Ordering::Relaxed); PICKING.store(on, Ordering::Relaxed); }
pub fn refused() -> Option<String> { Some(REFUSED.load(Ordering::Relaxed)).filter(|v| *v != 0).map(vk_name) }
pub fn picking() -> bool { PICKING.load(Ordering::Relaxed) }
pub fn picked() -> Option<Key> { PICKED.lock().unwrap_or_else(|e| e.into_inner()).take() }

pub fn vk_name(vk: u32) -> String {
    let n = match vk {
        0xAD => "Volume mute", 0xAE => "Volume down", 0xAF => "Volume up",
        0xB0 => "Media next", 0xB1 => "Media previous", 0xB2 => "Media stop", 0xB3 => "Media play/pause",
        0xB4 => "Launch mail", 0xB5 => "Launch media", 0xB6 => "Launch app 1", 0xB7 => "Launch app 2",
        0xA6..=0xAC => "Browser key", 0x2C => "Print Screen", 0x2D => "Insert", 0x13 => "Pause", 0x91 => "Scroll Lock", 0x21 => "Page Up", 0x22 => "Page Down", 0x23 => "End", 0x24 => "Home", 0x2E => "Delete", 0x5D => "Menu", 0x5B => "Left Win", 0x5C => "Right Win",
        0xA2 => "Left Ctrl", 0xA3 => "Right Ctrl", 0xA4 => "Left Alt", 0xA5 => "Right Alt", 0xFF => "OEM/Fn (0xFF)",
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => return format!("{}", vk as u8 as char),
        _ => return format!("VK 0x{vk:02X}"),
    };
    n.into()
}

/// APPCOMMAND names (from HSHELL_APPCOMMAND / WM_APPCOMMAND).
pub fn appcommand_name(cmd: u32) -> String {
    let n = match cmd {
        8 => "Volume mute", 9 => "Volume down", 10 => "Volume up", 11 => "Media next", 12 => "Media previous",
        13 => "Media stop", 14 => "Media play/pause", 15 => "Launch mail", 16 => "Launch media", 17 => "Launch app 1",
        18 => "Launch app 2", 24 => "Mic volume mute", 25 => "Mic volume down", 26 => "Mic volume up",
        44 => "Mic on/off toggle", 46 => "Media play", 47 => "Media pause", 48 => "Media record",
        _ => return format!("APPCOMMAND {cmd}"),
    };
    n.into()
}

pub fn log(source: &'static str, what: String) {
    let logged = {
        let mut s = state();
        if s.logging {
            s.log.push_front(LogEntry { at: Instant::now(), source, what });
            s.log.truncate(60);
        }
        s.logging
    };
    if logged { unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), WM_KEYLOG, WPARAM(0), LPARAM(0)); } }
}

pub fn entries() -> Vec<LogEntry> { state().log.iter().cloned().collect() }
pub fn logging() -> bool { state().logging }

/// The unassigned key the hook injects (between Win's press and release, or Alt's).
const VK_SPARE: u16 = 0xE8;

/// Inject VK_SPARE down + up. Returns false when Windows refused the input.
fn send_spare() -> bool {
    let key = |up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(VK_SPARE), wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32) == 2 }
}

/// Silence from a held Win key (it auto-repeats) after which its release must have been missed.
const WIN_STALE_MS: u128 = 2500;
/// A held key repeats faster than this (Windows' longest first delay is one second).
const PRINT_REPEAT_MS: u128 = 1200;

/// Press Esc (closes Windows' Start when it is the window in front).
pub fn send_escape() {
    let key = |up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_ESCAPE, wScan: 1, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32); }
}

fn post(msg: u32) { unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), msg, WPARAM(0), LPARAM(0)); } }

/// What one hook call decided (acted on only after the state's borrow has ended: SendInput runs
/// this same hook again, synchronously, for the injected keys; 0.3.4 crashed exactly there).
#[derive(Default)]
struct Decision { tap: bool, print: bool, win_tap: bool, replay: Option<bool>, lock: bool, alt_space: bool, win_n: bool, snap: Option<(crate::snap_logic::Key, bool)>, switch: Option<(crate::keys_logic::SwitchAct, bool)>, swallow: bool, entry: Option<String>, note: Option<String> }

thread_local! {
    /// The hook body is running (a panic in it is caught there, see `catching`).
    static IN_HOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The hook body holds the state right now (on this thread).
    static DECIDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For the panic hook: this panic happens inside the keyboard hook, which catches it and passes
/// the key on, so the bar keeps running (no taskbar restore, no exit).
pub fn catching() -> bool { IN_HOOK.with(|c| c.get()) }

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // a bug in here must never unwind into Windows (that aborts the process): pass the key on
        let outer = IN_HOOK.with(|c| c.replace(true));
        let r = std::panic::catch_unwind(|| unsafe { hook_body(w, l) });
        IN_HOOK.with(|c| c.set(outer));
        match r {
            Ok(true) => return LRESULT(1),
            Ok(false) => {}
            Err(_) => crate::modules::log("keys: the keyboard hook hit a bug; the key was passed on"),
        }
    }
    // never swallow anything else: Fn, media, volume and brightness keys must reach Windows and Samsung's tools
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// One key event. Returns true to swallow it.
unsafe fn hook_body(w: WPARAM, l: LPARAM) -> bool {
    let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
    let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let injected = k.flags.0 & LLKHF_INJECTED.0 != 0;
    // our own spare key comes back through here while SendInput runs: not ours to judge
    if injected && k.vkCode == VK_SPARE as u32 { return false; }
    let mut d = Decision::default();
    // re-entered while the block below still holds the state (shouldn't happen): pass it on
    if DECIDING.with(|c| c.get()) { return false; }
    let key = Key { vk: k.vkCode, scan: k.scanCode, ext: k.flags.0 & LLKHF_EXTENDED.0 != 0 };
    // Settings asked for the next key that isn't one for typing (Esc: none)
    if down && picking() && (key.vk == VK_ESCAPE.0 as u32 || key.vk == VK_SNAPSHOT.0 as u32 || crate::keys_logic::may_open_select(key.vk)) {
        pick(false);
        if key.vk != VK_ESCAPE.0 as u32 {
            // (its release belongs to this press: it mustn't open Select already)
            let mut s = state();
            s.print_was = crate::keys_logic::PrintState { taken: true, seen: true };
            s.print_at = Some(Instant::now());
            drop(s);
            *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
        }
        post(WM_PICKED);
        return true;
    }
    if down && picking() { REFUSED.store(key.vk, Ordering::Relaxed); post(WM_KEYLOG); }
    let own = extra() == Some(key);
    {
        /// Also cleared when the block panics.
        struct Done;
        impl Drop for Done { fn drop(&mut self) { DECIDING.with(|c| c.set(false)); } }
        DECIDING.with(|c| c.set(true));
        let _done = Done;
        let mut s = state();
        // Left Alt: resynced from the real key state on every event, so a missed key-up can't
        // leave it stuck (only the current event's own key lags in GetAsyncKeyState here)
        s.lalt = if k.vkCode == VK_LMENU.0 as u32 { down } else { held(VK_LMENU) };
        if s.alt_tab && k.vkCode < 256 {
            use crate::keys_logic::{SwitchKey, switch_event};
            let (word, bit) = (k.vkCode as usize / 64, 1u64 << (k.vkCode % 64));
            // (this event's own key lags in the real key state)
            let own = |vk: VIRTUAL_KEY| if k.vkCode == vk.0 as u32 { down } else { held(vk) };
            if s.switching || down && k.vkCode == VK_TAB.0 as u32 || s.switch_taken[word] & bit != 0 {
                let sk = SwitchKey {
                    vk: k.vkCode, down, injected, alt: own(VK_LMENU) || own(VK_RMENU), shift: held(VK_SHIFT),
                    other: held(VK_CONTROL) || held(VK_LWIN) || held(VK_RWIN) || (s.win_kept && s.win_seen.is_some_and(|t| t.elapsed().as_millis() <= WIN_STALE_MS)),
                };
                let was = s.switching;
                let (open, keep, act) = switch_event(was, sk, remote_in_front);
                s.switching = open;
                if down { if keep { s.switch_taken[word] |= bit; } else { s.switch_taken[word] &= !bit; } }
                else if s.switch_taken[word] & bit != 0 { s.switch_taken[word] &= !bit; d.swallow = true; }
                d.swallow |= keep;
                d.switch = act.map(|a| (a, open && !was));
            }
        }
        if down && OFFERING.load(Ordering::Relaxed) && !d.swallow && !(0xA0..=0xA5).contains(&k.vkCode) {
            d.switch = Some((crate::keys_logic::SwitchAct::Cancel, false));
            d.swallow = k.vkCode == VK_ESCAPE.0 as u32;
        }
        if s.alt_space && !d.swallow && k.vkCode == VK_SPACE.0 as u32 {
            use crate::keys_logic::{SpaceAct, SpaceDown, space_event};
            let mut sd = SpaceDown {
                injected, alt_flag: k.flags.0 & LLKHF_ALTDOWN.0 != 0, lalt: held(VK_LMENU), ralt: held(VK_RMENU),
                ctrl: held(VK_CONTROL), win: held(VK_LWIN) || held(VK_RWIN), tracked_lalt: s.lalt, game: false,
            };
            // the (more costly) game check only when everything else says Left Alt+Space
            if down && crate::keys_logic::is_alt_space(sd) { sd.game = game_in_front(); }
            let (act, taken) = space_event(down, s.space_taken, sd);
            s.space_taken = taken;
            match act {
                SpaceAct::Pass => {}
                SpaceAct::Swallow => d.swallow = true,
                SpaceAct::Open => { d.swallow = true; d.alt_space = true; }
            }
        }
        if s.win_n && k.vkCode == 'N' as u32 {
            // (a Win press we kept from Windows counts too)
            let win = held(VK_LWIN) || held(VK_RWIN) || (s.win_kept && s.win_seen.is_some_and(|t| t.elapsed().as_millis() <= WIN_STALE_MS));
            let other = held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT);
            let game = down && win && !other && remote_in_front();
            let (swallow, open, taken) = crate::toast_logic::win_n(down, win, other, injected, game, s.n_taken);
            s.n_taken = taken;
            d.swallow |= swallow;
            d.win_n = open;
        }
        if (0x25..=0x28).contains(&k.vkCode) && (s.arrows != 0 || down && s.win_start && crate::shellmode::active()) {
            use crate::snap_logic::Key;
            let bit = 1u8 << (k.vkCode - 0x25);
            // (a Win press we kept from Windows counts too, and each arrow shows that it is still held)
            let win = held(VK_LWIN) || held(VK_RWIN) || (s.win_kept && s.win_seen.is_some_and(|t| t.elapsed().as_millis() <= WIN_STALE_MS));
            let key = [Key::Left, Key::Up, Key::Right, Key::Down][(k.vkCode - 0x25) as usize];
            let shift = held(VK_SHIFT);
            let other = held(VK_CONTROL) || held(VK_MENU) || shift && matches!(key, Key::Up | Key::Down);
            let theirs = down && win && !other && (!crate::snap::on() || remote_in_front());
            let (swallow, act, taken) = crate::snap_logic::arrow_event(down, win, other, injected, theirs, s.arrows & bit != 0);
            s.arrows = if taken { s.arrows | bit } else { s.arrows & !bit };
            if swallow && down && s.win_kept { s.win_seen = Some(Instant::now()); }
            d.swallow |= swallow;
            if act { d.snap = Some((key, shift)); }
        }
        if s.print && k.vkCode == VK_SNAPSHOT.0 as u32 || own {
            // (a Win press we kept from Windows counts too)
            let other = held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT) || held(VK_LWIN) || held(VK_RWIN)
                || (s.win_kept && s.win_seen.is_some_and(|t| t.elapsed().as_millis() <= WIN_STALE_MS));
            let late = s.print_at.is_none_or(|t| t.elapsed().as_millis() > PRINT_REPEAT_MS);
            if down { s.print_at = Some(Instant::now()); }
            let remote = !other && remote_in_front();
            // (an injected one counts too: drivers and keyboard tools send Fn keys that way)
            let (swallow, open, st) = crate::keys_logic::print_key(crate::keys_logic::Print { down, other, remote, late }, s.print_was);
            s.print_was = st;
            d.swallow |= swallow;
            d.print = open;
            d.note = Some(format!("keys: {} {}{}{}{}{}", if own { "the chosen key" } else { "Print" }, if down { "down" } else { "up" }, if injected { ", injected" } else { "" }, if other { ", with another key" } else { "" },
                if remote { ", for another PC" } else { "" }, if open { ": Cosmos Select" } else { "" }));
        } else if down && matches!(k.vkCode, 0x13 | 0x2D | 0x91 | 0x7C..=0x87 | 0xB4..=0xB7 | 0xE9..=0xFF) {
            // keys that never type anything: what a laptop's Fn keys send
            d.note = Some(format!("keys: special key 0x{:02X}, scan 0x{:02X}{}", k.vkCode, k.scanCode, if injected { ", injected" } else { "" }));
        }
        if s.rctrl && !injected {
            if k.vkCode == VK_RCONTROL.0 as u32 {
                // (a press while it isn't down yet is a new one, also when the last release never
                // reached us: lock screen, an administrator's window)
                if down { if s.armed.is_none() || !held(VK_RCONTROL) { s.armed = Some(Instant::now()); } }
                else if let Some(t) = s.armed.take() { d.tap = t.elapsed().as_millis() < 600; }
            } else if down { s.armed = None; } // a combination like RCtrl+C: not a tap
        }
        if (s.win || s.win_start) && !injected {
            // a lone Win press (down + up, no other key between) opens our Start menu
            let is_win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
            use crate::keys_logic::{WinKey, WinState, win_event};
            let st = WinState { held: s.win_held, armed: s.win_armed, kept: s.win_kept };
            let was_down = held(VK_LWIN) || held(VK_RWIN);
            // looked up only on Win's first press. Another PC's desktop keeps the Win key; a game,
            // a video or any other full-screen app doesn't: there Windows' own Start would open
            let stale = s.win_seen.is_none_or(|t| t.elapsed().as_millis() > WIN_STALE_MS);
            let first = is_win && down && !(st.held && if st.kept { !stale } else { was_down });
            let game = first && !own_in_front() && remote_in_front();
            if is_win { s.win_seen = Some(Instant::now()); }
            if first {
                WIN_PRESSES.fetch_add(1, Ordering::Relaxed);
                WIN_LAG.store(unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(k.time), Ordering::Relaxed);
            }
            // N of Win+N was taken above: Windows needs no Win for it, only the tap is off
            let (st, act) = if d.swallow && !is_win { (WinState { armed: false, ..st }, Default::default()) }
                else { win_event(st, WinKey { is_win, down, shell: s.win, game, was_down, stale }) };
            s.win_held = st.held;
            s.win_armed = st.armed;
            s.win_kept = st.kept;
            if is_win && down && act.swallow { s.win_right = k.vkCode == VK_RWIN.0 as u32; }
            d.win_tap = act.tap;
            d.swallow |= act.swallow;
            if act.replay {
                // Windows refuses Win+L with an injected Win: lock directly (the lock screen gets
                // the releases, so start over)
                if k.vkCode == 'L' as u32 { d.lock = true; d.swallow = true; s.win_held = false; }
                else { d.replay = Some(s.win_right); }
            }
        }
        if s.logging {
            d.entry = Some(format!("{} {} (scan 0x{:02X}{}{})", vk_name(k.vkCode), if down { "down" } else { "up" }, k.scanCode,
                if k.flags.0 & LLKHF_EXTENDED.0 != 0 { ", extended" } else { "" }, if injected { ", injected" } else { "" }));
        }
    }
    // (for the log)
    if k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32 { crate::wintrace::win_key(down, injected, k.scanCode, k.dwExtraInfo, d.swallow); }
    else { crate::wintrace::note(if injected { "another key, INJECTED" } else { "another key" }); }
    // the state is free again: now the calls that can run this hook again or touch other state
    if let Some(right) = d.replay {
        let vk = if right { VK_RWIN } else { VK_LWIN };
        let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: KEYEVENTF_EXTENDEDKEY, time: 0, dwExtraInfo: 0 } } };
        unsafe { SendInput(&[i], std::mem::size_of::<INPUT>() as i32); }
    }
    if d.lock { unsafe { let _ = crate::ffi::LockWorkStation(); } }
    if let Some(e) = d.entry { log("key", e); }
    // (for taskbar.log: only the first ones of a run)
    static NOTES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if let Some(n) = d.note && NOTES.fetch_add(1, Ordering::Relaxed) < 40 { write_down(n); }
    if d.win_tap { post(WM_WIN_TAP); }
    if d.tap || d.print { post(WM_RCTRL_TAP); }
    if d.win_n {
        // Windows doesn't see the swallowed N: without another key, releasing Win would look like
        // a lone tap and open its Start menu
        send_spare();
        post(WM_WIN_N);
    }
    if let Some((act, opened)) = d.switch {
        // (as below: releasing Alt alone would put the app in front into its menu bar)
        if opened { send_spare(); }
        let n = crate::keys_logic::SwitchAct::ALL.iter().position(|a| *a == act).unwrap_or(0);
        unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), WM_SWITCH, WPARAM(n), LPARAM(0)); }
    }
    if let Some((key, shift)) = d.snap {
        send_spare();
        crate::snap::press(key, shift);
    }
    if d.alt_space {
        // a harmless unassigned key between Alt's press and release, so releasing Alt alone
        // doesn't focus the app's menu bar (the trick PowerToys uses)
        send_spare();
        post(WM_ALT_SPACE);
    }
    d.swallow
}

/// Into taskbar.log from a thread of its own: the disk can take longer than Windows waits for a hook.
fn write_down(line: String) {
    static TX: std::sync::OnceLock<Option<std::sync::mpsc::Sender<String>>> = std::sync::OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::Builder::new().name("key-notes".into()).stack_size(128 << 10).spawn(move || for l in rx { crate::modules::log(&l); }).ok().map(|_| tx)
    });
    if let Some(tx) = tx { let _ = tx.send(line); }
}

/// Windows for the other half are on offer (switcher.rs): Esc only closes them, any other key too
/// but goes on to the app in front.
pub static OFFERING: AtomicBool = AtomicBool::new(false);

/// Is a Win key down, also one that Windows doesn't know about?
pub fn win_held() -> bool { state().win_held || held(VK_LWIN) || held(VK_RWIN) }

/// Send the bar a message without content, from any thread.
pub fn tell(msg: u32) { post(msg); }

/// The switcher closed by itself (a click, Alt's release was missed): the keys are free again.
pub fn switch_closed() { state().switching = false; }

pub fn alt_held() -> bool { held(VK_MENU) }

/// One of this process's own windows has the keyboard (the open Start menu, search, a panel).
fn own_in_front() -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)); }
    pid == std::process::id()
}

fn held(vk: VIRTUAL_KEY) -> bool {
    let k = unsafe { GetAsyncKeyState(vk.0 as i32) };
    // the low bit: pressed since the last call (keys the hook swallowed don't count)
    if k & 1 != 0 && (vk == VK_LWIN || vk == VK_RWIN) { WIN_LEAKED.store(true, Ordering::Relaxed); }
    k < 0
}

/// Another PC's desktop has the keyboard, so Win and Win+N belong to that PC: a stream (Galaxy
/// Play, Moonlight), or a remote desktop in full screen (in a window its Win key stays here).
pub fn remote_in_front() -> bool { front(false) }

/// A full-screen game or video, a stream or a remote desktop has the keyboard: their own Alt+Space
/// must reach them. Only evaluated when Left Alt+Space is pressed.
fn game_in_front() -> bool { front(true) }

fn front(games: bool) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || crate::shell::is_desktop_window(fg) { return false; }
    let class = crate::shell::class_of(fg);
    let exe = crate::shell::window_exe(fg).to_lowercase();
    let exe = exe.rsplit('\\').next().unwrap_or_default();
    // full-screen and borderless full-screen windows; a maximized app is not one of them
    crate::keys_logic::keeps_keys(&class, exe, games, || crate::fullscreen::window_is_full(fg))
}

/// Posted to the hook's thread: look at `WANT` again; WPARAM 1 = replace the hook with a new one.
const WM_HOOK: u32 = WM_APP;

/// How often the hook is put in place anew. Windows drops a hook that answered late a few times (a
/// busy sign-in, standby, little battery) and tells nobody: Print, Alt+Tab and the Win key would
/// be dead until the next sign-in.
const RENEW_MS: u32 = 10_000;

/// Is the hook wanted? The thread's id, once it runs.
static WANT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Start the hook's thread (once): it installs or removes the hook as `WANT` says, whenever WM_HOOK
/// comes, and otherwise only serves it. Nobody waits for it: right after a sign-in Windows can take
/// seconds to let a new thread run while others load their DLLs, and the taskbar stood still so long.
pub fn start_thread() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let spawned = std::thread::Builder::new().name("keyboard-hook".into()).spawn(|| unsafe {
            use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let mut m = MSG::default();
            // makes the message queue, so nothing posted to this thread gets lost
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            let mut h = HHOOK::default();
            let mut fresh = false;
            let mut dropped = 0u32;
            SetTimer(None, 0, RENEW_MS, None);
            loop {
                // the new one first, so that no key falls in between
                if fresh && !h.is_invalid() && let Ok(new) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) {
                    if let Err(e) = UnhookWindowsHookEx(h) {
                        dropped += 1;
                        if dropped <= 20 { write_down(format!("keys: Windows had dropped our keyboard hook ({e}); it is back, time {dropped}")); }
                    }
                    h = new;
                }
                let want = WANT.load(Ordering::SeqCst);
                if want && h.is_invalid() {
                    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) {
                        Ok(new) => h = new,
                        Err(e) => crate::modules::log(&format!("keys: Windows refused the keyboard hook ({e})")),
                    }
                } else if !want && !h.is_invalid() {
                    let _ = UnhookWindowsHookEx(h);
                    h = HHOOK::default();
                }
                // until the next WM_HOOK (the hook itself is called inside GetMessageW)
                loop {
                    if GetMessageW(&mut m, None, 0, 0).0 <= 0 { return; }
                    if m.message == WM_HOOK && m.hwnd.is_invalid() { fresh = m.wParam.0 == 1; break; }
                    if m.message == WM_TIMER && m.hwnd.is_invalid() { fresh = true; break; }
                }
            }
        });
        if let Err(e) = spawned { crate::modules::log(&format!("keys: no thread for the keyboard hook ({e})")); }
    });
}

/// Install or remove the hook to match what is wanted.
pub fn configure(target: HWND, rctrl: bool, print: bool, logging: bool, alt_space: bool, win_start: bool, win_n: bool, alt_tab: bool) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    let want = {
        let mut s = state();
        s.rctrl = rctrl;
        s.print = print;
        if !print && extra().is_none() { s.print_was = Default::default(); }
        s.alt_space = alt_space;
        if !alt_space { s.space_taken = false; }
        s.win_n = win_n;
        if !win_n { s.n_taken = false; }
        s.alt_tab = alt_tab;
        if !alt_tab { s.switching = false; s.switch_taken = [0; 4]; }
        // with Windows' app host its Start could still open: keep a lone Win from it as well
        s.win = crate::shellmode::active() && !crate::shellmode::host_is_shell();
        s.win_start = win_start || crate::shellmode::active();
        if !s.win_start && !s.win { s.win_armed = false; s.win_held = false; s.win_kept = false; }
        if logging && !s.logging { s.log.clear(); }
        s.logging = logging;
        rctrl || print || extra().is_some() || picking() || logging || s.win || alt_space || s.win_start || win_n || alt_tab
    };
    WANT.store(want, Ordering::SeqCst);
    start_thread();
    tell_thread(false);
}

/// Put the hook in place anew, in case Windows has dropped it (it doesn't tell).
pub fn renew() { tell_thread(true); }

/// (Not running yet: it reads WANT itself when it starts.)
fn tell_thread(fresh: bool) {
    let t = THREAD.load(Ordering::SeqCst);
    if t != 0 { unsafe { let _ = PostThreadMessageW(t, WM_HOOK, WPARAM(fresh as usize), LPARAM(0)); } }
}
