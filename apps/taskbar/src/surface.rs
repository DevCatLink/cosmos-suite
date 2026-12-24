//! One of our windows drawn with egui: its swap chain, egui context and the Win32 → egui input
//! translation. A surface redraws only when asked (input, a model change, or an animation that
//! egui is running), so an idle bar costs nothing.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Pos2, pos2, vec2};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use crate::ffi::WM_MOUSELEAVE;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{Device, Swap, painter::Painter};

pub struct Surface {
    pub hwnd: HWND,
    swap: Option<Swap>,
    painter: Painter,
    pub ctx: egui::Context,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    /// Pointer position in points while it is over this window.
    pub pointer: Option<Pos2>,
    /// Mouse-wheel notches since the last frame (positive = away from the user).
    pub wheel: f32,
    /// When the next frame is due (None = idle).
    pub repaint_at: Option<Instant>,
    pub scale: f32,
    /// Pointer positions are clamped into this rect (points): the bar's transparent margins
    /// act as part of the bar, so flinging the mouse to the screen edge still hits buttons.
    pub clamp: Option<egui::Rect>,
    start: Instant,
    tracking: bool,
    /// Frosted glass: the blurred backdrop behind this window's card (created on first use).
    backdrop: Option<crate::glass::Backdrop>,
    backdrop_failed: bool,
    /// Frosted glass the accent way (window acrylic + rounded region), see glass::Method.
    win_glass: crate::glass::WindowGlass,
    /// The accent was switched off explicitly for a surface that doesn't use it (once).
    accent_cleared: bool,
    /// Name for taskbar.log ("panel", "menu"…) and whether its glass line was written.
    pub name: &'static str,
    glass_logged: bool,
    /// false = this surface never gets the composition backdrop (the docked bar uses the accent).
    pub allow_backdrop: bool,
    /// The window is cut to its glass card (every popup); the bar keeps its transparent margins,
    /// which catch clicks flung at the screen edge.
    pub clip_to_card: bool,
    /// The window takes the keyboard focus when shown (panels, search, menus): with glass "auto"
    /// it may use the composition backdrop, which only blurs while the window is active.
    pub takes_focus: bool,
    /// Never takes the focus, but keeps its frame "active" for DWM (see `frame_active`), so the
    /// composition backdrop blurs live there too: notification banners and the volume pop-up.
    pub live_blur: bool,
    /// Opening animation in progress.
    open_anim: Option<(Instant, OpenAnim)>,
    /// Closing motion in progress; `closed` = it just ended (the caller hides the window).
    close_anim: Option<(Instant, OpenAnim)>,
    closed: bool,
    /// Primary press position (points), to recognise a tap at the release without egui.
    press: Option<Pos2>,
    /// First half of a character typed as two WM_CHAR messages (emoji).
    high_surrogate: Option<u16>,
    /// Largest texture egui may use; changed by one to make it send its letters again (`renew`).
    max_tex: usize,
    /// A primary press + release (mouse click or touch tap) waiting for the next frame...
    tap_pending: Option<Pos2>,
    /// ...and the one the last frame's egui pass saw. Callers use it as a fallback for buttons
    /// that must react to a release even when egui didn't report a click (see bar.rs).
    pub last_tap: Option<Pos2>,
}

/// One UI 9 motion for everything the bar opens (the numbers for other Cosmos apps to copy):
/// - open panels (Control Center, notifications, search, Now Bar card): slide up 28 px from the
///   bar + fade + scale 0.98 → 1.0, 260 ms, cubic-bezier(0.22, 1, 0.36, 1) ("emphasized decelerate")
/// - close panels: the reverse, back down into the bar, 200 ms, cubic-bezier(0.4, 0, 1, 1) (ease-in)
/// - menus: scale 0.96 → 1.0 + fade from the click point, 140 ms, same decelerate curve
/// - reduced motion (Windows "Animation effects" off, or Battery saver): 80 ms fades only
#[derive(Clone, Copy, PartialEq)]
pub enum OpenAnim {
    Slide,
    Scale,
}

pub mod motion {
    pub const OPEN_S: f32 = 0.26;
    pub const CLOSE_S: f32 = 0.20;
    pub const MENU_S: f32 = 0.14;
    pub const REDUCED_S: f32 = 0.08;
    pub const SLIDE_PX: f32 = 28.0;

