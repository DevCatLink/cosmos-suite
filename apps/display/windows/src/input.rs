//! Tablet input on the laptop.
//! - S Pen -> a synthetic Windows pen (`InjectSyntheticPointerInput`, PT_PEN): pressure, tilt,
//!   hover, barrel button and eraser reach Windows Ink apps exactly like a real pen.
//! - Fingers -> a synthetic 10-point touch screen (PT_TOUCH). Palm rejection: touches are
//!   ignored while the pen hovers or touches, and for 300 ms after it leaves.
//! - Touchpad mode, keys and text -> `SendInput`.
//!
//! Coordinates arrive normalized to the streamed picture and are mapped onto the rectangle it
//! shows (virtual monitor, laptop screen, or one window). Runs on the session's reader thread,
//! so input never waits behind video.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use galaxy_display_proto::TouchPt;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use crate::sys::ffi::{CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, InjectSyntheticPointerInput, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0, PT_PEN, PT_TOUCH};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Where the streamed picture lives on the desktop (x, y, w, h), plus the window for Window mode.
#[derive(Clone, Copy, Debug, Default)]
pub struct Target {
    pub rect: (i32, i32, i32, i32),
    pub hwnd: Option<isize>,
}

struct Devices {
    pen: Option<HSYNTHETICPOINTERDEVICE>,
    touch: Option<HSYNTHETICPOINTERDEVICE>,
}
// The handles are plain kernel-object references usable from any thread.
unsafe impl Send for Devices {}

struct InputState {
    dev: Devices,
    target: Target,
    pen_range: bool,
    pen_contact: bool,
    pen_last: Option<Instant>,
    /// Android pointer id -> Windows touch slot (0..9).
    slots: HashMap<u32, u32>,
    /// Touchpad mode: fractional remainder of relative motion.
    pad_rem: (f32, f32),
}

static STATE: Mutex<Option<InputState>> = Mutex::new(None);
const PALM_GRACE: Duration = Duration::from_millis(300);
const MAX_TOUCH: u32 = 10;

/// Set (or update) where input goes. Creates the synthetic devices on first use.
pub fn set_target(t: Target) {
    let mut g = STATE.lock().unwrap();
    match g.as_mut() {
        Some(s) => s.target = t,
        None => {
            let pen = Some(unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT) }).filter(|d| !d.is_null());
            let touch = Some(unsafe { CreateSyntheticPointerDevice(PT_TOUCH, MAX_TOUCH, POINTER_FEEDBACK_DEFAULT) }).filter(|d| !d.is_null());
            if pen.is_none() || touch.is_none() { crate::state::log("input: synthetic pointer devices unavailable"); }
            *g = Some(InputState { dev: Devices { pen, touch }, target: t, pen_range: false, pen_contact: false, pen_last: None, slots: HashMap::new(), pad_rem: (0.0, 0.0) });
        }
    }
}

/// Stop: lift anything still pressed and destroy the devices.
pub fn release() {
    lift();
    let Some(s) = STATE.lock().unwrap().take() else { return };
    unsafe {
        if let Some(d) = s.dev.pen { DestroySyntheticPointerDevice(d); }
        if let Some(d) = s.dev.touch { DestroySyntheticPointerDevice(d); }
    }
}

/// Let go of everything the tablet holds down (touches, pen, mouse buttons, keys).
pub fn lift() {
    if let Some(s) = STATE.lock().unwrap().as_mut() {
        lift_all_touches(s);
        if s.pen_range || s.pen_contact { pen(s, 0.5, 0.5, 0.0, (0.0, 0.0, 0.0), false, false, false, false); }
    }
    let ups = HELD.lock().unwrap().release_all();
    if !ups.is_empty() { send(&ups.into_iter().map(|h| h.input(true)).collect::<Vec<_>>()); }
}

