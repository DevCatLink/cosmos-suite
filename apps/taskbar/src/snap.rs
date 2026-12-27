//! Cosmos Shell: window snapping. Win+arrow keys put the window in front into halves, quarters or
//! full size; a window dragged to a screen edge goes there when it is dropped, with a preview on the
//! way. (Next to Explorer, Windows does all of this itself, so this only runs in shell mode.)
//!
//! It has a thread of its own: another program that is slow to move its window must not hold up the
//! bar or the keyboard hook. Windows' own "Snap windows" setting switches it off. If Windows snaps a
//! dragged window by itself, that window is left alone, and so are all later drags.
//!
//! Windows of programs running as administrator can't be moved from here.

use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

use crate::ffi::{HWINEVENTHOOK, SetWinEventHook};
use crate::snap_logic::{self as logic, Go, Key, Rc, Zone};

const WM_KEY: u32 = WM_APP + 1;
const WM_DRAG: u32 = WM_APP + 2;
const WM_TAKE: u32 = WM_APP + 3;
const T_DRAG: usize = 1;
const T_OFFER: usize = 2;
/// How long the preview glides to its place / fades away.
const GLIDE_S: f32 = 0.18;
const FADE_S: f32 = 0.12;
const OPACITY: f32 = 96.0;

/// For the bar: a window went into one half of its screen and the other one is free (`offered`).
pub const WM_OFFER: u32 = WM_APP + 26;

/// The free half beside a window that was just snapped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offer { pub beside: isize, pub zone: Zone, pub area: Rc }
static OFFER: std::sync::Mutex<Option<Offer>> = std::sync::Mutex::new(None);
pub fn offered() -> Option<Offer> { OFFER.lock().unwrap().take() }

/// The snapping thread's window; 0 while there is none.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn log(s: &str) { crate::modules::log(&format!("snap: {s}")); }

/// Windows' Settings > Multitasking > Snap windows.
fn wanted() -> bool {
    let mut on = BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETWINARRANGING, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    on.as_bool()
}

/// Its "When I snap a window, suggest what I can snap next to it".
fn suggests() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let (mut v, mut n) = (1u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), w!("SnapAssist"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) };
    r.is_err() || v != 0
}

/// Do we handle Win+arrow? (asked by the keyboard hook)
pub fn on() -> bool { WINDOW.load(Ordering::Relaxed) != 0 && wanted() }

/// Win+arrow was pressed; `shift`: only move the window to the screen beside it.
pub fn press(k: Key, shift: bool) {
    let n = match k { Key::Left => 0, Key::Right => 1, Key::Up => 2, Key::Down => 3 };
    unsafe { let _ = PostMessageW(Some(HWND(WINDOW.load(Ordering::Relaxed) as _)), WM_KEY, WPARAM(n), LPARAM(shift as isize)); }
}

/// Put this window into the half that was offered (`zone` of the screen that `area` is on).
pub fn take(h: isize, o: Offer) {
    *OFFER.lock().unwrap() = Some(o);
    unsafe { let _ = PostMessageW(Some(HWND(WINDOW.load(Ordering::Relaxed) as _)), WM_TAKE, WPARAM(0), LPARAM(h)); }
}

/// Start the thread (once, shell mode).
pub fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("snap".into()).spawn(run) { log(&format!("no thread ({e})")); }
    });
}

fn run() {
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("GalaxyStudio.Taskbar.Snap"), hbrBackground: CreateSolidBrush(COLORREF(0x00d8_b48c)), ..Default::default() };
        RegisterClassW(&wc);
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(h) = CreateWindowExW(ex, wc.lpszClassName, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None) else { log("no window"); return };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let line = COLORREF(0x00ff_e6cc);
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &line as *const _ as _, 4);
        STATE.with(|s| *s.borrow_mut() = Some(Snap::new(h)));
        // (events of our own windows too: a hosted app's window can be dragged as well)
        let hook = SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, 0, on_event, 0, 0, WINEVENT_OUTOFCONTEXT);
        if hook == 0 { log("Windows refused the drag events; only the keys work"); }
        WINDOW.store(h.0 as isize, Ordering::Relaxed);
        log(&format!("ready{}", if wanted() { "" } else { " (switched off in Windows' settings)" }));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
    }
}

