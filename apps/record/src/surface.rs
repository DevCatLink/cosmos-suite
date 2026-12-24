//! One of our windows drawn with egui: its swap chain, egui context and the Win32 → egui input
//! translation (mouse, touch, pen, keyboard, text). A surface redraws only when asked (input, a
//! model change, or an animation that egui is running), so an idle window costs nothing.
//!
//! The overlay's surface outlives its window: the egui context (fonts, glyph atlas) and the painter
//! (shaders) stay warm, only the window and its swap chain are created per capture.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Pos2, pos2, vec2};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// winuser.h (the windows crate files it under UI::Controls, which this module does not need).
const WM_MOUSELEAVE: u32 = 0x02A3;

use galaxy_gfx::{Device, Swap, painter::Painter};

pub struct Surface {
    pub hwnd: HWND,
    swap: Option<Swap>,
    pub painter: Painter,
    pub ctx: egui::Context,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    /// The ones egui knows about.
    told: egui::Modifiers,
    /// When the next frame is due (None = idle).
    pub repaint_at: Option<Instant>,
    pub scale: f32,
    /// A window without see-through parts (`Swap::opaque`).
    pub opaque: bool,
    start: Instant,
    tracking: bool,
    /// The pen's barrel button was held when the current contact started.
    pub barrel: bool,
    /// The last pointer down came from a finger or a pen (bigger hit targets, no hover).
    pub touch: bool,
    high_surrogate: Option<u16>,
    /// Frosted glass: the blur under this window's cards (created on the first frame that asks).
    backdrop: Option<crate::glass::Backdrop>,
    backdrop_failed: bool,
}

fn lo(l: LPARAM) -> f32 { (l.0 & 0xffff) as i16 as f32 }
fn hi(l: LPARAM) -> f32 { ((l.0 >> 16) & 0xffff) as i16 as f32 }

impl Surface {
    pub fn new(dev: &Device, hwnd: HWND) -> Result<Self, String> {
        let ctx = egui::Context::default();
        crate::ui::apply_theme(&ctx);
        Ok(Surface {
            hwnd, swap: None, painter: Painter::see_through(&dev.device)?, ctx, events: Vec::new(), modifiers: Default::default(), told: Default::default(),
            repaint_at: Some(Instant::now()), scale: 1.0, opaque: false, start: Instant::now(), tracking: false, barrel: false, touch: false,
            high_surrogate: None, backdrop: None, backdrop_failed: false,
        })
    }

    /// Point this surface at a (new) window; the old swap chain is dropped.
    pub fn attach(&mut self, hwnd: HWND) {
        self.swap = None;
        self.backdrop = None;
        self.backdrop_failed = false;
        self.hwnd = hwnd;
        self.events.clear();
        self.tracking = false;
        self.scale = if hwnd.is_invalid() { 1.0 } else { unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0 };
        self.request();
    }

    /// Start again on a new device, for the same window.
    pub fn renew(&mut self, dev: &Device) -> Result<(), String> {
        let mut new = Surface::new(dev, self.hwnd)?;
        (new.opaque, new.scale, new.painter.clear) = (self.opaque, self.scale, self.painter.clear);
        // a window takes only one swap chain at a time
        self.swap = None;
        self.backdrop = None;
        *self = new;
        Ok(())
    }

    pub fn request(&mut self) { self.repaint_at = Some(Instant::now()); }

    pub fn due(&self) -> bool { !self.hwnd.is_invalid() && self.repaint_at.is_some_and(|t| t <= Instant::now()) }