    /// CSS-style cubic-bezier(x1, y1, x2, y2) at time t (0..1), solved for x by Newton steps.
    pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let c = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
        let dc = |a: f32, b: f32, s: f32| 3.0 * a * (1.0 - s) * (1.0 - s) + 6.0 * (b - a) * s * (1.0 - s) + 3.0 * (1.0 - b) * s * s;
        let mut s = t;
        for _ in 0..6 {
            let d = dc(x1, x2, s);
            if d.abs() < 1e-5 { break; }
            s = (s - (c(x1, x2, s) - t) / d).clamp(0.0, 1.0);
        }
        c(y1, y2, s)
    }
    pub fn decelerate(t: f32) -> f32 { bezier(0.22, 1.0, 0.36, 1.0, t) }
    pub fn accelerate(t: f32) -> f32 { bezier(0.4, 0.0, 1.0, 1.0, t) }

    /// Full motion allowed (else 80 ms fades): Windows' animation setting and no Battery saver.
    pub fn full() -> bool { crate::app::animations_on() && !crate::glass::battery_saver() }

    static FRAME_US: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// One display frame in seconds, from DWM's composition timing (the refresh rate DWM composes
    /// at: 60 Hz on the laptop, 144 Hz+ on the desktop). Animations are paced by DwmFlush, so they
    /// already run at this rate; timed repaints (scrolling titles, …) use it instead of a fixed 60.
    pub fn frame_s() -> f32 {
        let us = FRAME_US.load(std::sync::atomic::Ordering::Relaxed);
        if us != 0 { return us as f32 / 1e6; }
        refresh_timing()
    }

    /// Read the refresh rate again (display changes); returns the frame time in seconds.
    pub fn refresh_timing() -> f32 {
        use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
        let mut t = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        let hz = if unsafe { DwmGetCompositionTimingInfo(windows::Win32::Foundation::HWND::default(), &mut t) }.is_ok() && t.rateRefresh.uiDenominator != 0 {
            t.rateRefresh.uiNumerator as f32 / t.rateRefresh.uiDenominator as f32
        } else { 60.0 };
        let hz = if hz.is_finite() && hz >= 24.0 { hz.min(500.0) } else { 60.0 };
        let us = (1e6 / hz).round() as u32;
        if FRAME_US.swap(us, std::sync::atomic::Ordering::Relaxed) != us { crate::modules::log(&format!("display: animations at {hz:.0} Hz")); }
        us as f32 / 1e6
    }
}

const MAX_TEX: usize = 8192;

/// One UTF-16 unit typed; the character once it is complete.
fn utf16_char(high: &mut Option<u16>, unit: u16) -> Option<char> {
    let first = high.take();
    match unit {
        0xD800..=0xDBFF => { *high = Some(unit); None }
        0xDC00..=0xDFFF => char::decode_utf16([first?, unit]).next()?.ok(),
        _ => char::from_u32(unit as u32),
    }
}

fn lo(l: LPARAM) -> f32 { (l.0 & 0xffff) as i16 as f32 }
fn hi(l: LPARAM) -> f32 { ((l.0 >> 16) & 0xffff) as i16 as f32 }

impl Surface {
    pub fn new(dev: &Device, hwnd: HWND) -> Result<Self, String> {
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
        Ok(Surface {
            hwnd, swap: None, painter: Painter::new(&dev.device)?, ctx, events: Vec::new(), modifiers: Default::default(),
            pointer: None, wheel: 0.0, repaint_at: Some(Instant::now()), scale, clamp: None, start: Instant::now(), tracking: false,
            backdrop: None, backdrop_failed: false, win_glass: Default::default(), accent_cleared: false, name: "surface", glass_logged: false,
            allow_backdrop: true, clip_to_card: true, takes_focus: false, live_blur: false, open_anim: None, close_anim: None, closed: false,
            press: None, high_surrogate: None, max_tex: MAX_TEX, tap_pending: None, last_tap: None,
        })
    }