thread_local! { static STATE: std::cell::RefCell<Option<Snap>> = const { std::cell::RefCell::new(None) }; }

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, _: i32, _: u32, _: u32) {
    if id_object != 0 || hwnd.is_invalid() { return; }
    // handled as a message: this can run inside a call of ours to another window
    unsafe { let _ = PostMessageW(Some(HWND(WINDOW.load(Ordering::Relaxed) as _)), WM_DRAG, WPARAM((event == EVENT_SYSTEM_MOVESIZESTART) as usize), LPARAM(hwnd.0 as isize)); }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ours = m == WM_KEY || m == WM_DRAG || m == WM_TAKE || m == WM_TIMER;
    if !ours { return unsafe { DefWindowProcW(h, m, w, l) }; }
    STATE.with(|s| {
        // (busy: a message that came in during a call to another window; the timer asks again)
        let Ok(mut s) = s.try_borrow_mut() else { return };
        let Some(s) = s.as_mut() else { return };
        match m {
            WM_KEY => s.key([Key::Left, Key::Right, Key::Up, Key::Down][w.0 & 3], l.0 != 0),
            WM_DRAG if w.0 == 1 => s.drag_start(HWND(l.0 as _)),
            WM_DRAG => s.drag_end(HWND(l.0 as _)),
            WM_TAKE => s.take(HWND(l.0 as _)),
            WM_TIMER if w.0 == T_OFFER => s.offer_soon(),
            _ => s.tick(),
        }
    });
    LRESULT(0)
}

fn rc(r: RECT) -> Rc { Rc { l: r.left, t: r.top, r: r.right, b: r.bottom } }

fn window_rect(h: HWND) -> Option<Rc> { let mut r = RECT::default(); unsafe { GetWindowRect(h, &mut r) }.ok()?; Some(rc(r)) }

/// What one sees of the window: without the invisible border Windows adds for resizing.
fn frame(h: HWND) -> Option<Rc> {
    let mut r = RECT::default();
    match unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, std::mem::size_of::<RECT>() as u32) } { Ok(()) => Some(rc(r)), Err(_) => window_rect(h) }
}

struct Screen { all: Rc, work: Rc }

/// All screens, from left to right.
fn screens() -> Vec<Screen> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let v = unsafe { &mut *(l.0 as *mut Vec<Screen>) };
        let mut i = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(m, &mut i) }.as_bool() { v.push(Screen { all: rc(i.rcMonitor), work: rc(i.rcWork) }); }
        BOOL(1)
    }
    let mut v: Vec<Screen> = Vec::new();
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize)); }
    v.sort_by_key(|s| (s.all.l, s.all.t));
    v
}

/// The screen most of the window is on.
fn screen_of(list: &[Screen], r: &Rc) -> usize {
    let common = |s: &Rc| (r.r.min(s.r) - r.l.max(s.l)).max(0) as i64 * (r.b.min(s.b) - r.t.max(s.t)).max(0) as i64;
    (0..list.len()).max_by_key(|i| common(&list[*i].all)).unwrap_or(0)
}

fn style(h: HWND) -> WINDOW_STYLE { WINDOW_STYLE(unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32) }

/// A normal window that can change its size, and whose program answers.
pub fn fits(h: HWND) -> bool {
    if h.is_invalid() || crate::shell::is_desktop_window(h) { return false; }
    let (s, ex) = (style(h), WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32));
    if !s.contains(WS_VISIBLE) || s.contains(WS_CHILD) || !s.contains(WS_THICKFRAME) || ex.contains(WS_EX_NOACTIVATE) { return false; }
    // our bar and panels
    if crate::shell::class_of(h).starts_with("GalaxyStudio.Taskbar") { return false; }
    !unsafe { IsHungAppWindow(h) }.as_bool() && !crate::fullscreen::window_is_full(h)
}

