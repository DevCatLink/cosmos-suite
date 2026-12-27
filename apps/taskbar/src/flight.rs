//! A window turns into its app icon and lands on its button when it is minimized, and opens out of
//! it when it comes back. Windows 11 asks a taskbar that isn't its own for the button
//! (HSHELL_GETMINRECT), but then only fades the window where it is; so the window's live picture,
//! which Windows' compositor scales, is moved in a window of our own that lies on top, lets clicks
//! through and takes no focus. On the way its corners round off and it blends into the icon
//! (`morph.rs`). Where Windows doesn't offer what that needs, the plain picture shrinks and fades.
//!
//! Windows' own animation is switched off for the moment (`hush`), or both would play. (Switching
//! it off for the one window, with DWMWA_TRANSITIONS_FORCEDISABLED, was accepted for other
//! programs' windows, but on a real laptop both still played.) So only what the bar itself starts
//! can fly: a window minimized by its own button has begun Windows' animation before anybody hears
//! of it. The window itself is minimized once its picture lies over it, and comes back once the
//! picture has arrived.
//!
//! Each flight has its own thread, paced by the compositor (120 Hz where the screen has it), so the
//! bar never waits for one. Nothing runs while no window is minimized or restored.

use std::sync::Mutex;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

/// The plain shrinking picture, in seconds.
const DOWN: f32 = 0.26;
const UP: f32 = 0.2;
/// The spring of the flight into the icon: a small bounce on arrival (1 = none).
const STIFF: f32 = 210.0;
const DAMP: f32 = 0.86;
/// "Minimize all" sends many at once: the first ones fly.
const AT_ONCE: usize = 5;

/// A flight on its way, and the order to turn around that it hasn't seen yet.
struct Air { h: isize, turn: Option<Turn> }
struct Turn { down: bool, button: RECT, act: Act }
/// The windows in flight, one flight each.
static IN_AIR: Mutex<Vec<Air>> = Mutex::new(Vec::new());

fn take_turn(h: isize) -> Option<Turn> { IN_AIR.lock().unwrap().iter_mut().find(|a| a.h == h).and_then(|a| a.turn.take()) }
/// The flight is over, unless it was told to turn around just now.
fn land(h: isize) -> Option<Turn> {
    let mut air = IN_AIR.lock().unwrap();
    let i = air.iter().position(|a| a.h == h)?;
    let turn = air[i].turn.take();
    if turn.is_none() { air.swap_remove(i); }
    turn
}

/// Since when Windows' animation is off because of us.
static HUSHED: Mutex<Option<Instant>> = Mutex::new(None);
const HUSH_MS: u128 = 700;