    /// THE glass path: every window the bar opens (bar, panels, Control Center and its popups,
    /// Now Bar card, search, Start, menus, previews, tooltips, banners) is made here, so none can
    /// miss its glass: the log name and whether it takes the keyboard focus ("auto" glass then
    /// gives it the rounded live blur while it is the foreground window; windows that never take
    /// the focus get the solid One UI card). The card itself is drawn by `ui::glass`, which asks
    /// the surface for the blur under exactly that rect every frame; the window is cut to it.
    pub fn make_glass_surface(dev: &Device, hwnd: HWND, name: &'static str, takes_focus: bool) -> Result<Self, String> {
        let mut s = Surface::new(dev, hwnd)?;
        s.name = name;
        s.takes_focus = takes_focus;
        Ok(s)
    }

    /// The graphics device was replaced: everything made with the old one goes.
    pub fn renew(&mut self, dev: &Device) -> Result<(), String> {
        self.swap = None; // first, as a window takes only one composition target
        self.painter = Painter::new(&dev.device)?;
        // egui sends its letters only once; with another size limit it draws and sends them again
        self.max_tex = if self.max_tex == MAX_TEX { MAX_TEX - 1 } else { MAX_TEX };
        self.request();
        Ok(())
    }

    pub fn request(&mut self) { self.repaint_at = Some(Instant::now()); }

    /// Start the opening motion (a short fade with reduced motion).
    pub fn animate_open(&mut self, kind: OpenAnim) {
        self.open_anim = Some((Instant::now(), kind));
        self.close_anim = None;
        self.closed = false;
        self.request();
    }

    /// Start the closing motion; the window stays up until `take_closed()` says it ended.
    pub fn animate_close(&mut self, kind: OpenAnim) {
        if self.close_anim.is_some() { return; }
        self.open_anim = None;
        self.close_anim = Some((Instant::now(), kind));
        self.request();
    }

    pub fn closing(&self) -> bool { self.close_anim.is_some() }

    /// The closing motion has just ended: hide the window now.
    pub fn take_closed(&mut self) -> bool { std::mem::take(&mut self.closed) }

    pub fn due(&self) -> bool { self.repaint_at.is_some_and(|t| t <= Instant::now()) }