fn zoomed(h: HWND) -> bool { unsafe { IsZoomed(h) }.as_bool() }

/// Snapped by Windows itself (Windows 10 1903 and newer can tell).
fn windows_snapped(h: HWND) -> bool {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    type F = unsafe extern "system" fn(HWND) -> BOOL;
    unsafe {
        let Ok(m) = GetModuleHandleW(w!("user32.dll")) else { return false };
        GetProcAddress(m, windows::core::s!("IsWindowArranged")).is_some_and(|f| std::mem::transmute::<_, F>(f)(h).as_bool())
    }
}

/// A window we have put into a zone: `placed` is where it ended up (anything else: it was moved
/// since), `before` its size and place from before.
struct Placed { zone: Zone, placed: Rc, before: Rc }

struct Drag { hwnd: HWND, start: Rc, placement: WINDOWPLACEMENT, was_max: bool, record: Option<Placed>, zone: Option<(Zone, Rc)>, cancelled: bool }

/// The preview's motion: from, to, since when.
struct Glide { from: Rc, to: Rc, t0: Instant, a0: f32, a1: f32, dur: f32 }

struct Snap {
    preview: HWND,
    placed: HashMap<isize, Placed>,
    drag: Option<Drag>,
    glide: Option<Glide>,
    minimized: Option<HWND>,
    /// Windows snaps dragged windows itself.
    native: bool,
    /// Offer the other half once the Win key is up.
    offer: Option<(Offer, Instant)>,
}

impl Snap {
    fn new(preview: HWND) -> Snap { Snap { preview, placed: HashMap::new(), drag: None, glide: None, minimized: None, native: false, offer: None } }

    /// The zone the window is in now, if it is still where we put it.
    fn zone(&mut self, h: HWND) -> Option<Zone> {
        if zoomed(h) { return Some(Zone::Max); }
        let now = frame(h)?;
        let p = self.placed.get(&(h.0 as isize))?;
        if p.zone != Zone::Max && p.placed.near(&now, 3) { return Some(p.zone); }
        self.placed.remove(&(h.0 as isize));
        None
    }

    /// Is the half beside this window free? Then the bar offers the other windows for it: at once
    /// after a drag, after a key once Win is released (more arrows may follow).
    fn offer(&mut self, h: HWND, now: bool) {
        self.offer = None;
        let Some(p) = self.placed.get(&(h.0 as isize)) else { return };
        let Some(zone) = logic::beside(p.zone) else { return };
        if !suggests() { return; }
        let list = screens();
        let Some(s) = list.get(screen_of(&list, &p.placed)) else { return };
        let area = logic::zone_rect(zone, s.work);
        // a window with a smallest size may reach into it; a snapped one may be there already
        if p.placed.shared(&area) * 5 > area.w() as i64 * area.h() as i64 { return; }
        let taken = [area.h() / 4, area.h() * 3 / 4].iter().any(|y| unsafe {
            let there = GetAncestor(WindowFromPoint(POINT { x: area.l + area.w() / 2, y: area.t + y }), GA_ROOT);
            there != h && self.placed.get(&(there.0 as isize)).is_some_and(|q| q.zone != Zone::Max && frame(there).is_some_and(|f| f.near(&q.placed, 3)))
        });
        if taken { return; }
        self.offer = Some((Offer { beside: h.0 as isize, zone, area }, Instant::now()));
        if now { self.offer_soon(); } else { unsafe { SetTimer(Some(self.preview), T_OFFER, 30, None); } }
    }

