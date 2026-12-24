//! One of our windows drawn with egui: its swap chain, egui context and the Win32 → egui input
//! translation (mouse, touch-as-mouse, keyboard, text and the clipboard). A surface redraws only
//! when asked (input, a data change, or an animation egui is running), so an idle desktop costs
//! nothing.

use std::time::{Duration, Instant};

use egui::{Pos2, pos2, vec2};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;

use galaxy_gfx::{Device, Swap, painter::Painter};
use crate::textures::Textures;

pub struct Surface {
    pub hwnd: HWND,
    swap: Option<Swap>,
    painter: Painter,
    pub ctx: egui::Context,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    /// Pointer position in points while it is over this window.
    pub pointer: Option<Pos2>,
    /// When the next frame is due (None = idle).
    pub repaint_at: Option<Instant>,
    pub scale: f32,
    start: Instant,
    tracking: bool,
    /// The left button went down here and its release hasn't come yet.
    down: bool,
    focused: bool,
    /// First half of a character outside the BMP (emoji arrive as two WM_CHARs).
    high_surrogate: Option<u16>,
    /// egui wants keyboard input (a text field has focus).
    pub wants_keyboard: bool,
}

fn lo(l: LPARAM) -> f32 { (l.0 & 0xffff) as i16 as f32 }
fn hi(l: LPARAM) -> f32 { ((l.0 >> 16) & 0xffff) as i16 as f32 }

fn key_of(vk: VIRTUAL_KEY) -> Option<egui::Key> {
    use egui::Key as K;
    Some(match vk {
        VK_ESCAPE => K::Escape, VK_RETURN => K::Enter, VK_TAB => K::Tab, VK_BACK => K::Backspace, VK_DELETE => K::Delete,
        VK_INSERT => K::Insert, VK_HOME => K::Home, VK_END => K::End, VK_PRIOR => K::PageUp, VK_NEXT => K::PageDown,
        VK_LEFT => K::ArrowLeft, VK_RIGHT => K::ArrowRight, VK_UP => K::ArrowUp, VK_DOWN => K::ArrowDown, VK_SPACE => K::Space,
        VK_F2 => K::F2, VK_F5 => K::F5, VK_F10 => K::F10,
        v if (0x41..=0x5A).contains(&v.0) => K::from_name(&((v.0 as u8) as char).to_string())?,
        v if (0x30..=0x39).contains(&v.0) => K::from_name(&((v.0 as u8) as char).to_string())?,
        _ => return None,
    })
}

impl Surface {
    pub fn new(dev: &Device, hwnd: HWND) -> Result<Self, String> {
        let ctx = egui::Context::default();
        crate::theme::apply_theme(&ctx);
        let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
        Ok(Surface {
            hwnd, swap: None, painter: Painter::see_through(&dev.device)?, ctx, events: Vec::new(), modifiers: Default::default(),
            pointer: None, repaint_at: Some(Instant::now()), scale, start: Instant::now(), tracking: false, down: false, focused: false,
            high_surrogate: None, wants_keyboard: false,
        })
    }

    pub fn request(&mut self) { self.repaint_at = Some(Instant::now()); }
    pub fn request_at(&mut self, t: Instant) { if self.repaint_at.is_none_or(|r| r > t) { self.repaint_at = Some(t); } }
    pub fn due(&self) -> bool { self.repaint_at.is_some_and(|t| t <= Instant::now()) }

    /// Read the display's scale again (before a layout is made for it).
    pub fn update_scale(&mut self) { self.scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0; }