fn map(t: &Target, x: f32, y: f32) -> POINT {
    let (rx, ry, w, h) = match t.hwnd.and_then(crate::display::window_rect) { Some(r) => r, None => t.rect };
    POINT { x: rx + (x.clamp(0.0, 1.0) * (w - 1).max(0) as f32).round() as i32, y: ry + (y.clamp(0.0, 1.0) * (h - 1).max(0) as f32).round() as i32 }
}

/// Window mode: the window must be on top for injected input to land on it.
fn raise(t: &Target) {
    if let Some(h) = t.hwnd {
        unsafe {
            let h = HWND(h as _);
            if GetForegroundWindow() != h { let _ = SetForegroundWindow(h); }
        }
    }
}

fn pointer_info(kind: u32, id: u32, flags: POINTER_FLAGS, pt: POINT) -> POINTER_INFO {
    POINTER_INFO { pointerType: POINTER_INPUT_TYPE(kind as i32), pointerId: id, pointerFlags: flags, ptPixelLocation: pt, ..Default::default() }
}

// ------------------------------------------------------------------ pen

pub fn on_pen(x: f32, y: f32, p: f32, tilt: (f32, f32, f32), contact: bool, range: bool, barrel: bool, eraser: bool) {
    let mut g = STATE.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    if contact && !s.pen_contact { raise(&s.target); }
    // the pen arriving cancels fingers (palm rejection)
    if range || contact { lift_all_touches(s); }
    pen(s, x, y, p, tilt, contact, range || contact, barrel, eraser);
}