    fn offer_soon(&mut self) {
        let Some((o, since)) = self.offer else { unsafe { let _ = KillTimer(Some(self.preview), T_OFFER); } return };
        // (Win's release may never reach us: then nothing is offered)
        let late = since.elapsed().as_millis() > 4000;
        if !late && crate::keys::win_held() { return; }
        self.offer = None;
        unsafe { let _ = KillTimer(Some(self.preview), T_OFFER); }
        if late { return log("nothing offered: the Win key seems to be held"); }
        if unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) }.0 as isize != o.beside { return; }
        *OFFER.lock().unwrap() = Some(o);
        crate::keys::tell(WM_OFFER);
    }

    /// The window that was chosen for the offered half. The bar is bringing it to the front already.
    fn take(&mut self, h: HWND) {
        let Some(o) = offered() else { return };
        if unsafe { IsIconic(h) }.as_bool() { wait(800, || !unsafe { IsIconic(h) }.as_bool()); }
        let Some(now) = frame(h).filter(|_| fits(h) && !unsafe { IsIconic(h) }.as_bool()) else { return };
        let before = self.before(h, now);
        self.put(h, o.zone, o.area, before);
    }

    fn key(&mut self, k: Key, shift: bool) {
        self.offer = None;
        self.placed.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as _))) }.as_bool());
        let h = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) };
        // Up right after Down: back again
        if k == Key::Up && !shift && let Some(m) = self.minimized.take() && unsafe { IsIconic(m) }.as_bool() {
            unsafe { let _ = ShowWindowAsync(m, SW_RESTORE); let _ = SetForegroundWindow(m); }
            return;
        }
        self.minimized = None;
        if !fits(h) { return; }
        let list = screens();
        let (Some(now), false) = (frame(h), list.is_empty()) else { return };
        let zone = self.zone(h);
        let at = screen_of(&list, &now);
        if shift {
            let step = if k == Key::Left { -1 } else { 1 };
            let to = logic::neighbour(list.len(), at, step);
            if to != at { self.move_to_screen(h, zone, now, &list[at], &list[to]); }
            return;
        }
        match logic::key(zone, k) {
            Go::To { zone: Zone::Max, .. } => unsafe { let _ = ShowWindowAsync(h, SW_MAXIMIZE); },
            Go::To { zone: z, monitor } => {
                let to = &list[logic::neighbour(list.len(), at, monitor)];
                let before = self.before(h, now);
                self.put(h, z, logic::zone_rect(z, to.work), before);
                self.offer(h, false);
            }
            Go::Restore if zone == Some(Zone::Max) => unsafe { let _ = ShowWindowAsync(h, SW_RESTORE); },
            Go::Restore => if let Some(p) = self.placed.remove(&(h.0 as isize)) {
                // (its old place may be on a screen that is gone, or on another one)
                set_frame(h, inside(p.before, &list[at]));
            },
            Go::Minimize => if style(h).contains(WS_MINIMIZEBOX) {
                unsafe { let _ = ShowWindowAsync(h, SW_MINIMIZE); }
                self.minimized = Some(h);
            },
            Go::Nothing => {}
        }
    }

    /// Its size and place before it was snapped (kept from zone to zone).
    fn before(&self, h: HWND, now: Rc) -> Rc {
        if let Some(p) = self.placed.get(&(h.0 as isize)) { return p.before; }
        if zoomed(h) { return normal_rect(h).unwrap_or(now); }
        now
    }

    fn put(&mut self, h: HWND, zone: Zone, to: Rc, before: Rc) {
        if zoomed(h) { leave_max(h, to); }
        if let Some(placed) = set_frame(h, to) { self.placed.insert(h.0 as isize, Placed { zone, placed, before }); }
    }

    fn move_to_screen(&mut self, h: HWND, zone: Option<Zone>, now: Rc, from: &Screen, to: &Screen) {
        match zone {
            Some(Zone::Max) => {
                let n = normal_rect(h).unwrap_or(now);
                leave_max(h, inside(n.moved(to.work.l - from.work.l, to.work.t - from.work.t), to));
                unsafe { let _ = ShowWindowAsync(h, SW_MAXIMIZE); }
            }
            Some(z) => { let b = self.before(h, now); self.put(h, z, logic::zone_rect(z, to.work), b); }
            None => { set_frame(h, inside(now.moved(to.work.l - from.work.l, to.work.t - from.work.t), to)); }
        }
    }

    fn drag_start(&mut self, h: HWND) {
        self.offer = None;
        self.drag = None;
        if self.native || !wanted() || !fits(h) { return; }
        let was_max = zoomed(h);
        // (it may have moved a little until we hear of it: only its size has to be the zone's still)
        let size = frame(h).map(|f| (f.w(), f.h()));
        let record = self.placed.remove(&(h.0 as isize)).filter(|p| !was_max && size.is_some_and(|(w, h)| (w - p.placed.w()).abs() <= 3 && (h - p.placed.h()).abs() <= 3));
        let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let (Some(start), true) = (window_rect(h), unsafe { GetWindowPlacement(h, &mut placement) }.is_ok()) else { return };
        self.drag = Some(Drag { hwnd: h, start, placement, was_max, record, zone: None, cancelled: false });
        pressed(VK_ESCAPE);
        unsafe { SetTimer(Some(self.preview), T_DRAG, 10, None); }
    }

    /// During a drag: which edge is the pointer at? Then draw the preview's next step.
    fn tick(&mut self) {
        if let Some(d) = &mut self.drag {
            d.cancelled |= pressed(VK_ESCAPE);
            let mut p = POINT::default();
            let now = window_rect(d.hwnd);
            // (a changed size means a border is being dragged; a maximized window gets its old size
            // back first, and that isn't one. A mere click on its title is at the screen's edge too)
            let moving = now.is_some_and(|n| n != d.start && (d.was_max || n.w() == d.start.w() && n.h() == d.start.h()));
            let hit = if !moving || d.cancelled || unsafe { GetCursorPos(&mut p) }.is_err() { None } else {
                screens().iter().find_map(|s| {
                    let z = logic::edge(p.x, p.y, s.all, band(d.hwnd))?;
                    Some((z, logic::zone_rect(z, s.work)))
                })
            };
            if hit != d.zone {
                let (h, from, had) = (d.hwnd, now.unwrap_or_default(), d.zone.is_some());
                d.zone = hit;
                match hit { Some((_, to)) => self.show(h, if had { None } else { Some(from) }, to), None => self.hide() }
            }
        }
        self.draw();
        if self.drag.is_none() && self.glide.is_none() { unsafe { let _ = KillTimer(Some(self.preview), T_DRAG); } }
    }

    fn drag_end(&mut self, h: HWND) {
        // the pointer may have reached the edge since the last look
        self.tick();
        let Some(d) = self.drag.take() else { return };
        self.hide();
        if d.hwnd != h || !unsafe { IsWindow(Some(h)) }.as_bool() { return; }
        if windows_snapped(h) {
            self.native = true;
            log("Windows snaps dragged windows itself; leaving that to it");
            return;
        }
        let Some(now) = window_rect(h) else { return };
        // cancelled with Esc (the window may still be on its way back), or only clicked
        if d.cancelled || now == d.start && (!d.was_max || zoomed(h)) { if let Some(r) = d.record { self.placed.insert(h.0 as isize, r); } return; }
        let resized = !d.was_max && (now.w() != d.start.w() || now.h() != d.start.h());
        match d.zone {
            Some((Zone::Max, to)) if !resized => {
                unsafe { let _ = ShowWindowAsync(h, SW_MAXIMIZE); }
                // after "restore" it goes back to where the drag began, if that's on this screen
                // (or to its size from before it was snapped)
                let (x, y) = workspace(h);
                let begin = d.record.as_ref().map_or_else(|| rc(d.placement.rcNormalPosition).moved(x, y), |r| r.before);
                if to.contains(begin.l + begin.w() / 2, begin.t + begin.h() / 2) && wait(300, || zoomed(h)) { place_normal(h, begin, SW_SHOWMAXIMIZED); }
            }
            Some((zone, to)) if !resized => {
                let before = match &d.record { Some(r) => r.before, None if d.was_max => frame(h).unwrap_or(now), None => visible(h, d.start) };
                self.put(h, zone, to, before);
                self.offer(h, true);
            }
            // dragged out of its zone: its old size again, under the pointer
            None if !resized => if let Some(r) = d.record {
                let mut p = POINT::default();
                if unsafe { GetCursorPos(&mut p) }.is_ok() && let Some(f) = frame(h) { set_frame(h, logic::back_under_pointer(p.x, f, r.before.w(), r.before.h())); }
            },
            _ => {}
        }
    }

    // ---- the preview

    /// Glide to `to`; it grows out of the dragged window (`from`) or goes on from where it is.
    fn show(&mut self, under: HWND, from: Option<Rc>, to: Rc) {
        let gap = band(under);
        let to = Rc { l: to.l + gap, t: to.t + gap, r: to.r - gap, b: to.b - gap };
        let (here, a0) = self.at();
        let full = crate::surface::motion::full();
        let from = if !full { to } else if let (Some(f), true) = (from, a0 < 1.0) { f } else { here };
        self.glide = Some(Glide { from, to, t0: Instant::now(), a0, a1: OPACITY, dur: if full { GLIDE_S } else { crate::surface::motion::REDUCED_S } });
        // right behind the window that is being dragged
        unsafe { let _ = SetWindowPos(self.preview, Some(under), from.l, from.t, from.w(), from.h(), SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS); }
        self.draw();
    }

    fn hide(&mut self) {
        let (here, a0) = self.at();
        if a0 > 0.0 { self.glide = Some(Glide { from: here, to: here, t0: Instant::now(), a0, a1: 0.0, dur: FADE_S }); }
    }

    /// Where the preview is now, and how opaque.
    fn at(&self) -> (Rc, f32) {
        let Some(g) = &self.glide else { return (window_rect(self.preview).unwrap_or_default(), 0.0) };
        let t = crate::surface::motion::decelerate((g.t0.elapsed().as_secs_f32() / g.dur).min(1.0));
        (logic::between(g.from, g.to, t), g.a0 + (g.a1 - g.a0) * t)
    }

    fn draw(&mut self) {
        let Some(g) = &self.glide else { return };
        let done = g.t0.elapsed().as_secs_f32() >= g.dur;
        if done && g.from == g.to && g.a0 == g.a1 { return; }
        let (r, a) = self.at();
        unsafe {
            let _ = SetLayeredWindowAttributes(self.preview, COLORREF(0), a.round().clamp(0.0, 255.0) as u8, LWA_ALPHA);
            let _ = SetWindowPos(self.preview, None, r.l, r.t, r.w(), r.h(), SWP_NOACTIVATE | SWP_NOZORDER);
        }
        if !done { return; }
        if g.a1 == 0.0 { unsafe { let _ = ShowWindow(self.preview, SW_HIDE); } self.glide = None; }
        else { let (to, a1) = (g.to, g.a1); self.glide = Some(Glide { from: to, to, t0: Instant::now(), a0: a1, a1, dur: 0.001 }); }
    }
}