    pub fn client_px(&self) -> (u32, u32) {
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut r); }
        ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
    }

    fn mods() -> egui::Modifiers {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let alt = down(VK_MENU);
        // Windows reports AltGr as Ctrl+Alt; it types characters (@ € \ on a German keyboard)
        let ctrl = down(VK_CONTROL) && !alt;
        egui::Modifiers { alt, ctrl, shift: down(VK_SHIFT), mac_cmd: false, command: ctrl }
    }

    fn pos(&self, l: LPARAM) -> Pos2 {
        let p = pos2(lo(l) / self.scale, hi(l) / self.scale);
        match self.clamp { Some(r) => r.shrink(1.0).clamp(p), None => p }
    }

    /// Translate a window message into egui input. Returns true when it was an input message.
    pub fn on_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let button = |b: egui::PointerButton, pressed: bool, this: &mut Self| {
            let pos = this.pos(l);
            // A press/release can come without any WM_MOUSEMOVE before it: injected input
            // (SendInput without a move), touch taps, or a click right after a window appeared
            // under a still pointer. Tell egui where the pointer is first, and start leave
            // tracking, so hover state and the hit test agree with the button event.
            if this.pointer != Some(pos) {
                this.pointer = Some(pos);
                this.events.push(egui::Event::PointerMoved(pos));
                this.track_leave();
            }
            if b == egui::PointerButton::Primary {
                if pressed { this.press = Some(pos); }
                else if this.press.take().is_some_and(|p0| p0.distance(pos) <= 8.0) { this.tap_pending = Some(pos); }
            }
            this.modifiers = Self::mods();
            this.events.push(egui::Event::PointerButton { pos, button: b, pressed, modifiers: this.modifiers });
            // keep receiving the release (and drags) when the pointer leaves the window
            unsafe { if pressed { SetCapture(this.hwnd); } else { let _ = ReleaseCapture(); } }
        };
        match msg {
            // the glass depends on being the foreground window (see frame): redraw, and let the
            // app handle the message too
            WM_ACTIVATE => { self.request(); return false; }
            WM_MOUSEMOVE => {
                let p = self.pos(l);
                self.pointer = Some(p);
                self.events.push(egui::Event::PointerMoved(p));
                self.track_leave();
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.pointer = None;
                self.events.push(egui::Event::PointerGone);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => button(egui::PointerButton::Primary, true, self),
            WM_LBUTTONUP => button(egui::PointerButton::Primary, false, self),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => button(egui::PointerButton::Secondary, true, self),
            WM_RBUTTONUP => button(egui::PointerButton::Secondary, false, self),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => button(egui::PointerButton::Middle, true, self),
            WM_MBUTTONUP => button(egui::PointerButton::Middle, false, self),
            WM_MOUSEWHEEL => {
                let notches = ((w.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                self.wheel += notches;
                self.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, notches), phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown, modifiers: Self::mods(),
                });
            }
            WM_KEYDOWN | WM_KEYUP => {
                use egui::Key as K;
                let key = match VIRTUAL_KEY(w.0 as u16) {
                    VK_ESCAPE => Some(K::Escape), VK_RETURN => Some(K::Enter), VK_TAB => Some(K::Tab),
                    VK_UP => Some(K::ArrowUp), VK_DOWN => Some(K::ArrowDown), VK_LEFT => Some(K::ArrowLeft), VK_RIGHT => Some(K::ArrowRight),
                    VK_SPACE => Some(K::Space), VK_BACK => Some(K::Backspace), VK_DELETE => Some(K::Delete),
                    VK_HOME => Some(K::Home), VK_END => Some(K::End), VK_A => Some(K::A), VK_C => Some(K::C), VK_X => Some(K::X),
                    _ => None,
                };
                self.modifiers = Self::mods();
                if msg == WM_KEYDOWN && self.modifiers.ctrl && VIRTUAL_KEY(w.0 as u16) == VK_V
                    && let Some(t) = clipboard_text() { self.events.push(egui::Event::Paste(t)); }
                // egui edits text on Copy/Cut events, not on Ctrl+C/X keys
                if msg == WM_KEYDOWN && self.modifiers.ctrl && VIRTUAL_KEY(w.0 as u16) == VK_C { self.events.push(egui::Event::Copy); }
                if msg == WM_KEYDOWN && self.modifiers.ctrl && VIRTUAL_KEY(w.0 as u16) == VK_X { self.events.push(egui::Event::Cut); }
                let Some(key) = key else { return true };
                self.events.push(egui::Event::Key { key, physical_key: None, pressed: msg == WM_KEYDOWN, repeat: false, modifiers: self.modifiers });
            }
            WM_CHAR => {
                // typed text (layout- and dead-key aware, from TranslateMessage)
                let c = utf16_char(&mut self.high_surrogate, w.0 as u16).filter(|c| !c.is_control());
                if let Some(c) = c.filter(|_| !Self::mods().ctrl) { self.events.push(egui::Event::Text(c.to_string())); }
            }
            _ => return false,
        }
        self.request();
        true
    }

    /// Ask for WM_MOUSELEAVE (once per entry).
    fn track_leave(&mut self) {
        if self.tracking { return; }
        let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        unsafe { let _ = TrackMouseEvent(&mut t); }
        self.tracking = true;
    }

    /// This window can't have glass: every surface goes solid (a tint without blur would just
    /// look see-through).
    fn glass_failed(&mut self, why: &str) {
        self.backdrop_failed = true;
        self.win_glass.hide(self.hwnd);
        crate::modules::log(&format!("Frosted glass: no blur for the {} ({why}); switching to solid surfaces", self.name));
        crate::glass::mark_broken();
        crate::modules::post(crate::app::WM_GLASS, 0);
    }

    /// DWM draws the host backdrop flat and grainy for a window whose frame isn't active, and a
    /// window that never takes the focus never gets the message for it: send it when it's shown.
    /// (main.rs answers every WM_NCACTIVATE of these windows with "active".)
    pub fn frame_active(&self) { unsafe { SendMessageW(self.hwnd, WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0))); } }

    pub fn focus_events(&mut self, focused: bool) { self.events.push(egui::Event::WindowFocused(focused)); self.request(); }

    /// Run one egui pass and present it.
    pub fn frame(&mut self, dev: &Device, icons: &HashMap<u64, ID3D11ShaderResourceView>, mut ui: impl FnMut(&mut egui::Ui)) {
        let (w, h) = self.client_px();
        self.scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0;
        if self.swap.is_none() {
            match Swap::new(dev, self.hwnd, w, h) { Ok(s) => self.swap = Some(s), Err(_) => { self.repaint_at = Some(Instant::now() + Duration::from_secs(1)); return; } }
        }
        let swap = self.swap.as_mut().unwrap();
        swap.resize(dev, w, h);
        let ppp = self.scale;
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(w as f32 / ppp, h as f32 / ppp))),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: true,
            max_texture_side: Some(self.max_tex),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        // the tap belongs to the events this pass sees (never reported twice, never early)
        self.last_tap = self.tap_pending.take();
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
        // opening motion: a transform on the root layer + root opacity (input follows the transform)
        // open / close motion: a transform on the root layer + root opacity (input follows it).
        // `e` = how far "in" the surface is: 0 hidden in the bar … 1 fully open.
        let full = motion::full();
        let (e, kind, animating) = match (self.open_anim, self.close_anim) {
            (_, Some((t0, kind))) => {
                let dur = if full { motion::CLOSE_S } else { motion::REDUCED_S };
                let t = (t0.elapsed().as_secs_f32() / dur).min(1.0);
                if t >= 1.0 { self.close_anim = None; self.closed = true; }
                (1.0 - motion::accelerate(t), kind, t < 1.0)
            }
            (Some((t0, kind)), None) => {
                let dur = if !full { motion::REDUCED_S } else if kind == OpenAnim::Scale { motion::MENU_S } else { motion::OPEN_S };
                let t = (t0.elapsed().as_secs_f32() / dur).min(1.0);
                if t >= 1.0 { self.open_anim = None; }
                (motion::decelerate(t), kind, t < 1.0)
            }
            (None, None) => (1.0, OpenAnim::Slide, false),
        };
        let alpha = e.clamp(0.0, 1.0);
        let xf = if !full || e >= 1.0 { egui::emath::TSTransform::IDENTITY } else {
            let screen = vec2(w as f32 / ppp, h as f32 / ppp);
            match kind {
                OpenAnim::Slide => {
                    // anchored at the bottom edge (the bar): rises 28 px and grows 0.98 → 1
                    let s = 0.98 + 0.02 * e;
                    let pivot = egui::pos2(screen.x / 2.0, screen.y);
                    egui::emath::TSTransform::new(pivot.to_vec2() * (1.0 - s) + vec2(0.0, (1.0 - e) * motion::SLIDE_PX), s)
                }
                OpenAnim::Scale => {
                    let s = 0.96 + 0.04 * e;
                    let c = screen / 2.0;
                    egui::emath::TSTransform::new(c * (1.0 - s), s)
                }
            }
        };
        self.ctx.set_transform_layer(egui::LayerId::background(), xf);
        let _ = crate::ui::take_glass_request();
        // The host backdrop only blurs for the foreground window; an inactive one gets DWM's flat,
        // grainy fallback (a 0.3.3 screenshot). Then this frame is the solid One UI card.
        let mut method = crate::glass::method().for_surface(self.takes_focus || self.live_blur);
        if method == Some(crate::glass::Method::HostBackdrop) && !self.live_blur && self.clip_to_card && self.allow_backdrop && unsafe { GetForegroundWindow() } != self.hwnd { method = None; }
        crate::glass::set_current(method);
        // "auto": rounded composition backdrop or a solid card, never the window-wide accent
        let accent_method = matches!(method, Some(crate::glass::Method::Accent | crate::glass::Method::BlurBehind));
        if !accent_method && !self.accent_cleared && self.allow_backdrop { self.win_glass.force_off(self.hwnd); self.accent_cleared = true; }
        if accent_method { self.accent_cleared = false; }
        let mut out = self.ctx.run_ui(raw, |u| { if alpha < 1.0 { u.multiply_opacity(alpha.max(0.02)); } ui(u) });
        // frosted glass: put the blur under the card this frame drew (unchanged = no work)
        let mut failed: Option<String> = None;
        let (logged, name) = (&mut self.glass_logged, self.name);
        match crate::ui::take_glass_request().filter(|_| crate::ui::glass_on() && self.allow_backdrop && !self.backdrop_failed) {
            Some(g) if method.is_none() || !g.blur => {
                // the solid card: no blur, but a window that has the host-backdrop attribute stays
                // cut to its card (DWM may draw a flat material behind it)
                if let Some(b) = &mut self.backdrop { b.hide(); }
                self.win_glass.accent_off(self.hwnd);
                let r = xf.mul_rect(g.rect);
                if self.backdrop.is_some() && self.clip_to_card { self.win_glass.clip(self.hwnd, [r.left() * ppp, r.top() * ppp, r.right() * ppp, r.bottom() * ppp], g.radius * xf.scaling * ppp); }
                else { self.win_glass.hide(self.hwnd); }
            }
            Some(g) if method != Some(crate::glass::Method::HostBackdrop) => {
                let method = method.unwrap_or(crate::glass::Method::Accent);
                if let Some(b) = &mut self.backdrop { b.hide(); }
                let r = xf.mul_rect(g.rect);
                // the tint lives in the accent (Accent) or in our egui fill (BlurBehind)
                let a = if method == crate::glass::Method::Accent { g.tint } else { 0.0 };
                let tint = (((a * 255.0).round() as u32) << 24) | 0x000B_0B0F;
                let ok = self.win_glass.show(self.hwnd, [r.left() * ppp, r.top() * ppp, r.right() * ppp, r.bottom() * ppp], g.radius * xf.scaling * ppp, method, tint);
                log_glass(logged, name, method, g.tint, ok);
                if !ok { failed = Some("the window accent was refused".into()); }
            }
            Some(g) => {
                self.win_glass.accent_off(self.hwnd);
                if self.backdrop.is_none() {
                    match crate::glass::Backdrop::new(self.hwnd) {
                        Ok(b) => { self.backdrop = Some(b); log_glass(logged, name, crate::glass::Method::HostBackdrop, g.tint, true); }
                        Err(e) => { log_glass(logged, name, crate::glass::Method::HostBackdrop, g.tint, false); failed = Some(e); }
                    }
                }
                if let Some(b) = &mut self.backdrop {
                    let r = xf.mul_rect(g.rect);
                    let px = [r.left() * ppp, r.top() * ppp, r.right() * ppp, r.bottom() * ppp];
                    b.show(px, g.radius * xf.scaling * ppp, g.opacity);
                    // one rounded shape: the window ends exactly where the painted card does
                    if self.clip_to_card { self.win_glass.clip(self.hwnd, px, g.radius * xf.scaling * ppp); } else { self.win_glass.hide(self.hwnd); }
                }
            }
            None => {
                if let Some(b) = &mut self.backdrop { b.hide(); }
                self.win_glass.hide(self.hwnd);
            }
        }
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c { set_clipboard_text(t); }
        }
        self.wheel = 0.0;
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        if let Some(rtv) = swap.rtv().cloned() {
            self.painter.paint(&dev.ctx, &rtv, swap.size, out.pixels_per_point, &prims, &out.textures_delta, icons);
            swap.present();
        }
        out.textures_delta.clear();
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        if let Some(why) = failed { self.glass_failed(&why); }
        self.repaint_at = if animating { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
    }
}