#[allow(clippy::too_many_arguments)]
fn pen(s: &mut InputState, x: f32, y: f32, p: f32, (tx, ty, rot): (f32, f32, f32), contact: bool, range: bool, barrel: bool, eraser: bool) {
    let Some(dev) = s.dev.pen else { return };
    let flags = match (s.pen_contact, contact, range) {
        (false, true, _) => POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN,
        (true, true, _) => POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE,
        (true, false, true) => POINTER_FLAG_INRANGE | POINTER_FLAG_UP,
        (true, false, false) => POINTER_FLAG_UP,
        (false, false, true) => POINTER_FLAG_INRANGE | POINTER_FLAG_UPDATE,
        (false, false, false) if s.pen_range => POINTER_FLAG_UPDATE, // left hover range
        _ => return,
    };
    let mut pen_flags = PEN_FLAG_NONE;
    if barrel { pen_flags |= PEN_FLAG_BARREL; }
    if eraser { pen_flags |= if contact { PEN_FLAG_ERASER } else { PEN_FLAG_INVERTED }; }
    let info = POINTER_PEN_INFO {
        pointerInfo: pointer_info(PT_PEN, 0, flags | POINTER_FLAG_PRIMARY, map(&s.target, x, y)),
        penFlags: pen_flags,
        penMask: PEN_MASK_PRESSURE | PEN_MASK_ROTATION | PEN_MASK_TILT_X | PEN_MASK_TILT_Y,
        pressure: if contact { (p.clamp(0.0, 1.0) * 1024.0) as u32 } else { 0 },
        rotation: (rot.rem_euclid(360.0)) as u32,
        tiltX: tx.clamp(-90.0, 90.0) as i32,
        tiltY: ty.clamp(-90.0, 90.0) as i32,
    };
    let ti = POINTER_TYPE_INFO { r#type: PT_PEN, Anonymous: POINTER_TYPE_INFO_0 { penInfo: info } };
    unsafe { let _ = InjectSyntheticPointerInput(dev, &ti, 1); }
    s.pen_contact = contact;
    s.pen_range = range;
    s.pen_last = Some(Instant::now());
}

// ------------------------------------------------------------------ touch

pub fn on_touch(pts: &[TouchPt]) {
    let mut g = STATE.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    let palm = s.pen_range || s.pen_contact || s.pen_last.is_some_and(|t| t.elapsed() < PALM_GRACE);
    if palm { lift_all_touches(s); return; }
    let Some(dev) = s.dev.touch else { return };
    let mut frame = Vec::with_capacity(pts.len());
    let first_down = s.slots.is_empty();
    for p in pts {
        let (slot, new) = match s.slots.get(&p.id) {
            Some(&sl) => (sl, false),
            None if p.down => {
                let Some(free) = (0..MAX_TOUCH).find(|i| !s.slots.values().any(|v| v == i)) else { continue };
                s.slots.insert(p.id, free);
                (free, true)
            }
            None => continue, // lifted a finger we never saw go down
        };
        let mut flags = if !p.down { POINTER_FLAG_UP } else if new { POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN } else { POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE };
        if slot == 0 || (first_down && frame.is_empty()) { flags |= POINTER_FLAG_PRIMARY; }
        let pt = map(&s.target, p.x, p.y);
        let info = POINTER_TOUCH_INFO {
            pointerInfo: pointer_info(PT_TOUCH, slot, flags, pt),
            touchFlags: TOUCH_FLAG_NONE,
            touchMask: 1, // TOUCH_MASK_CONTACTAREA
            rcContact: RECT { left: pt.x - 2, top: pt.y - 2, right: pt.x + 2, bottom: pt.y + 2 },
            ..Default::default()
        };
        frame.push(POINTER_TYPE_INFO { r#type: PT_TOUCH, Anonymous: POINTER_TYPE_INFO_0 { touchInfo: info } });
        if !p.down { s.slots.remove(&p.id); }
    }
    if frame.is_empty() { return; }
    if first_down { raise(&s.target); }
    unsafe { let _ = InjectSyntheticPointerInput(dev, frame.as_ptr(), frame.len() as u32); }
}

fn lift_all_touches(s: &mut InputState) {
    if s.slots.is_empty() { return; }
    let Some(dev) = s.dev.touch else { s.slots.clear(); return };
    let frame: Vec<_> = s.slots.values().map(|&slot| {
        let info = POINTER_TOUCH_INFO { pointerInfo: pointer_info(PT_TOUCH, slot, POINTER_FLAG_UP | POINTER_FLAG_CANCELED, map(&s.target, 0.5, 0.5)), ..Default::default() };
        POINTER_TYPE_INFO { r#type: PT_TOUCH, Anonymous: POINTER_TYPE_INFO_0 { touchInfo: info } }
    }).collect::<Vec<_>>();
    unsafe { let _ = InjectSyntheticPointerInput(dev, frame.as_ptr(), frame.len() as u32); }
    s.slots.clear();
}

// ------------------------------------------------------------------ touchpad mode, keys, text

fn send(inputs: &[INPUT]) { unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32); } }

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, ..Default::default() } } }
}

/// Relative motion in tablet pixels; 1.6x feels like a laptop touchpad at the tablet's density.
pub fn on_pad_move(dx: f32, dy: f32) {
    let mut g = STATE.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    let (fx, fy) = (dx * 1.6 + s.pad_rem.0, dy * 1.6 + s.pad_rem.1);
    let (ix, iy) = (fx.trunc() as i32, fy.trunc() as i32);
    s.pad_rem = (fx - ix as f32, fy - iy as f32);
    if ix != 0 || iy != 0 { send(&[mouse(MOUSEEVENTF_MOVE, ix, iy, 0)]); }
}

pub fn on_pad_button(button: u8, down: bool) {
    let b = Hold::Button(button.min(2));
    HELD.lock().unwrap().button(b, down);
    send(&[b.input(!down)]);
}

pub fn on_wheel(dx: i32, dy: i32) {
    let mut v = vec![];
    if dy != 0 { v.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, dy)); }
    if dx != 0 { v.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx)); }
    if !v.is_empty() { send(&v); }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let extended = matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_INSERT | VK_DELETE | VK_RCONTROL | VK_RMENU | VK_LWIN | VK_RWIN);
    let mut f = KEYBD_EVENT_FLAGS(0);
    if up { f |= KEYEVENTF_KEYUP; }
    if extended { f |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: f, ..Default::default() } } }
}