/// Is this key down, or was it since the last question?
fn pressed(k: VIRTUAL_KEY) -> bool { unsafe { GetAsyncKeyState(k.0 as i32) != 0 } }

/// How close to an edge counts: 8 pixels at 100 %.
fn band(h: HWND) -> i32 { (8 * unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) }.max(96) / 96) as i32 }

/// `r` moved (and, where it must be, made smaller) so that it lies on this screen.
fn inside(r: Rc, s: &Screen) -> Rc {
    let (w, h) = (r.w().min(s.work.w()), r.h().min(s.work.h()));
    let (l, t) = (r.l.clamp(s.work.l, s.work.r - w), r.t.clamp(s.work.t, s.work.b - h));
    Rc { l, t, r: l + w, b: t + h }
}

/// A window rectangle as one sees it, by the invisible border the window has now.
fn visible(h: HWND, r: Rc) -> Rc {
    let (Some(o), Some(f)) = (window_rect(h), frame(h)) else { return r };
    Rc { l: r.l + f.l - o.l, t: r.t + f.t - o.t, r: r.r + f.r - o.r, b: r.b + f.b - o.b }
}

/// The part of "normal position" Windows counts from: the work area's corner, not the screen's.
fn workspace(h: HWND) -> (i32, i32) {
    let mut i = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i); }
    (i.rcWork.left - i.rcMonitor.left, i.rcWork.top - i.rcMonitor.top)
}

