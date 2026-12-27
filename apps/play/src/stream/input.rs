//! Stream input: keyboard (low-level hook while the stream window is in front, so Win, Alt+Tab and
//! friends reach the host), mouse (relative raw-input deltas for games, absolute for desktops),
//! touchscreen (Moonlight's trackpad / direct / native multi-touch modes) and pen.
//!
//! Shortcuts (same as Moonlight; never sent to the host):
//!   Ctrl+Alt+Shift+Q  disconnect          Ctrl+Alt+Shift+Z  toggle capturing system keys
//!   Ctrl+Alt+Shift+S  stats overlay       Ctrl+Alt+Shift+X  full screen / window
//!   Ctrl+Alt+Shift+M  mouse mode          Ctrl+Alt+Shift+D  minimise
//!   Ctrl+Alt+Shift+V  type this device's clipboard text on the host
//! Touch: three-finger tap toggles the overlay in every touch mode.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::ffi::*;
use crate::config::{MouseMode, TouchMode};

/// What the input layer asks the UI to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action { Disconnect, QuitAndDisconnect, ToggleOverlay, ToggleFullscreen, ToggleMouseMode, Minimize, Paste, CaptureChanged(bool) }

static NOTIFY: OnceLock<Box<dyn Fn(Action) + Send + Sync>> = OnceLock::new();
fn notify(a: Action) { if let Some(f) = NOTIFY.get() { f(a); } }
/// Set once at start-up: how input actions reach the UI thread.
pub fn set_notify(f: impl Fn(Action) + Send + Sync + 'static) { let _ = NOTIFY.set(Box::new(f)); }

static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
/// Stream input is live (session running, overlay not taking the pointer).
static LIVE: AtomicBool = AtomicBool::new(false);
static CAPTURE_SYSTEM: AtomicBool = AtomicBool::new(true);

struct Touch { id: u32, start: (f32, f32), last: (f32, f32) }

struct State {
    mouse: MouseMode,
    touch: TouchMode,
    native_ok: bool,
    pen_ok: bool,
    /// Video area in client pixels (x0, y0, x1, y1) and the stream size.
    rect: [f32; 4],
    stream: (u32, u32),
    keys: [bool; 256],
    combo_keys: [bool; 256],
    touches: Vec<Touch>,
    max_fingers: usize,
    gesture_t0: Option<Instant>,
    moved: bool,
    /// Mouse buttons the host thinks are held (bit = button number), from mouse, touch and pen.
    buttons: u8,
    left_down: bool,
    last_tap: Option<(Instant, (f32, f32))>,
    dragging: bool,
    scroll_acc: (f32, f32),
    wheel_acc: (f32, f32),
    /// The pen's tip is on the screen (as a pen or as a mouse button).
    pen_down: bool,
}

impl State {
    fn new(mouse: MouseMode, touch: TouchMode, stream: (u32, u32)) -> State {
        State { mouse, touch, native_ok: true, pen_ok: true, rect: [0.0, 0.0, stream.0 as f32, stream.1 as f32], stream,
            keys: [false; 256], combo_keys: [false; 256], touches: vec![], max_fingers: 0, gesture_t0: None, moved: false, buttons: 0, left_down: false,
            last_tap: None, dragging: false, scroll_acc: (0.0, 0.0), wheel_acc: (0.0, 0.0), pen_down: false }
    }

    /// Press or release a mouse button on the host, remembering what is held.
    fn button(&mut self, button: i32, down: bool) {
        let bit = 1u8 << button;
        if down { self.buttons |= bit; } else if self.buttons & bit == 0 { return; } else { self.buttons &= !bit; }
        unsafe { LiSendMouseButtonEvent(if down { BUTTON_ACTION_PRESS } else { BUTTON_ACTION_RELEASE }, button) };
    }

    fn click(&mut self, button: i32) { self.button(button, true); self.button(button, false); }

    /// End a one-finger drag (direct or trackpad mode).
    fn end_drag(&mut self) {
        if self.left_down || self.dragging { self.button(BUTTON_LEFT, false); }
        (self.left_down, self.dragging) = (false, false);
    }
}

static ST: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> { ST.lock().unwrap().as_mut().map(f) }

// ------------------------------------------------------------------------------------------------
// session start / stop

/// Start capturing for a stream shown in `hwnd`.
pub fn begin(hwnd: HWND, mouse: MouseMode, touch: TouchMode, capture_system: bool, stream: (u32, u32)) {
    HWND_RAW.store(hwnd.0 as isize, Ordering::Release);
    CAPTURE_SYSTEM.store(capture_system, Ordering::Release);
    *ST.lock().unwrap() = Some(State::new(mouse, touch, stream));
    unsafe { let _ = SetWindowSubclass(hwnd, Some(subclass), 0x6750, 0); }
    hook_thread_start();
    // live once the connection is up (set_live)
}

pub fn end() {
    LIVE.store(false, Ordering::Release);
    release_all();
    hook_thread_stop();
    let h = HWND(HWND_RAW.load(Ordering::Acquire) as *mut _);
    if !h.is_invalid() { unsafe { let _ = RemoveWindowSubclass(h, Some(subclass), 0x6750); } }
    *ST.lock().unwrap() = None;
}

/// The overlay takes the pointer (false) or the host gets it (true).
pub fn set_live(on: bool) {
    // off first, so the hook thread can't press a key after everything was released
    LIVE.store(on, Ordering::Release);
    if !on { release_all(); }
}

pub fn set_mouse_mode(m: MouseMode) { with(|s| s.mouse = m); }
pub fn mouse_mode() -> Option<MouseMode> { with(|s| s.mouse) }
pub fn set_video_rect(r: [f32; 4]) { with(|s| s.rect = r); }
pub fn capture_system() -> bool { CAPTURE_SYSTEM.load(Ordering::Acquire) }
pub fn set_capture_system(on: bool) { CAPTURE_SYSTEM.store(on, Ordering::Release); }

/// Type `text` on the host. The keys it thinks are held go up first (Ctrl+Alt+Shift from the shortcut
/// would turn the letters into shortcuts); false when the host can't take text.
pub fn send_text(text: &str) -> bool {
    with(|s| {
        for vk in 0..256 {
            if s.keys[vk] { unsafe { LiSendKeyboardEvent((0x8000 | vk) as i16, KEY_ACTION_UP, 0) }; s.keys[vk] = false; }
        }
        unsafe { LiSendUtf8TextEvent(text.as_ptr() as *const _, text.len() as u32) == 0 }
    }).unwrap_or(false)
}

/// Focus lost: release everything the host thinks is held.
pub fn release_all() {
    with(|s| {
        for vk in 0..256 {
            if s.keys[vk] { unsafe { LiSendKeyboardEvent((0x8000 | vk) as i16, KEY_ACTION_UP, 0) }; s.keys[vk] = false; }
        }
        // their release won't be seen any more, and must not swallow the next one
        s.combo_keys = [false; 256];
        for b in BUTTON_LEFT..=BUTTON_X2 { s.button(b, false); }
        (s.left_down, s.dragging) = (false, false);
        if s.touch == TouchMode::Native && s.native_ok && !s.touches.is_empty() {
            unsafe { LiSendTouchEvent(LI_TOUCH_EVENT_CANCEL_ALL, 0, 0.0, 0.0, 0.0, 0.0, 0.0, LI_ROT_UNKNOWN) };
        }
        s.touches.clear();
        if s.pen_down && s.pen_ok {
            unsafe { LiSendPenEvent(LI_TOUCH_EVENT_CANCEL, LI_TOOL_TYPE_PEN, 0, 0.0, 0.0, 0.0, 0.0, 0.0, LI_ROT_UNKNOWN, LI_TILT_UNKNOWN) };
        }
        s.pen_down = false;
    });
}

// ------------------------------------------------------------------------------------------------
// keyboard: low-level hook on its own thread (keeps working while the UI thread presents)

static HOOK_THREAD: Mutex<Option<(u32, std::thread::JoinHandle<()>)>> = Mutex::new(None);

fn hook_thread_start() {
    let mut g = HOOK_THREAD.lock().unwrap();
    if g.is_some() { return; }
    let (tx, rx) = std::sync::mpsc::channel();
    let h = std::thread::Builder::new().name("kbd-hook".into()).spawn(move || unsafe {
        let _ = tx.send(windows::Win32::System::Threading::GetCurrentThreadId());
        let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok();
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard), module.map(|m| HINSTANCE(m.0)), 0);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() { let _ = DispatchMessageW(&msg); }
        if let Ok(h) = hook { let _ = UnhookWindowsHookEx(h); }
    });
    if let (Ok(h), Ok(id)) = (h, rx.recv()) { *g = Some((id, h)); }
}