/// Android KEYCODE_* -> Windows virtual key.
fn vk_for(code: u32) -> Option<VIRTUAL_KEY> {
    Some(VIRTUAL_KEY(match code {
        7..=16 => 0x30 + (code - 7) as u16,          // 0-9
        29..=54 => 0x41 + (code - 29) as u16,        // A-Z
        131..=142 => VK_F1.0 + (code - 131) as u16,  // F1-F12
        19 => VK_UP.0, 20 => VK_DOWN.0, 21 => VK_LEFT.0, 22 => VK_RIGHT.0,
        55 => VK_OEM_COMMA.0, 56 => VK_OEM_PERIOD.0, 57 => VK_LMENU.0, 58 => VK_RMENU.0,
        59 => VK_LSHIFT.0, 60 => VK_RSHIFT.0, 61 => VK_TAB.0, 62 => VK_SPACE.0, 66 => VK_RETURN.0, 67 => VK_BACK.0,
        68 => VK_OEM_3.0, 69 => VK_OEM_MINUS.0, 70 => VK_OEM_PLUS.0, 71 => VK_OEM_4.0, 72 => VK_OEM_6.0, 73 => VK_OEM_5.0,
        74 => VK_OEM_1.0, 75 => VK_OEM_7.0, 76 => VK_OEM_2.0, 92 => VK_PRIOR.0, 93 => VK_NEXT.0,
        111 => VK_ESCAPE.0, 112 => VK_DELETE.0, 113 => VK_LCONTROL.0, 114 => VK_RCONTROL.0, 115 => VK_CAPITAL.0,
        117 => VK_LWIN.0, 118 => VK_RWIN.0, 122 => VK_HOME.0, 123 => VK_END.0, 124 => VK_INSERT.0,
        _ => return None,
    }))
}

pub fn on_key(code: u32, down: bool, shift: bool, ctrl: bool, alt: bool, meta: bool) {
    let Some(vk) = vk_for(code) else { return };
    let mods: Vec<VIRTUAL_KEY> = MODIFIERS.iter().zip([ctrl, alt, shift, meta]).filter(|(_, on)| *on).map(|(m, _)| m.0).collect();
    let steps = HELD.lock().unwrap().key(vk, down, &mods);
    if !steps.is_empty() { send(&steps.into_iter().map(|(k, up)| key(k, up)).collect::<Vec<_>>()); }
}

/// Modifiers in the order of the message's flags: the key we press, and its right-hand twin.
const MODIFIERS: [(VIRTUAL_KEY, VIRTUAL_KEY); 4] = [(VK_LCONTROL, VK_RCONTROL), (VK_LMENU, VK_RMENU), (VK_LSHIFT, VK_RSHIFT), (VK_LWIN, VK_RWIN)];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hold { Key(VIRTUAL_KEY), Button(u8) }

impl Hold {
    fn input(self, up: bool) -> INPUT {
        match self {
            Hold::Key(k) => key(k, up),
            Hold::Button(b) => mouse(match (b, up) {
                (0, false) => MOUSEEVENTF_LEFTDOWN, (0, true) => MOUSEEVENTF_LEFTUP,
                (1, false) => MOUSEEVENTF_RIGHTDOWN, (1, true) => MOUSEEVENTF_RIGHTUP,
                (_, false) => MOUSEEVENTF_MIDDLEDOWN, (_, true) => MOUSEEVENTF_MIDDLEUP,
            }, 0, 0, 0),
        }
    }
}

/// What the tablet holds down, so that nothing stays pressed when it disconnects.
struct Held {
    /// Pressed by the tablet's own key and button events.
    real: Vec<Hold>,
    /// Modifiers we pressed around a key: soft keyboards report them only as state.
    added: Vec<VIRTUAL_KEY>,
}

static HELD: Mutex<Held> = Mutex::new(Held { real: vec![], added: vec![] });