    pub fn client_px(&self) -> (u32, u32) {
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut r); }
        ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
    }

    fn mods() -> egui::Modifiers {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        egui::Modifiers { alt: down(VK_MENU), ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), mac_cmd: false, command: down(VK_CONTROL) }
    }

    /// Tell egui about Ctrl, Shift and Alt: it takes them from this event only, not from the keys.
    fn sync_mods(&mut self) {
        let m = Self::mods();
        if m != self.modifiers { self.modifiers = m; self.events.push(egui::Event::ModifiersChanged(m)); }
    }

    fn pos(&self, l: LPARAM) -> Pos2 { pos2(lo(l) / self.scale, hi(l) / self.scale) }

    /// Translate a window message into egui input. Returns true when it was an input message.
    pub fn on_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let button = |b: egui::PointerButton, pressed: bool, this: &mut Self| {
            let pos = this.pos(l);
            this.sync_mods();
            if b == egui::PointerButton::Primary { this.down = pressed; }
            this.events.push(egui::Event::PointerButton { pos, button: b, pressed, modifiers: this.modifiers });
            // keep receiving the release (and drags) when the pointer leaves the window
            unsafe { if pressed { SetCapture(this.hwnd); } else { let _ = ReleaseCapture(); } }
        };
        match msg {
            WM_MOUSEMOVE => {
                let p = self.pos(l);
                self.pointer = Some(p);
                self.sync_mods();
                // released where we couldn't see it (a UAC prompt, the lock screen): nothing sticks to the pointer
                if self.down && w.0 & 1 /* MK_LBUTTON */ == 0 {
                    self.down = false;
                    self.events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Self::mods() });
                }
                self.events.push(egui::Event::PointerMoved(p));
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe { let _ = TrackMouseEvent(&mut t); }
                    self.tracking = true;
                }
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
                self.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, notches), phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown, modifiers: Self::mods(),
                });
            }
            WM_SETFOCUS => { self.focused = true; self.events.push(egui::Event::WindowFocused(true)); }
            // (egui forgets the modifier keys here, too)
            WM_KILLFOCUS => { self.focused = false; self.modifiers = Default::default(); self.events.push(egui::Event::WindowFocused(false)); }
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                let pressed = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
                self.sync_mods();
                let vk = VIRTUAL_KEY(w.0 as u16);
                if pressed && self.modifiers.ctrl && !self.modifiers.alt {
                    match vk.0 {
                        0x43 => self.events.push(egui::Event::Copy),
                        0x58 => self.events.push(egui::Event::Cut),
                        0x56 => if let Some(t) = crate::util::clipboard_text() { self.events.push(egui::Event::Paste(t)) },
                        _ => {}
                    }
                }
                let Some(key) = key_of(vk) else { return true };
                let repeat = pressed && (l.0 >> 30) & 1 == 1;
                self.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers: self.modifiers });
            }
            WM_CHAR => {
                let u = w.0 as u16;
                if (0xD800..0xDC00).contains(&u) { self.high_surrogate = Some(u); return true; }
                let units: Vec<u16> = self.high_surrogate.take().into_iter().chain(Some(u)).collect();
                // control characters arrive as keys; Ctrl+letter produces them too
                if let Some(ch) = char::decode_utf16(units).find_map(Result::ok).filter(|ch| !ch.is_control())
                    && !(self.modifiers.ctrl && !self.modifiers.alt) { self.events.push(egui::Event::Text(ch.to_string())); }
            }
            _ => return false,
        }
        self.request();
        true
    }

    /// Run one egui pass and present it. Returns the frame's CPU time in ms.
    pub fn frame(&mut self, dev: &Device, tex: &Textures, ui: impl FnMut(&mut egui::Ui)) -> f32 {
        let t0 = Instant::now();
        let (w, h) = self.client_px();
        self.update_scale();
        if self.swap.is_none() {
            match Swap::new(dev, self.hwnd, w, h) { Ok(s) => self.swap = Some(s), Err(_) => { self.repaint_at = Some(Instant::now() + Duration::from_secs(2)); return 0.0; } }
        }
        let swap = self.swap.as_mut().unwrap();
        swap.resize(dev, w, h);
        let ppp = self.scale;
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(w as f32 / ppp, h as f32 / ppp))),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: self.focused,
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
        let mut out = self.ctx.run_ui(raw, ui);
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c { crate::util::set_clipboard_text(t); }
        }
        self.wants_keyboard = self.ctx.egui_wants_keyboard_input();
        let prims = self.ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        let rtv = swap.rtv(dev);
        self.painter.paint_shared(&dev.ctx, rtv.as_ref(), swap.size, out.pixels_per_point, &prims, &mut out.textures_delta, &tex.srv);
        // no waiting for the screen here: the main loop paces animation frames with DwmFlush, so several
        // windows can animate at once
        if rtv.is_some() { swap.present(false); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.repaint_at = if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        t0.elapsed().as_secs_f32() * 1000.0
    }

    /// The button-up of a press was eaten by a modal loop (OLE drag): tell egui it ended.
    pub fn release_pointer(&mut self) {
        self.down = false;
        let pos = self.pointer.unwrap_or_default();
        self.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: self.modifiers });
        self.events.push(egui::Event::PointerGone);
        self.pointer = None;
        self.request();
    }

    /// Drop the swap chain (a hidden or covered window gives its video memory back).
    pub fn release(&mut self) { self.swap = None; }
}