fn windows_animates() -> bool {
    let mut a = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
    unsafe { SystemParametersInfoW(SPI_GETANIMATION, a.cbSize, Some(&mut a as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok() && a.iMinAnimate != 0
}

/// For this session only: never written to the user's settings, so signing out undoes it at the latest.
fn set_windows_animates(on: bool) -> bool {
    let mut a = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: on as i32 };
    unsafe { SystemParametersInfoW(SPI_SETANIMATION, a.cbSize, Some(&mut a as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()
}

/// Windows' setting "animate windows when minimizing and maximizing", as the user has it.
fn wanted() -> bool { HUSHED.lock().unwrap().is_some() || windows_animates() }

/// Keep Windows from animating windows for a moment. False: it is off anyway, or can't be.
pub fn hush() -> bool {
    let mut l = HUSHED.lock().unwrap();
    if l.is_none() && !(windows_animates() && set_windows_animates(false) && !windows_animates()) { return false; }
    *l = Some(Instant::now());
    true
}

/// Give Windows its animation back once the moment is over (`now`: at once). True: not yet.
pub fn unhush(now: bool) -> bool {
    let mut l = HUSHED.lock().unwrap();
    let Some(t) = *l else { return false };
    if !now && t.elapsed().as_millis() < HUSH_MS { return true; }
    set_windows_animates(true);
    *l = None;
    false
}

/// At start: a bar that was ended in the middle of a flight left the animation off. The user's own
/// setting says how it should be.
pub fn heal() {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let (mut b, mut n) = ([0u16; 8], 16u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Control Panel\Desktop\WindowMetrics"), w!("MinAnimate"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)) };
    if r.is_ok() && b[0] == b'1' as u16 && b[1] == 0 && !windows_animates() && set_windows_animates(true) && windows_animates() { crate::modules::log("minimize: Windows' animation is on again, as in the user's settings"); }
}

/// What a flight does to the window itself: minimize it, or bring it back. Told whether there was a
/// picture to show. Called exactly once.
pub type Act = Box<dyn FnOnce(bool) + Send>;

/// Send `h` to its `button` (where the icon is; `down`) or from there to its place. `last`: where it
/// was seen last. A window that is on its way already turns around where it is. Returns why not
/// (`act` wasn't called then).
pub fn start(h: isize, button: RECT, down: bool, last: Option<RECT>, look: Option<crate::morph::Look>, act: Act) -> Result<(), &'static str> {
    if !wanted() { return Err("animations are off"); }
    {
        let mut air = IN_AIR.lock().unwrap();
        if let Some(a) = air.iter_mut().find(|a| a.h == h) { a.turn = Some(Turn { down, button, act }); return Ok(()); }
        if air.len() >= AT_ONCE { return Err("many at once"); }
    }
    let win = HWND(h as _);
    let Some(place) = place(win, last) else { return Err("its place isn't known") };
    if fills_the_screen(win, place) { return Err("full screen"); }
    // (only the bar's own thread starts flights, so nobody else can have added it since)
    IN_AIR.lock().unwrap().push(Air { h, turn: None });
    let act = std::sync::Arc::new(Mutex::new(Some(act)));
    let theirs = act.clone();
    let r = std::thread::Builder::new().name("window-flight".into()).stack_size(512 << 10).spawn(move || {
        let act = theirs.lock().unwrap().take();
        unsafe { fly(HWND(h as _), place, button, down, look, act); }
        // (what came too late for a flight that failed still has to happen)
        while let Some(t) = land(h) { (t.act)(false); }
    });
    if r.is_err() { IN_AIR.lock().unwrap().retain(|a| a.h != h); return Err("no thread"); }
    Ok(())
}

/// The window's rect on the screen, also when it is minimized already.
fn place(h: HWND, last: Option<RECT>) -> Option<RECT> {
    unsafe {
        let mut r = RECT::default();
        if !IsIconic(h).as_bool() { return GetWindowRect(h, &mut r).is_ok().then_some(r); }
        // (a snapped window's own notes name the place it had before it was snapped)
        // (unless that was on a screen that is gone)
        if let Some(l) = last && !MonitorFromRect(&l, MONITOR_DEFAULTTONULL).is_invalid() { return last; }
        let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(h, &mut p).ok()?;
        let n = p.rcNormalPosition;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromRect(&n, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return None; }
        if p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 { return Some(mi.rcWork); }
        // counted from the work area, except for tool windows
        let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        let (x, y) = if tool { (0, 0) } else { (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top) };
        Some(RECT { left: n.left + x, top: n.top + y, right: n.right + x, bottom: n.bottom + y })
    }
}

/// A full-screen game or video: nothing may lie over it. (A maximized window covers the screen too
/// where the bar hides itself.)
fn fills_the_screen(h: HWND, r: RECT) -> bool {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return false; }
        let m = mi.rcMonitor;
        if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom { return false; }
        let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let max = GetWindowPlacement(h, &mut p).is_ok() && (p.showCmd == SW_SHOWMAXIMIZED.0 as u32 || p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0);
        !max
    }
}

/// Where the picture is and how opaque, `t` of the way (0 to 1) from the window to its button.
/// The width narrows a little ahead of the way down, so that it is drawn into the button.
fn at(win: RECT, button: RECT, t: f32) -> (RECT, u8) {
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let (w, h) = ((win.right - win.left).max(1) as f32, (win.bottom - win.top).max(1) as f32);
    let (bw, bh) = ((button.right - button.left) as f32, (button.bottom - button.top) as f32);
    let small = (bw / w).min(bh / h) * 0.8;
    let k = mix(1.0, small, 1.0 - (1.0 - t).powf(1.35));
    let cx = mix((win.left + win.right) as f32, (button.left + button.right) as f32, t) / 2.0;
    let cy = mix((win.top + win.bottom) as f32, (button.top + button.bottom) as f32, t) / 2.0;
    let (rw, rh) = ((w * k / 2.0).max(1.0), (h * k / 2.0).max(1.0));
    let rect = RECT { left: (cx - rw).round() as i32, top: (cy - rh).round() as i32, right: (cx + rw).round() as i32, bottom: (cy + rh).round() as i32 };
    // it fades over the last third, into the button
    let a = 1.0 - ((t - 0.66) / 0.34).clamp(0.0, 1.0);
    (rect, (255.0 * a).round() as u8)
}

/// Slow, quick, slow: no hard start and no hard stop.
fn ease(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST { return LRESULT(HTTRANSPARENT as isize); }
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Runs the act when it goes out of scope at the latest: whatever fails, the window must follow.
struct Pending(Option<Act>);
impl Pending { fn run(&mut self, shown: bool) -> bool { self.0.take().map(|a| a(shown)).is_some() } }
impl Drop for Pending { fn drop(&mut self) { self.run(false); } }

/// How far a flight is: 0 = the window's place, 1 = the icon, a little beyond during the bounce.
struct Spring { p: f32, v: f32, to: f32 }
impl Spring {
    fn step(&mut self, dt: f32) {
        let c = 2.0 * DAMP * STIFF.sqrt();
        // (after a pause, e.g. the PC slept, it goes on instead of flying off)
        let dt = dt.min(0.1);
        // (small steps: a late frame must not make it swing)
        let n = (dt / 0.002).ceil().clamp(1.0, 50.0);
        for _ in 0..n as u32 {
            self.v += ((self.to - self.p) * STIFF - self.v * c) * dt / n;
            self.p += self.v * dt / n;
        }
    }
    /// A window that comes back has arrived when it fills its place; the bounce is for the icon.
    fn arrived(&self) -> bool { if self.to == 0.0 { self.p <= 0.004 } else { (self.p - 1.0).abs() < 0.003 && self.v.abs() < 0.06 } }
}

/// What shows the flight.
enum Picture { Morph(crate::morph::Morph), Plain(isize) }

unsafe fn fly(src: HWND, win: RECT, mut button: RECT, mut down: bool, look: Option<crate::morph::Look>, act: Option<Act>) {
    let mut act = Pending(act);
    unsafe {
        let class = w!("GalaxyStudio.Taskbar.Flight");
        let Ok(inst) = GetModuleHandleW(None) else { return };
        // (fails when it exists already)
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: class, ..Default::default() });
        // (room for the bounce around the icon)
        let more = (button.right - button.left) / 2;
        let all = RECT { left: win.left.min(button.left - more), top: win.top.min(button.top - more), right: win.right.max(button.right + more), bottom: win.bottom.max(button.bottom + more) };
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP;
        let Ok(h) = CreateWindowExW(ex, class, w!(""), WS_POPUP, all.left, all.top, all.right - all.left, all.bottom - all.top, None, None, Some(inst.into()), None) else { return };
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        let yes = BOOL(1);
        for a in [DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_EXCLUDED_FROM_PEEK] { let _ = DwmSetWindowAttribute(h, a, &yes as *const _ as _, 4); }
        let picture = look.and_then(|l| crate::morph::Morph::new(h, src, win, (all.left, all.top), &l)).map(Picture::Morph)
            .or_else(|| {
                let thumb = DwmRegisterThumbnail(h, src).ok()?;
                // a window that was minimized before we came has no picture, only a stub
                let size = DwmQueryThumbnailSourceSize(thumb).unwrap_or_default();
                if size.cx > 170 && size.cy > 60 { return Some(Picture::Plain(thumb)); }
                let _ = DwmUnregisterThumbnail(thumb);
                None
            });
        if let Some(picture) = picture {
            let show = |p: f32, button: RECT| match &picture {
                Picture::Morph(m) => m.show(p, button),
                Picture::Plain(thumb) => {
                    let (r, opacity) = at(win, button, p.clamp(0.0, 1.0));
                    let _ = DwmUpdateThumbnailProperties(*thumb, &DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                        rcDestination: RECT { left: r.left - all.left, top: r.top - all.top, right: r.right - all.left, bottom: r.bottom - all.top },
                        opacity, fVisible: BOOL(1), fSourceClientAreaOnly: BOOL(0), ..Default::default()
                    });
                }
            };
            let mut s = Spring { p: if down { 0.0 } else { 1.0 }, v: 0.0, to: if down { 1.0 } else { 0.0 } };
            show(s.p, button);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            if down {
                // the picture must be on the screen before the window goes
                let _ = DwmFlush();
                act.run(true);
            }
            let (mut last, mut t) = (Instant::now(), if down { 0.0 } else { 1.0 });
            loop {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                let there = match &picture {
                    Picture::Morph(_) => { s.step(dt); s.arrived() }
                    Picture::Plain(_) => {
                        t = (t + if down { dt / DOWN } else { -dt / UP }).clamp(0.0, 1.0);
                        s.p = ease(t);
                        t == s.to
                    }
                };
                let turn = if there {
                    show(s.to, button);
                    // arrived: the window comes back under its picture, then the picture goes
                    if act.run(true) {
                        let t0 = Instant::now();
                        while IsIconic(src).as_bool() && t0.elapsed().as_millis() < 300 { std::thread::sleep(std::time::Duration::from_millis(4)); }
                        for _ in 0..2 { let _ = DwmFlush(); }
                    }
                    let Some(turn) = land(src.0 as isize) else { break };
                    Some(turn)
                } else { take_turn(src.0 as isize) };
                if let Some(turn) = turn {
                    // what was to happen on arrival isn't wanted any more
                    act.0 = Some(turn.act);
                    (down, button) = (turn.down, turn.button);
                    s.to = if down { 1.0 } else { 0.0 };
                    if down { act.run(true); }
                }
                show(s.p, button);
                // (waits for the compositor's next picture; without it, about a frame)
                if DwmFlush().is_err() { std::thread::sleep(std::time::Duration::from_millis(8)); }
            }
            if let Picture::Plain(thumb) = picture { let _ = DwmUnregisterThumbnail(thumb); }
        }
        let _ = DestroyWindow(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flies_from_the_window_into_the_button() {
        let win = RECT { left: 100, top: 50, right: 1700, bottom: 950 };
        let button = RECT { left: 1140, top: 1036, right: 1180, bottom: 1076 };
        assert_eq!(at(win, button, 0.0), (win, 255));
        let (r, a) = at(win, button, 1.0);
        assert!(a == 0 && r.left >= button.left && r.right <= button.right && r.top >= button.top && r.bottom <= button.bottom, "{r:?} {a}");
        // it only gets smaller and keeps its shape on the way
        let mut before = 1600;
        for i in 1..=20 {
            let (r, _) = at(win, button, i as f32 / 20.0);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            assert!(w <= before && (w as f32 * 9.0 / 16.0 - h as f32).abs() < 2.0, "{i}: {w}x{h}");
            before = w;
        }
        assert!(ease(0.0) == 0.0 && ease(1.0) == 1.0 && ease(0.5) == 0.5);
    }

    #[test]
    fn bounces_on_the_icon_but_not_on_the_window() {
        for hz in [60.0, 120.0] {
            let mut s = Spring { p: 0.0, v: 0.0, to: 1.0 };
            let (mut n, mut top) = (0, 0.0f32);
            while !s.arrived() { s.step(1.0 / hz); top = top.max(s.p); n += 1; assert!(n < 200); }
            assert!(top > 1.002 && top < 1.03, "{top}");
            assert!(n as f32 / hz < 0.6, "{n} frames at {hz} Hz");
            // a pause in the middle (the PC slept): it still arrives
            let mut s = Spring { p: 0.4, v: 5.0, to: 1.0 };
            let mut n = 0;
            while !s.arrived() { s.step(if n == 1 { 30.0 } else { 1.0 / hz }); assert!(s.p.abs() < 2.0); n += 1; assert!(n < 200); }
            // turned around in the middle: it goes on from there
            let mut s = Spring { p: 0.5, v: 4.0, to: 0.0 };
            let mut n = 0;
            while !s.arrived() { s.step(1.0 / hz); assert!(s.p < 1.0); n += 1; assert!(n < 200); }
        }
    }
}