    pub fn client_px(&self) -> (u32, u32) {
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut r); }
        ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
    }

    /// Ctrl+Z and Ctrl+Y waiting for the next frame.
    pub fn peek_ctrl(&self) -> (bool, bool) {
        let has = |k: egui::Key| self.events.iter().any(|e| matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. } if *key == k && modifiers.ctrl));
        (has(egui::Key::Z), has(egui::Key::Y))
    }

    fn mods() -> egui::Modifiers {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        egui::Modifiers { alt: down(VK_MENU), ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), mac_cmd: false, command: down(VK_CONTROL) }
    }

    fn push_button(&mut self, pos: Pos2, pressed: bool) {
        self.modifiers = Self::mods();
        self.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: self.modifiers });
    }

    /// Translate a window message into egui input. Returns true when it was consumed as input
    /// (the window procedure then returns 0, so touch and pen are not turned into mouse messages).
    pub fn on_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let s = self.scale;
        match msg {
            WM_MOUSEMOVE => {
                let p = pos2(lo(l) / s, hi(l) / s);
                self.events.push(egui::Event::PointerMoved(p));
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe { let _ = TrackMouseEvent(&mut t); }
                    self.tracking = true;
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.events.push(egui::Event::PointerGone);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
                let pressed = msg != WM_LBUTTONUP;
                self.touch = false;
                self.barrel = false;
                self.push_button(pos2(lo(l) / s, hi(l) / s), pressed);
                // keep receiving the release (and drags) when the pointer leaves the window
                unsafe { if pressed { SetCapture(self.hwnd); } else { let _ = ReleaseCapture(); } }
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => {
                self.modifiers = Self::mods();
                self.events.push(egui::Event::PointerButton { pos: pos2(lo(l) / s, hi(l) / s), button: egui::PointerButton::Secondary, pressed: msg == WM_RBUTTONDOWN, modifiers: self.modifiers });
            }
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => return self.on_pointer(msg, w, l),
            WM_MOUSEWHEEL => {
                let notches = ((w.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                self.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, notches), phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown, modifiers: Self::mods(),
                });
            }
            WM_KEYDOWN | WM_KEYUP => {
                let pressed = msg == WM_KEYDOWN;
                self.modifiers = Self::mods();
                let vk = VIRTUAL_KEY(w.0 as u16);
                if pressed && self.modifiers.ctrl {
                    match vk.0 {
                        0x43 => { self.events.push(egui::Event::Copy); self.request(); return true; }
                        0x58 => { self.events.push(egui::Event::Cut); self.request(); return true; }
                        0x56 => {
                            if let Some(t) = crate::clip::get_text(self.hwnd) { self.events.push(egui::Event::Paste(t)); }
                            self.request();
                            return true;
                        }
                        _ => {}
                    }
                }
                let Some(key) = map_key(vk) else { return true };
                self.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: self.modifiers });
            }
            WM_CHAR => {
                let c = w.0 as u16;
                if (0xD800..0xDC00).contains(&c) { self.high_surrogate = Some(c); return true; }
                let text = match self.high_surrogate.take() {
                    Some(h) if (0xDC00..0xE000).contains(&c) => String::from_utf16_lossy(&[h, c]),
                    _ => String::from_utf16_lossy(&[c]),
                };
                // control characters (Backspace, Enter, Ctrl+letter) arrive as keys instead
                if text.chars().all(|ch| !ch.is_control()) { self.events.push(egui::Event::Text(text)); }
            }
            _ => return false,
        }
        self.request();
        true
    }

    /// Finger and pen contacts (WM_POINTER*). Only the primary contact draws; a second finger is
    /// ignored so a palm or a two-finger touch does not scribble.
    fn on_pointer(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let id = (w.0 & 0xffff) as u32;
        let flags = ((w.0 >> 16) & 0xffff) as u32;
        let mut kind = POINTER_INPUT_TYPE::default();
        unsafe { if GetPointerType(id, &mut kind).is_err() { return false; } }
        if kind == PT_MOUSE { return false; }
        const PRIMARY: u32 = 0x2000; // POINTER_FLAG_PRIMARY >> 16
        const INCONTACT: u32 = 0x0004; // POINTER_FLAG_INCONTACT >> 16
        if flags & PRIMARY == 0 { return true; }
        let mut pt = POINT { x: lo(l) as i32, y: hi(l) as i32 };
        unsafe { let _ = ScreenToClient(self.hwnd, &mut pt); }
        let p = pos2(pt.x as f32 / self.scale, pt.y as f32 / self.scale);
        self.touch = true;
        match msg {
            WM_POINTERDOWN => {
                self.barrel = false;
                if kind == PT_PEN {
                    let mut info = POINTER_PEN_INFO::default();
                    unsafe { if GetPointerPenInfo(id, &mut info).is_ok() { self.barrel = info.penFlags & PEN_FLAG_BARREL != 0; } }
                }
                self.events.push(egui::Event::PointerMoved(p));
                self.push_button(p, true);
            }
            WM_POINTERUPDATE => {
                // a hovering pen moves the pointer too, a hovering finger does not exist
                if flags & INCONTACT != 0 || kind == PT_PEN { self.events.push(egui::Event::PointerMoved(p)); }
            }
            _ => {
                self.push_button(p, false);
                if kind == PT_TOUCH { self.events.push(egui::Event::PointerGone); }
            }
        }
        self.request();
        true
    }

    /// Run one egui pass and present it. Returns egui's platform output (clipboard copies, cursor).
    pub fn frame(&mut self, dev: &Device, user: &HashMap<u64, ID3D11ShaderResourceView>, ui: impl FnMut(&mut egui::Ui)) -> egui::PlatformOutput {
        if self.hwnd.is_invalid() { self.repaint_at = None; return Default::default(); }
        let (w, h) = self.client_px();
        self.scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0;
        if self.swap.is_none() {
            match if self.opaque { Swap::opaque(dev, self.hwnd, w, h) } else { Swap::new(dev, self.hwnd, w, h) } { Ok(s) => self.swap = Some(s), Err(_) => { self.repaint_at = None; return Default::default(); } }
        }
        if let Some(swap) = self.swap.as_mut() { swap.resize(dev, w, h); }
        let ppp = self.scale;
        // egui only knows about Shift, Ctrl and Alt what it is told
        let mods = Self::mods();
        if mods != self.told { self.told = mods; self.events.insert(0, egui::Event::ModifiersChanged(mods)); }
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(w as f32 / ppp, h as f32 / ppp))),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: true,
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
        let _ = crate::ui::take_glass_requests();
        let mut out = self.ctx.run_ui(raw, ui);
        self.apply_glass(ppp);
        let Some(swap) = self.swap.as_mut() else { self.painter.skip(&dev.ctx, &mut out.textures_delta); return out.platform_output };
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let rtv = swap.rtv(dev);
        self.painter.paint_shared(&dev.ctx, rtv.as_ref(), swap.size, out.pixels_per_point, &prims, &mut out.textures_delta, user);
        if rtv.is_some() { swap.present(true); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.repaint_at = if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        out.platform_output
    }
}