/// Where a maximized window goes when it is restored.
fn normal_rect(h: HWND) -> Option<Rc> {
    let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(h, &mut p) }.ok()?;
    let (x, y) = workspace(h);
    Some(rc(p.rcNormalPosition).moved(x, y))
}

/// Set where the window is when it isn't maximized, and which of the two it is now.
fn place_normal(h: HWND, to: Rc, show: SHOW_WINDOW_CMD) -> bool {
    let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if unsafe { GetWindowPlacement(h, &mut p) }.is_err() { return false; }
    let (x, y) = workspace(h);
    let r = to.moved(-x, -y);
    p.rcNormalPosition = RECT { left: r.l, top: r.t, right: r.r, bottom: r.b };
    p.showCmd = show.0 as u32;
    p.flags = WINDOWPLACEMENT_FLAGS(0);
    unsafe { SetWindowPlacement(h, &p) }.is_ok()
}

/// Out of full size straight to `to`, without showing the old size in between.
fn leave_max(h: HWND, to: Rc) {
    if place_normal(h, to, SW_SHOWNORMAL) && wait(300, || !zoomed(h)) { return; }
    unsafe { let _ = ShowWindowAsync(h, SW_RESTORE); }
    wait(300, || !zoomed(h));
}

fn wait(ms: u64, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if done() { return true; }
        if Instant::now() >= end { return false; }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Put the window so that what one sees of it fills `to`. Returns where it ended up. Its program does
/// the moving; one that changes its scale on another screen or has a smallest size needs a second go.
fn set_frame(h: HWND, to: Rc) -> Option<Rc> {
    let mut want = to;
    for _ in 0..3 {
        let (o, f) = (window_rect(h)?, frame(h)?);
        let r = Rc { l: want.l + o.l - f.l, t: want.t + o.t - f.t, r: want.r + o.r - f.r, b: want.b + o.b - f.b };
        if unsafe { SetWindowPos(h, None, r.l, r.t, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) }.is_err() {
            log("a window can't be moved (it may run as administrator)");
            return None;
        }
        if wait(120, || frame(h).is_some_and(|f| f.near(&want, 1))) { return Some(want); }
        // it stayed larger than asked: at least keep it on the screen, against the outer edge
        let f = frame(h)?;
        let (over_w, over_h) = (f.w() - to.w(), f.h() - to.h());
        if over_w > 1 || over_h > 1 {
            let work = { let list = screens(); let i = screen_of(&list, &to); list.get(i)?.work };
            let l = if over_w > 1 { to.l.min(work.r - f.w()).max(work.l) } else { to.l };
            let t = if over_h > 1 { to.t.min(work.b - f.h()).max(work.t) } else { to.t };
            want = Rc { l, t, r: l + to.w().max(f.w()), b: t + to.h().max(f.h()) };
        }
    }
    frame(h)
}