/// One taskbar.log line per surface, the first time it gets glass.
fn log_glass(logged: &mut bool, name: &str, m: crate::glass::Method, tint: f32, ok: bool) {
    if *logged { return; }
    *logged = true;
    crate::modules::log(&format!("glass: {name} method={} tint={:.2} ok={ok}", m.name(), tint));
}

pub fn clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(None).ok()?;
        let r = (|| {
            let h = GetClipboardData(13).ok()?; // CF_UNICODETEXT
            let p = GlobalLock(windows::Win32::Foundation::HGLOBAL(h.0)) as *const u16;
            if p.is_null() { return None; }
            let mut n = 0;
            while *p.add(n) != 0 { n += 1; }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(h.0));
            Some(s.replace("\r\n", " ").replace('\n', " "))
        })();
        let _ = CloseClipboard();
        r
    }
}

fn set_clipboard_text(t: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let w: Vec<u16> = t.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(None).is_err() { return; }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(h.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

#[cfg(test)]
mod tests {
    use super::utf16_char;

    #[test]
    fn typed_characters_outside_the_basic_plane_arrive_whole() {
        let mut high = None;
        let typed: String = "a😀@".encode_utf16().filter_map(|u| utf16_char(&mut high, u)).collect();
        assert_eq!(typed, "a😀@");
        // halves without their other half are dropped, what follows is not
        assert_eq!([0xD83D, 'x' as u16, 0xDE00, 'y' as u16].into_iter().filter_map(|u| utf16_char(&mut high, u)).collect::<String>(), "xy");
    }
}