impl Surface {
    /// Put DWM's blur under the frosted cards this frame drew (unchanged = no work).
    fn apply_glass(&mut self, ppp: f32) {
        let want = crate::ui::take_glass_requests();
        if want.is_empty() || !crate::ui::glass_on() || self.backdrop_failed {
            if let Some(b) = &mut self.backdrop { b.hide(); }
            return;
        }
        if self.backdrop.is_none() {
            match crate::glass::Backdrop::new(self.hwnd) {
                Ok(b) => self.backdrop = Some(b),
                Err(_) => {
                    // a tint without blur would look see-through: solid cards everywhere from now on
                    self.backdrop_failed = true;
                    crate::glass::mark_broken();
                    crate::ui::set_glass(false);
                    crate::ui::apply_visuals(&self.ctx);
                    self.request();
                    return;
                }
            }
        }
        let mut cards = [([0f32; 4], 0f32, 0f32); crate::glass::MAX_CARDS];
        let n = want.len().min(crate::glass::MAX_CARDS);
        for (c, (r, radius, o)) in cards.iter_mut().zip(&want) { *c = ([r.left() * ppp, r.top() * ppp, r.right() * ppp, r.bottom() * ppp], radius * ppp, *o); }
        if let Some(b) = &mut self.backdrop
            && b.show(&cards[..n]).is_err() { self.backdrop_failed = true; b.hide(); }
    }
}

fn map_key(vk: VIRTUAL_KEY) -> Option<egui::Key> {
    use egui::Key;
    Some(match vk {
        VK_ESCAPE => Key::Escape,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_LEFT => Key::ArrowLeft,
        VK_RIGHT => Key::ArrowRight,
        VK_UP => Key::ArrowUp,
        VK_DOWN => Key::ArrowDown,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_SPACE => Key::Space,
        VIRTUAL_KEY(0x41) => Key::A,
        VIRTUAL_KEY(0x5A) => Key::Z,
        VIRTUAL_KEY(0x59) => Key::Y,
        VK_F11 => Key::F11,
        VK_F2 => Key::F2,
        VIRTUAL_KEY(v @ 0x31..=0x39) => [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9][v as usize - 0x31],
        _ => return None,
    })
}
