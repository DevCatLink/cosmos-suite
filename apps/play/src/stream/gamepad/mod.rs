//! Controllers: XInput (Xbox and compatible pads) and the Nintendo Switch Pro Controller over raw HID
//! (switch.rs), up to 4 at once, each given a Moonlight controller number in arrival order.
//!
//! One manager thread with three modes:
//!  - Stream: polls every 4 ms, sends state changes to the host (LiSendMultiControllerEvent),
//!    applies host rumble, reports Pro Controller battery, watches Start+Select+L1+R1 (disconnect);
//!  - Menu: while the Cosmos Play window is focused and not streaming, polls every 25 ms and turns
//!    the D-pad / left stick / A / B into UI navigation;
//!  - Off: window in the background → the thread sleeps and HID devices are closed (0 % CPU).

mod switch;

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::XboxController::*;

use super::ffi::*;
use switch::SwitchPad;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pad {
    pub buttons: i32,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    /// Pro Controller: (percent, charging)
    pub battery: Option<(u8, bool)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Off, Menu, Stream }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nav { Up, Down, Left, Right, Accept, Back }

/// What the manager tells the UI.
#[derive(Clone, Debug)]
pub enum Note { Nav(Nav), QuitCombo, Connected(String), Disconnected(String) }

enum Cmd { Mode(Mode), Rumble(u16, u16, u16), Labels(bool) }

pub struct Gamepads { tx: Sender<Cmd> }

impl Gamepads {
    pub fn start(notify: impl Fn(Note) + Send + 'static) -> Gamepads {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("gamepads".into()).spawn(move || Manager::new(notify).run(rx));
        Gamepads { tx }
    }
    pub fn set_mode(&self, m: Mode) { let _ = self.tx.send(Cmd::Mode(m)); }
    pub fn rumble(&self, n: u16, low: u16, high: u16) { let _ = self.tx.send(Cmd::Rumble(n, low, high)); }
    /// Nintendo face buttons as labelled (true) or by position like an Xbox pad (false).
    pub fn set_labels(&self, on: bool) { let _ = self.tx.send(Cmd::Labels(on)); }
}

enum Kind { XInput(u32), Switch(SwitchPad) }

struct Slot { kind: Kind, number: u8, last: Option<Pad>, sent_battery: Option<(u8, bool)>, combo: bool }

impl Slot {
    fn name(&self) -> String { match &self.kind { Kind::XInput(i) => format!("Xbox controller {}", i + 1), Kind::Switch(_) => "Switch Pro Controller".into() } }

    fn rumble(&mut self, low: u16, high: u16) {
        match &mut self.kind {
            Kind::XInput(i) => unsafe { let _ = XInputSetState(*i, &XINPUT_VIBRATION { wLeftMotorSpeed: low, wRightMotorSpeed: high }); },
            Kind::Switch(p) => p.set_rumble(low, high),
        }
    }
}

struct Manager<F: Fn(Note)> {
    notify: F,
    mode: Mode,
    slots: Vec<Slot>,
    labels: bool,
    last_scan: Option<Instant>,
    nav_hold: Option<(Nav, Instant, bool)>,
    nav_buttons: i32,
}

fn xinput(i: u32) -> Option<Pad> {
    let mut s = XINPUT_STATE::default();
    if unsafe { XInputGetState(i, &mut s) } != 0 { return None; }
    let g = s.Gamepad;
    // XInput's button bits are the same as Moonlight's
    Some(Pad { buttons: g.wButtons.0 as i32 & 0xF3FF, lt: g.bLeftTrigger, rt: g.bRightTrigger, lx: g.sThumbLX, ly: g.sThumbLY, rx: g.sThumbRX, ry: g.sThumbRY, battery: None })
}

/// Nintendo layout by position: B (bottom) acts as Xbox A, A (right) as B, Y (left) as X, X (top) as Y.
fn by_position(b: i32) -> i32 {
    let mut o = b & !(A_FLAG | B_FLAG | X_FLAG | Y_FLAG);
    if b & B_FLAG != 0 { o |= A_FLAG; }
    if b & A_FLAG != 0 { o |= B_FLAG; }
    if b & Y_FLAG != 0 { o |= X_FLAG; }
    if b & X_FLAG != 0 { o |= Y_FLAG; }
    o
}

/// All controllers as one, for the menus: any pad's buttons, and the stick that is pushed furthest.
/// (One after the other, an idle second pad would look like letting go and pressing again.)
fn together(pads: impl Iterator<Item = Pad>) -> Pad {
    let far = |a: i16, b: i16| if b.unsigned_abs() > a.unsigned_abs() { b } else { a };
    pads.fold(Pad::default(), |a, p| Pad { buttons: a.buttons | p.buttons, lx: far(a.lx, p.lx), ly: far(a.ly, p.ly), ..a })
}