fn hook_thread_stop() {
    if let Some((id, h)) = HOOK_THREAD.lock().unwrap().take() {
        unsafe { let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)); }
        let _ = h.join();
    }
}

fn foreground() -> bool {
    unsafe { GetForegroundWindow().0 as isize == HWND_RAW.load(Ordering::Acquire) }
}

unsafe extern "system" fn ll_keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && LIVE.load(Ordering::Acquire) && foreground() {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let down = wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN;
        if key(k.vkCode as usize & 0xFF, down) { return LRESULT(1); }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn modifiers(k: &[bool; 256]) -> i8 {
    let mut m = 0i8;
    if k[VK_LSHIFT.0 as usize] || k[VK_RSHIFT.0 as usize] { m |= MODIFIER_SHIFT; }
    if k[VK_LCONTROL.0 as usize] || k[VK_RCONTROL.0 as usize] { m |= MODIFIER_CTRL; }
    if k[VK_LMENU.0 as usize] || k[VK_RMENU.0 as usize] { m |= MODIFIER_ALT; }
    if k[VK_LWIN.0 as usize] || k[VK_RWIN.0 as usize] { m |= MODIFIER_META; }
    m
}

/// One key event. Returns true when Windows must not see it.
fn key(vk: usize, down: bool) -> bool {
    let capture = CAPTURE_SYSTEM.load(Ordering::Acquire);
    let mut action = None;
    let r = with(|s| {
        if !LIVE.load(Ordering::Acquire) { return false; } // switched off while this key was on its way
        let m = modifiers(&s.keys);
        let ctrl_alt_shift = m & (MODIFIER_CTRL | MODIFIER_ALT | MODIFIER_SHIFT) == (MODIFIER_CTRL | MODIFIER_ALT | MODIFIER_SHIFT);
        // Cosmos Play's own shortcuts (once per press: a held key repeats)
        if down && s.combo_keys[vk] { return true; }
        if down && ctrl_alt_shift {
            let a = match vk as u8 {
                b'Q' => Some(Action::Disconnect),
                b'S' => Some(Action::ToggleOverlay),
                b'X' => Some(Action::ToggleFullscreen),
                b'M' => Some(Action::ToggleMouseMode),
                b'D' => Some(Action::Minimize),
                b'V' => Some(Action::Paste),
                b'Z' => {
                    let on = !CAPTURE_SYSTEM.load(Ordering::Acquire);
                    CAPTURE_SYSTEM.store(on, Ordering::Release);
                    Some(Action::CaptureChanged(on))
                }
                _ => None,
            };
            if a.is_some() { s.combo_keys[vk] = true; action = a; return true; }
        }
        if !down && s.combo_keys[vk] { s.combo_keys[vk] = false; return true; }
        let win = vk == VK_LWIN.0 as usize || vk == VK_RWIN.0 as usize;
        if !capture && win { return false; } // Windows keeps the Win key
        if !down && !s.keys[vk] { return false; } // pressed before the host got the keyboard: Windows waits for it
        s.keys[vk] = down;
        let m = modifiers(&s.keys);
        unsafe { LiSendKeyboardEvent((0x8000 | vk) as i16, if down { KEY_ACTION_DOWN } else { KEY_ACTION_UP }, m) };
        // capturing: the host gets it and Windows doesn't; otherwise both do (Alt+Tab still works)
        capture
    }).unwrap_or(false);
    if let Some(a) = action { notify(a); }
    r
}

// ------------------------------------------------------------------------------------------------
// mouse (from winit events on the UI thread)

pub fn mouse_relative(dx: f64, dy: f64) {
    if !LIVE.load(Ordering::Acquire) { return; }
    if with(|s| s.mouse) != Some(MouseMode::Relative) { return; }
    let (dx, dy) = (dx.round().clamp(-32768.0, 32767.0) as i16, dy.round().clamp(-32768.0, 32767.0) as i16);
    if dx != 0 || dy != 0 { unsafe { LiSendMouseMoveEvent(dx, dy) }; }
}

/// Client-pixel position → host position (absolute mode, and touch/pen fallbacks).
fn send_position(s: &State, x: f32, y: f32) {
    let [x0, y0, x1, y1] = s.rect;
    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let (px, py) = ((x - x0).clamp(0.0, w - 1.0), (y - y0).clamp(0.0, h - 1.0));
    unsafe { LiSendMousePositionEvent(px as i16, py as i16, w as i16, h as i16) };
}

pub fn mouse_absolute(x: f32, y: f32) {
    if !LIVE.load(Ordering::Acquire) { return; }
    with(|s| if s.mouse == MouseMode::Absolute { send_position(s, x, y) });
}

pub fn mouse_button(button: i32, down: bool) {
    if !LIVE.load(Ordering::Acquire) { return; }
    with(|s| s.button(button, down));
}

/// Wheel / touchpad scroll in lines (winit's LineDelta; its x is inverted vs Windows).
pub fn mouse_wheel(lines_x: f32, lines_y: f32) {
    if !LIVE.load(Ordering::Acquire) { return; }
    with(|s| {
        s.wheel_acc.0 += -lines_x * 120.0;
        s.wheel_acc.1 += lines_y * 120.0;
        let (hx, vy) = (s.wheel_acc.0.trunc(), s.wheel_acc.1.trunc());
        s.wheel_acc.0 -= hx;
        s.wheel_acc.1 -= vy;
        if vy != 0.0 { unsafe { LiSendHighResScrollEvent(vy.clamp(-32768.0, 32767.0) as i16) }; }
        if hx != 0.0 { unsafe { LiSendHighResHScrollEvent(hx.clamp(-32768.0, 32767.0) as i16) }; }
    });
}

// ------------------------------------------------------------------------------------------------
// touch + pen (WM_POINTER via a window subclass; the overlay gets them through winit instead)

const TAP_MS: u128 = 250;
const TAP_SLOP: f32 = 12.0;
const LONG_PRESS_MS: u128 = 500;

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if LIVE.load(Ordering::Acquire) {
        match msg {
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED => {
                let id = (wp.0 & 0xFFFF) as u32;
                let mut ty = POINTER_INPUT_TYPE::default();
                if unsafe { GetPointerType(id, &mut ty) }.is_ok() && (ty == PT_TOUCH || ty == PT_PEN) {
                    let mut info = POINTER_INFO::default();
                    if unsafe { GetPointerInfo(id, &mut info) }.is_ok() {
                        let mut p = info.ptPixelLocation;
                        unsafe { let _ = ScreenToClient(hwnd, &mut p); }
                        let phase = match msg { WM_POINTERDOWN => 0, WM_POINTERUP => 2, WM_POINTERCAPTURECHANGED => 3, _ => 1 };
                        if ty == PT_PEN { pen(id, phase, p.x as f32, p.y as f32, &info); } else { touch(id, phase, p.x as f32, p.y as f32); }
                    }
                    return LRESULT(0); // handled: no mouse messages are synthesised from it
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEMOVE => {
                // mouse messages Windows made from pen/touch (MI_WP_SIGNATURE): already handled above
                if (unsafe { GetMessageExtraInfo() }.0 as usize & 0xFFFF_FF00) == 0xFF51_5700 { return LRESULT(0); }
            }
            _ => {}
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

fn norm(s: &State, x: f32, y: f32) -> (f32, f32) {
    let [x0, y0, x1, y1] = s.rect;
    (((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0), ((y - y0) / (y1 - y0).max(1.0)).clamp(0.0, 1.0))
}

/// phase: 0 down, 1 move, 2 up, 3 cancel
fn touch(id: u32, phase: u8, x: f32, y: f32) {
    let mut toggle = false;
    with(|s| {
        // gesture bookkeeping shared by all modes
        if phase == 0 {
            if s.touches.is_empty() { s.gesture_t0 = Some(Instant::now()); s.max_fingers = 0; s.moved = false; }
            s.touches.push(Touch { id, start: (x, y), last: (x, y) });
            s.max_fingers = s.max_fingers.max(s.touches.len());
            if s.touches.len() > 1 { s.end_drag(); } // a second finger turns the drag into another gesture
        }
        // a finger that was already down when the host got the touchscreen: not ours
        let Some(t) = s.touches.iter_mut().find(|t| t.id == id) else { return };
        let (dx, dy) = (x - t.last.0, y - t.last.1);
        if ((x - t.start.0).powi(2) + (y - t.start.1).powi(2)).sqrt() > TAP_SLOP { s.moved = true; }
        t.last = (x, y);
        let quick = s.gesture_t0.is_some_and(|t| t.elapsed().as_millis() < TAP_MS + 100);
        let lifting_last = phase >= 2 && s.touches.len() == 1;

        // three-finger tap → overlay (and nothing else)
        if lifting_last && s.max_fingers >= 3 && quick && !s.moved {
            toggle = true;
        }

        let mode = if s.touch == TouchMode::Native && !s.native_ok { TouchMode::Direct } else { s.touch };
        match mode {
            TouchMode::Native => {
                let (nx, ny) = norm(s, x, y);
                let ev = match phase { 0 => LI_TOUCH_EVENT_DOWN, 1 => LI_TOUCH_EVENT_MOVE, 2 => LI_TOUCH_EVENT_UP, _ => LI_TOUCH_EVENT_CANCEL };
                let r = unsafe { LiSendTouchEvent(ev, id, nx, ny, 1.0, 0.0, 0.0, LI_ROT_UNKNOWN) };
                if r == LI_ERR_UNSUPPORTED { s.native_ok = false; crate::sys::shell::log("touch: host has no native touch, using direct mode"); }
            }
            TouchMode::Direct => {
                let n = s.touches.len();
                if n == 1 && s.max_fingers == 1 {
                    match phase {
                        0 => send_position(s, x, y),
                        1 => {
                            send_position(s, x, y);
                            if s.moved && !s.left_down { s.button(BUTTON_LEFT, true); s.left_down = true; }
                        }
                        _ => {
                            if s.left_down { s.end_drag(); }
                            else if phase == 2 && !s.moved {
                                let held = s.gesture_t0.map(|t| t.elapsed().as_millis()).unwrap_or(0);
                                s.click(if held >= LONG_PRESS_MS { BUTTON_RIGHT } else { BUTTON_LEFT });
                            }
                        }
                    }
                } else { two_finger(s, phase, dx, dy, quick, lifting_last); }
            }
            TouchMode::Trackpad => {
                let n = s.touches.len();
                if s.max_fingers == 1 && n == 1 {
                    match phase {
                        0 => {
                            // tap, then touch again quickly: drag with the left button held
                            if s.last_tap.is_some_and(|(t, p)| t.elapsed().as_millis() < 300 && ((x - p.0).powi(2) + (y - p.1).powi(2)).sqrt() < 60.0) {
                                s.button(BUTTON_LEFT, true);
                                s.dragging = true;
                            }
                        }
                        1 => {
                            // finger pixels → host pixels, a little faster than 1:1 like a laptop touchpad
                            let k = s.stream.0 as f32 / (s.rect[2] - s.rect[0]).max(1.0) * 1.5;
                            let (mx, my) = ((dx * k).round(), (dy * k).round());
                            if mx != 0.0 || my != 0.0 { unsafe { LiSendMouseMoveEvent(mx as i16, my as i16) }; }
                        }
                        _ => {
                            if s.dragging { s.end_drag(); }
                            else if phase == 2 && quick && !s.moved { s.click(BUTTON_LEFT); s.last_tap = Some((Instant::now(), (x, y))); }
                        }
                    }
                } else { two_finger(s, phase, dx, dy, quick, lifting_last); }
            }
        }
        if phase >= 2 {
            s.touches.retain(|t| t.id != id);
        }
    });
    if toggle { notify(Action::ToggleOverlay); }
}

/// Two fingers (trackpad and direct modes): drag = scroll, tap = right click.
fn two_finger(s: &mut State, phase: u8, dx: f32, dy: f32, quick: bool, lifting_last: bool) {
    if s.max_fingers != 2 { return; }
    if phase == 1 && s.touches.len() == 2 {
        // average of both fingers ≈ half of one finger's delta per event
        s.scroll_acc.0 += dx * 0.5 * 4.0;
        s.scroll_acc.1 += dy * 0.5 * 4.0;
        let (h, v) = (s.scroll_acc.0.trunc(), s.scroll_acc.1.trunc());
        s.scroll_acc.0 -= h;
        s.scroll_acc.1 -= v;
        if v != 0.0 { unsafe { LiSendHighResScrollEvent(v.clamp(-32768.0, 32767.0) as i16) }; }
        if h != 0.0 { unsafe { LiSendHighResHScrollEvent((-h).clamp(-32768.0, 32767.0) as i16) }; }
    }
    if lifting_last && phase == 2 && quick && !s.moved { s.click(BUTTON_RIGHT); }
}

fn pen(id: u32, phase: u8, x: f32, y: f32, info: &POINTER_INFO) {
    let mut pi = POINTER_PEN_INFO::default();
    let have = unsafe { GetPointerPenInfo(id, &mut pi) }.is_ok();
    let in_contact = info.pointerFlags.0 & POINTER_FLAG_INCONTACT.0 != 0;
    let eraser = have && pi.penFlags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED) != 0;
    let barrel = have && pi.penFlags & PEN_FLAG_BARREL != 0;
    let pressure = if have && pi.penMask & PEN_MASK_PRESSURE != 0 { pi.pressure as f32 / 1024.0 } else if in_contact { 0.5 } else { 0.0 };
    with(|s| {
        let (nx, ny) = norm(s, x, y);
        if s.pen_ok {
            let ev = match (phase, in_contact) {
                (3, _) => LI_TOUCH_EVENT_CANCEL,
                (2, _) => LI_TOUCH_EVENT_UP,
                (0, _) => LI_TOUCH_EVENT_DOWN,
                (_, true) => LI_TOUCH_EVENT_MOVE,
                (_, false) => LI_TOUCH_EVENT_HOVER,
            };
            // tilt: angle from vertical (0–90°), rotation: direction it leans (0–359°)
            let (tx, ty) = if have { ((pi.tiltX as f32).to_radians().tan(), (pi.tiltY as f32).to_radians().tan()) } else { (0.0, 0.0) };
            let tilt = if have && pi.penMask & PEN_MASK_TILT_X != 0 { (tx.hypot(ty)).atan().to_degrees().round().clamp(0.0, 90.0) as u8 } else { LI_TILT_UNKNOWN };
            let rot = if have && pi.penMask & PEN_MASK_ROTATION != 0 { (pi.rotation % 360) as u16 } else { LI_ROT_UNKNOWN };
            let tool = if eraser { LI_TOOL_TYPE_ERASER } else { LI_TOOL_TYPE_PEN };
            let buttons = if barrel { LI_PEN_BUTTON_PRIMARY } else { 0 };
            let r = unsafe { LiSendPenEvent(ev, tool, buttons, nx, ny, pressure, 0.0, 0.0, rot, tilt) };
            if r != LI_ERR_UNSUPPORTED { s.pen_down = in_contact && phase <= 1; return; }
            s.pen_ok = false;
            crate::sys::shell::log("pen: host has no pen support, pen works as a mouse");
        }
        // fallback: absolute mouse, tip = left (barrel = right) button
        send_position(s, x, y);
        let button = if barrel { BUTTON_RIGHT } else { BUTTON_LEFT };
        if in_contact && phase <= 1 && !s.pen_down { s.button(button, true); s.pen_down = true; }
        if (!in_contact || phase >= 2) && s.pen_down {
            s.button(BUTTON_LEFT, false);
            s.button(BUTTON_RIGHT, false);
            s.pen_down = false;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Without a connection the Li… calls only return an error, so these check what we think is held.
    // One test, because the input state is global.
    #[test]
    fn nothing_stays_held() {
        let start = |t| { *ST.lock().unwrap() = Some(State::new(MouseMode::Relative, t, (1920, 1080))); set_live(true); };
        let (ctrl, alt, shift) = (VK_LCONTROL.0 as usize, VK_LMENU.0 as usize, VK_LSHIFT.0 as usize);

        // Ctrl+Alt+Shift+S opens the overlay; S comes up while the overlay has the keyboard
        start(TouchMode::Trackpad);
        for k in [ctrl, alt, shift, b'S' as usize] { assert!(key(k, true)); }
        assert!(key(b'S' as usize, true)); // auto-repeat: swallowed
        set_live(false);
        assert!(!key(b'S' as usize, false));
        set_live(true);
        // the next S is a normal key: down and up both reach the host
        key(b'S' as usize, true);
        assert_eq!(with(|s| s.keys[b'S' as usize]), Some(true));
        key(b'S' as usize, false);
        assert_eq!(with(|s| s.keys[b'S' as usize]), Some(false));

        // a key held since before the stream had the keyboard goes up in Windows
        assert!(!key(b'W' as usize, false));

        // mouse buttons held when the overlay opens are released
        mouse_button(BUTTON_RIGHT, true);
        assert_eq!(with(|s| s.buttons), Some(1 << BUTTON_RIGHT));
        set_live(false);
        assert_eq!(with(|s| s.buttons), Some(0));

        // direct touch: drag, second finger, lift both
        start(TouchMode::Direct);
        touch(1, 0, 100.0, 100.0);
        touch(1, 1, 200.0, 100.0);
        assert_eq!(with(|s| s.buttons), Some(1 << BUTTON_LEFT));
        touch(2, 0, 300.0, 100.0);
        touch(1, 2, 200.0, 100.0);
        touch(2, 2, 300.0, 100.0);
        assert_eq!(with(|s| (s.buttons, s.touches.len())), Some((0, 0)));

        // trackpad: tap, then tap-and-hold drag interrupted by losing the focus
        start(TouchMode::Trackpad);
        touch(1, 0, 100.0, 100.0);
        touch(1, 2, 100.0, 100.0);
        touch(1, 0, 100.0, 100.0);
        assert_eq!(with(|s| s.buttons), Some(1 << BUTTON_LEFT));
        release_all();
        assert_eq!(with(|s| s.buttons), Some(0));
        // the finger is still on the glass: its moves and its release are ignored
        touch(1, 1, 150.0, 100.0);
        touch(1, 2, 150.0, 100.0);
        assert_eq!(with(|s| (s.buttons, s.touches.len())), Some((0, 0)));
        set_live(false);
        *ST.lock().unwrap() = None;
    }
}