impl Held {
    fn button(&mut self, b: Hold, down: bool) {
        self.real.retain(|h| *h != b);
        if down { self.real.push(b); }
    }

    /// The key steps (key, up) for one key event with these modifiers active.
    fn key(&mut self, vk: VIRTUAL_KEY, down: bool, mods: &[VIRTUAL_KEY]) -> Vec<(VIRTUAL_KEY, bool)> {
        let mut v = vec![];
        if down {
            self.added.retain(|m| *m != vk); // now held for real
            for &(l, r) in MODIFIERS.iter().filter(|(l, _)| mods.contains(l)) {
                let there = [l, r].iter().any(|k| *k == vk || self.real.contains(&Hold::Key(*k))) || self.added.contains(&l);
                if !there { v.push((l, false)); self.added.push(l); }
            }
            v.push((vk, false));
            self.real.retain(|h| *h != Hold::Key(vk)); // auto-repeat
            self.real.push(Hold::Key(vk));
        } else {
            if !self.real.contains(&Hold::Key(vk)) { return v; }
            self.real.retain(|h| *h != Hold::Key(vk));
            v.push((vk, true));
            let others = self.real.iter().any(|h| matches!(h, Hold::Key(k) if !MODIFIERS.iter().any(|(l, r)| k == l || k == r)));
            if !others { v.extend(self.added.drain(..).rev().map(|m| (m, true))); }
        }
        v
    }

    fn release_all(&mut self) -> Vec<Hold> {
        let mut v: Vec<Hold> = self.real.drain(..).rev().collect();
        v.extend(self.added.drain(..).rev().map(Hold::Key));
        v
    }
}

pub fn on_text(s: &str) {
    let mut v = Vec::with_capacity(s.len() * 4);
    for u in s.encode_utf16() {
        for up in [false, true] {
            let mut f = KEYEVENTF_UNICODE;
            if up { f |= KEYEVENTF_KEYUP; }
            v.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: u, dwFlags: f, ..Default::default() } } });
        }
    }
    if !v.is_empty() { send(&v); }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: VIRTUAL_KEY = VK_A;
    fn held() -> Held { Held { real: vec![], added: vec![] } }

    #[test]
    fn soft_keyboard_shortcut() {
        let mut h = held();
        assert_eq!(h.key(A, true, &[VK_LCONTROL]), [(VK_LCONTROL, false), (A, false)]);
        // the modifier may already be gone from the state when the key comes up
        assert_eq!(h.key(A, false, &[]), [(A, true), (VK_LCONTROL, true)]);
        assert!(h.release_all().is_empty());
    }

    #[test]
    fn real_modifier_stays_down_between_keys() {
        let mut h = held();
        assert_eq!(h.key(VK_LMENU, true, &[VK_LMENU]), [(VK_LMENU, false)]);
        for _ in 0..2 {
            assert_eq!(h.key(VK_TAB, true, &[VK_LMENU]), [(VK_TAB, false)]);
            assert_eq!(h.key(VK_TAB, false, &[VK_LMENU]), [(VK_TAB, true)]);
        }
        assert_eq!(h.key(VK_LMENU, false, &[]), [(VK_LMENU, true)]);
        assert_eq!(h.key(VK_RSHIFT, true, &[VK_LSHIFT]), [(VK_RSHIFT, false)]);
        assert_eq!(h.key(A, true, &[VK_LSHIFT]), [(A, false)]);
    }

    #[test]
    fn everything_is_released_at_the_end() {
        let mut h = held();
        h.key(A, true, &[VK_LCONTROL, VK_LSHIFT]);
        h.key(A, true, &[VK_LCONTROL, VK_LSHIFT]); // auto-repeat
        h.button(Hold::Button(0), true);
        assert_eq!(h.release_all(), [Hold::Button(0), Hold::Key(A), Hold::Key(VK_LSHIFT), Hold::Key(VK_LCONTROL)]);
        assert!(h.release_all().is_empty());
    }
}