impl<F: Fn(Note)> Manager<F> {
    fn new(notify: F) -> Self { Manager { notify, mode: Mode::Off, slots: vec![], labels: false, last_scan: None, nav_hold: None, nav_buttons: 0 } }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            let cmd = match self.mode {
                Mode::Off => match rx.recv() { Ok(c) => Some(c), Err(_) => return },
                Mode::Menu => match rx.recv_timeout(Duration::from_millis(25)) { Ok(c) => Some(c), Err(RecvTimeoutError::Timeout) => None, Err(_) => return },
                Mode::Stream => match rx.recv_timeout(Duration::from_millis(4)) { Ok(c) => Some(c), Err(RecvTimeoutError::Timeout) => None, Err(_) => return },
            };
            match cmd {
                Some(Cmd::Mode(m)) => self.set_mode(m),
                Some(Cmd::Rumble(n, l, h)) => self.rumble(n as u8, l, h),
                Some(Cmd::Labels(on)) => self.labels = on,
                None => {}
            }
            if self.mode != Mode::Off { self.tick(); }
        }
    }

    fn set_mode(&mut self, m: Mode) {
        if m == self.mode { return; }
        let was = self.mode;
        self.mode = m;
        crate::sys::gaming::thread_priority(m == Mode::Stream);
        // the host can't stop the motors any more once the stream is over
        if was == Mode::Stream { for s in &mut self.slots { s.rumble(0, 0); } }
        // buttons still held from before don't count as pressed in the menus
        self.nav_buttons = -1;
        self.nav_hold = None;
        if m == Mode::Off || was == Mode::Stream || m == Mode::Stream {
            // controllers are announced to each new stream; closing HID stops its 60 Hz reports
            for s in &mut self.slots { s.last = None; s.sent_battery = None; }
            if m == Mode::Off { self.slots.clear(); }
        }
        self.last_scan = None;
    }

    fn mask(&self) -> u16 { self.slots.iter().fold(0u16, |m, s| m | 1 << s.number) }

    fn scan(&mut self) {
        // XInput: probe empty slots (slow when nothing is there, hence only every 2 s)
        for i in 0..4u32 {
            let used = self.slots.iter().any(|s| matches!(s.kind, Kind::XInput(j) if j == i));
            if !used && xinput(i).is_some() { self.add(Kind::XInput(i)); }
        }
        // Switch Pro Controllers on HID
        for path in switch::enumerate() {
            let Some(n) = self.free_number() else { break };
            if self.slots.iter().any(|s| matches!(&s.kind, Kind::Switch(p) if p.path == path)) { continue; }
            if let Some(p) = SwitchPad::open(&path, n) { self.add(Kind::Switch(p)); }
        }
    }

    fn free_number(&self) -> Option<u8> { (0..4u8).find(|n| !self.slots.iter().any(|s| s.number == *n)) }

    fn add(&mut self, kind: Kind) {
        let Some(number) = self.free_number() else { return };
        let slot = Slot { kind, number, last: None, sent_battery: None, combo: false };
        (self.notify)(Note::Connected(slot.name()));
        self.slots.push(slot);
    }

    fn rumble(&mut self, n: u8, low: u16, high: u16) {
        if self.mode != Mode::Stream { return; }
        if let Some(s) = self.slots.iter_mut().find(|s| s.number == n) { s.rumble(low, high); }
    }

    fn tick(&mut self) {
        if self.last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.last_scan = Some(Instant::now());
            self.scan();
        }
        let labels = self.labels;
        let mut gone = vec![];
        let mut states = vec![];
        for (k, s) in self.slots.iter_mut().enumerate() {
            let st = match &mut s.kind {
                Kind::XInput(i) => xinput(*i),
                Kind::Switch(p) => {
                    p.tick();
                    p.alive.load(std::sync::atomic::Ordering::Acquire).then(|| {
                        let mut st = p.state();
                        if !labels { st.buttons = by_position(st.buttons); }
                        st
                    })
                }
            };
            match st { Some(st) => states.push((k, st)), None => gone.push(k) }
        }
        for &k in gone.iter().rev() {
            let s = self.slots.remove(k);
            (self.notify)(Note::Disconnected(s.name()));
            if self.mode == Mode::Stream {
                // tell the host the pad left (empty state with the new mask)
                let mask = self.mask();
                unsafe { LiSendMultiControllerEvent(s.number, mask, 0, 0, 0, 0, 0, 0, 0) };
            }
        }
        match self.mode {
            Mode::Stream => {
                let mask = self.mask();
                for (k, st) in states { self.send(k - gone.iter().filter(|&&g| g < k).count(), st, mask); }
            }
            Mode::Menu => self.nav(together(states.into_iter().map(|(_, st)| st))),
            Mode::Off => {}
        }
    }

    fn send(&mut self, k: usize, st: Pad, mask: u16) {
        let s = &mut self.slots[k];
        if s.last.is_none() {
            let (ty, caps) = match s.kind {
                Kind::XInput(_) => (LI_CTYPE_XBOX, LI_CCAP_ANALOG_TRIGGERS | LI_CCAP_RUMBLE),
                Kind::Switch(_) => (LI_CTYPE_NINTENDO, LI_CCAP_RUMBLE | LI_CCAP_BATTERY_STATE),
            };
            let supported = (A_FLAG | B_FLAG | X_FLAG | Y_FLAG | UP_FLAG | DOWN_FLAG | LEFT_FLAG | RIGHT_FLAG | LB_FLAG | RB_FLAG
                | PLAY_FLAG | BACK_FLAG | LS_CLK_FLAG | RS_CLK_FLAG | SPECIAL_FLAG | if matches!(s.kind, Kind::Switch(_)) { MISC_FLAG } else { 0 }) as u32;
            unsafe { LiSendControllerArrivalEvent(s.number, mask, ty, supported, caps) };
        }
        if s.last.as_ref().map(|l| (l.buttons, l.lt, l.rt, l.lx, l.ly, l.rx, l.ry)) != Some((st.buttons, st.lt, st.rt, st.lx, st.ly, st.rx, st.ry)) {
            unsafe { LiSendMultiControllerEvent(s.number, mask, st.buttons, st.lt, st.rt, st.lx, st.ly, st.rx, st.ry) };
        }
        if let Some(b) = st.battery.filter(|b| Some(*b) != s.sent_battery) {
            let state = if b.1 { if b.0 >= 100 { LI_BATTERY_STATE_FULL } else { LI_BATTERY_STATE_CHARGING } } else { LI_BATTERY_STATE_DISCHARGING };
            unsafe { LiSendControllerBatteryEvent(s.number, state, b.0.min(100)) };
            s.sent_battery = Some(b);
        }
        // Start + Select + L1 + R1: leave the stream (like Moonlight)
        let combo = PLAY_FLAG | BACK_FLAG | LB_FLAG | RB_FLAG;
        let held = st.buttons & combo == combo;
        if held && !s.combo { (self.notify)(Note::QuitCombo); }
        s.combo = held;
        s.last = Some(st);
    }

    /// Menu navigation with key-repeat (400 ms, then every 120 ms).
    fn nav(&mut self, st: Pad) {
        let b = st.buttons;
        let pressed = b & !self.nav_buttons;
        self.nav_buttons = b;
        if pressed & A_FLAG != 0 { (self.notify)(Note::Nav(Nav::Accept)); }
        if pressed & B_FLAG != 0 { (self.notify)(Note::Nav(Nav::Back)); }
        let dir = if b & UP_FLAG != 0 || st.ly > 20000 { Some(Nav::Up) }
            else if b & DOWN_FLAG != 0 || st.ly < -20000 { Some(Nav::Down) }
            else if b & LEFT_FLAG != 0 || st.lx < -20000 { Some(Nav::Left) }
            else if b & RIGHT_FLAG != 0 || st.lx > 20000 { Some(Nav::Right) }
            else { None };
        match (dir, self.nav_hold) {
            (None, _) => self.nav_hold = None,
            (Some(d), Some((h, t, rep))) if h == d => {
                if t.elapsed() > Duration::from_millis(if rep { 120 } else { 400 }) {
                    (self.notify)(Note::Nav(d));
                    self.nav_hold = Some((d, Instant::now(), true));
                }
            }
            (Some(d), _) => { (self.notify)(Note::Nav(d)); self.nav_hold = Some((d, Instant::now(), false)); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_second_pad_does_not_repeat_presses() {
        let seen = std::cell::RefCell::new(vec![]);
        let mut m = Manager::new(|n| if let Note::Nav(d) = n { seen.borrow_mut().push(d) });
        let held = Pad { buttons: A_FLAG, ly: 30000, ..Default::default() };
        for _ in 0..5 { m.nav(together([held, Pad::default()].into_iter())); }
        assert_eq!(*seen.borrow(), [Nav::Accept, Nav::Up]);
    }

    #[test]
    fn button_held_since_the_stream_is_not_a_press() {
        let seen = std::cell::RefCell::new(vec![]);
        let mut m = Manager::new(|n| if let Note::Nav(d) = n { seen.borrow_mut().push(d) });
        m.set_mode(Mode::Menu);
        for b in [B_FLAG, 0, B_FLAG] { m.nav(Pad { buttons: b, ..Default::default() }); }
        assert_eq!(*seen.borrow(), [Nav::Back]); // only the second press
    }
}
