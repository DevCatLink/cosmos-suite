//! Our own Alt+Tab in place of Windows' (the keys: keys.rs and keys_logic.rs; the picture:
//! ui/switcher.rs). The window it draws in never takes the keyboard, so the app in front stays in
//! front, and a full-screen game stays full screen, until another window is really chosen.
//!
//! A quick Alt+Tab switches to the last window without showing anything. A program running as
//! administrator doesn't let our keyboard hook see its keys: Windows' own switcher opens there.
//!
//! The same card offers the other windows after one was snapped to half of the screen (snap.rs), in
//! the middle of the free half. A click there puts one into it; anything else closes the card.

use super::*;
use crate::keys_logic::SwitchAct;
use ui::switcher::{Act, Layout, View};

/// Alt has to be held this long before the switcher appears.
const SHOW_MS: u128 = 110;
/// How often we look whether Alt is still held (its release can get lost, e.g. at the lock screen).
const POLL_MS: u32 = 40;
/// No preview as small as this is worth showing (a window minimized before we started).
const TOO_SMALL: i32 = 170;

pub struct Switcher {
    surf: Surface,
    /// Alt is held and a window is being chosen.
    open: Option<Instant>,
    shown: bool,
    views: Vec<View>,
    /// Previews, one for each view; 0 = none.
    thumbs: Vec<isize>,
    sizes: Vec<(f32, f32)>,
    layout: Option<Layout>,
    sel: usize,
    /// Open to fill this half of the screen, not for Alt+Tab.
    offer: Option<crate::snap::Offer>,
    /// How visible it is: from, to, since.
    fade: (f32, f32, Instant),
}

impl Switcher {
    pub fn new(surf: Surface) -> Switcher { Switcher { surf, open: None, shown: false, views: Vec::new(), thumbs: Vec::new(), sizes: Vec::new(), layout: None, sel: 0, offer: None, fade: (0.0, 0.0, Instant::now()) } }
    pub fn hwnd(&self) -> HWND { self.surf.hwnd }
    pub fn surface(&mut self) -> &mut Surface { &mut self.surf }
    pub fn repaint_at(&self) -> Option<Instant> { self.surf.repaint_at.filter(|_| self.shown) }

    pub fn offering(&self) -> bool { self.offer.is_some() }

    fn alpha(&self) -> f32 {
        let (a, b, t0) = self.fade;
        a + (b - a) * crate::surface::motion::decelerate((t0.elapsed().as_secs_f32() / 0.14).min(1.0))
    }

    fn fade_to(&mut self, to: f32) { self.fade = (self.alpha(), to, Instant::now()); self.surf.request(); }

    fn drop_thumbs(&mut self) { for t in self.thumbs.drain(..) { if t != 0 { unsafe { let _ = DwmUnregisterThumbnail(t); } } } }
}

impl App {
    /// A key of the switcher (from the keyboard hook).
    pub(super) fn switch_key(&mut self, a: SwitchAct) {
        self.offer_end();
        if self.switcher.open.is_none() {
            if !matches!(a, SwitchAct::Next | SwitchAct::Previous) { return; }
            return self.switch_open(a == SwitchAct::Previous);
        }
        let n = self.switcher.views.len();
        let step = |by: usize| if n == 0 { 0 } else { (self.switcher.sel + by) % n };
        match a {
            SwitchAct::Next | SwitchAct::Right => self.switcher.sel = step(1),
            SwitchAct::Previous | SwitchAct::Left => self.switcher.sel = step(n.max(1) - 1),
            SwitchAct::Up | SwitchAct::Down => if let Some(l) = self.switcher.layout.as_ref().filter(|_| self.switcher.shown) {
                self.switcher.sel = l.row_step(self.switcher.sel, if a == SwitchAct::Up { -1 } else { 1 });
            },
            SwitchAct::Close => self.switch_close_window(self.switcher.sel),
            SwitchAct::Commit => return self.switch_end(true),
            SwitchAct::Cancel => return self.switch_end(false),
        }
        self.switcher.surf.request();
    }

    fn switch_open(&mut self, last: bool) {
        self.switch_hidden(); // (one that is still fading out)
        self.switch_read();
        let front = self.switcher.views.first().is_some_and(|v| v.hwnd == self.tasks.active);
        let n = self.switcher.views.len();
        // the first one is the window in front, unless that is the desktop
        self.switcher.sel = if n == 0 { 0 } else if last { n - 1 } else { (front as usize).min(n - 1) };
        self.switcher.open = Some(Instant::now());
        set_timer(self.bar.hwnd, T_SWITCH, POLL_MS);
    }

    /// A window went into one half of the screen: offer the others for the free half.
    pub(super) fn offer_open(&mut self) {
        let Some(o) = crate::snap::offered() else { return };
        if self.switcher.open.is_some() || self.locked { return; }
        self.switch_hidden();
        self.switch_read();
        let own = self.settings.as_ref().map(|s| s.hwnd.0 as isize);
        // (a minimized one counts by its style, too)
        self.switcher.views.retain(|v| v.hwnd != o.beside && Some(v.hwnd) != own && crate::snap::fits(HWND(v.hwnd as _)));
        if self.switcher.views.is_empty() { return; }
        crate::modules::log(&format!("snap: {} windows for the other half", self.switcher.views.len()));
        self.switcher.offer = Some(o);
        self.switcher.open = Some(Instant::now());
        crate::keys::OFFERING.store(true, std::sync::atomic::Ordering::Relaxed);
        set_timer(self.bar.hwnd, T_SWITCH, POLL_MS);
        self.switch_show();
        self.watch_outside();
    }

    pub(super) fn offer_end(&mut self) { if self.switcher.offering() { self.switch_end(false); } }

    /// The open windows, the one used last first.
    fn switch_read(&mut self) {
        self.tasks.update_active();
        let settings = self.settings.as_ref().map(|s| s.hwnd.0 as isize);
        let mut v: Vec<View> = self.tasks.groups.iter().flat_map(|g| {
            let icon = self.icons.peek(&g.key);
            g.windows.iter().map(move |w| View { hwnd: w.hwnd, title: if w.title.is_empty() { g.name.clone() } else { w.title.clone() }, icon, live: false })
        }).collect();
        if let Some(h) = settings { v.push(View { hwnd: h, title: "Cosmos Taskbar settings".into(), icon: None, live: false }); }
        v.retain(|w| unsafe { IsWindow(Some(HWND(w.hwnd as _))) }.as_bool());
        self.tasks.sort_by_use(&mut v, |w| w.hwnd);
        self.switcher.views = v;
    }

    pub(super) fn switch_timer(&mut self) {
        let Some(t0) = self.switcher.open else { return kill_timer(self.bar.hwnd, T_SWITCH) };
        if let Some(o) = self.switcher.offer {
            // it goes when the snapped window does, or another one comes to the front
            let h = HWND(o.beside as _);
            if unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) } != h || unsafe { IsIconic(h).as_bool() || IsZoomed(h).as_bool() } { self.switch_end(false); }
            return;
        }
        if !crate::keys::alt_held() { return self.switch_end(true); }
        if !self.switcher.shown && t0.elapsed().as_millis() >= SHOW_MS && !self.switcher.views.is_empty() { self.switch_show(); }
    }

    fn switch_show(&mut self) {
        self.hide_peek();
        self.close_popups(false);
        self.switcher.shown = true;
        self.switcher.fade = (0.0, 1.0, Instant::now());
        self.switch_previews();
        self.switch_place();
    }

    fn switch_previews(&mut self) {
        let s = &mut self.switcher;
        s.drop_thumbs();
        s.sizes.clear();
        for v in &mut s.views {
            let t = if crate::modules::safe() { 0 } else { unsafe { DwmRegisterThumbnail(s.surf.hwnd, HWND(v.hwnd as _)) }.unwrap_or(0) };
            let z = if t == 0 { Default::default() } else { unsafe { DwmQueryThumbnailSourceSize(t) }.unwrap_or_default() };
            v.live = z.cx >= TOO_SMALL && z.cy >= TOO_SMALL / 2;
            s.thumbs.push(t);
            s.sizes.push(if v.live { (z.cx as f32, z.cy as f32) } else { (16.0, 10.0) });
        }
    }

    /// Lay the previews out and put the window in the middle of the screen in use.
    fn switch_place(&mut self) {
        let mut at = windows::Win32::Foundation::POINT::default();
        let f = unsafe { GetForegroundWindow() };
        let mut r = RECT::default();
        if !f.is_invalid() && !shell::is_desktop_window(f) && unsafe { GetWindowRect(f, &mut r) }.is_ok() && !unsafe { IsIconic(f) }.as_bool() { at = windows::Win32::Foundation::POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }; }
        else { unsafe { let _ = GetCursorPos(&mut at); } }
        let mon = match self.switcher.offer { Some(o) => RECT { left: o.area.l, top: o.area.t, right: o.area.r, bottom: o.area.b }, None => monitor_at(at) };
        let h = self.switcher.surf.hwnd;
        // on that screen first, so the scale is that screen's
        unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon.left, mon.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE); }
        let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) }.max(96) as f32 / 96.0;
        let (mw, mh) = ((mon.right - mon.left) as f32, (mon.bottom - mon.top) as f32);
        let shapes: Vec<f32> = self.switcher.sizes.iter().map(|z| z.0 / z.1.max(1.0)).collect();
        let l = ui::switcher::layout(&shapes, egui::vec2(mw * 0.9, mh * 0.84) / scale);
        // what doesn't fit isn't offered either
        let s = &mut self.switcher;
        for t in s.thumbs.drain(l.items.len()..) { if t != 0 { unsafe { let _ = DwmUnregisterThumbnail(t); } } }
        s.views.truncate(l.items.len());
        s.sizes.truncate(l.items.len());
        s.sel = s.sel.min(s.views.len().saturating_sub(1));
        for ((t, it), (v, (sw, sh))) in s.thumbs.iter().zip(&l.items).zip(s.views.iter().zip(&s.sizes)) {
            if *t == 0 { continue; }
            let p = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: rect_px(it.hole, scale), rcSource: crop((*sw, *sh), it.hole.width() / it.hole.height()),
                opacity: 0, fVisible: v.live.into(), fSourceClientAreaOnly: false.into(),
            };
            unsafe { let _ = DwmUpdateThumbnailProperties(*t, &p); }
        }
        let (w, hh) = ((l.size.x * scale).round() as i32, (l.size.y * scale).round() as i32);
        let (x, y) = (mon.left + (mon.right - mon.left - w) / 2, mon.top + (mon.bottom - mon.top - hh) / 2);
        s.layout = Some(l);
        unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, hh, SWP_SHOWWINDOW | SWP_NOACTIVATE); }
        s.surf.request();
    }

    fn switch_end(&mut self, go: bool) {
        if self.switcher.open.take().is_none() { return; }
        kill_timer(self.bar.hwnd, T_SWITCH);
        crate::keys::switch_closed();
        let to = self.switcher.views.get(self.switcher.sel).map(|v| v.hwnd).filter(|_| go);
        let offer = self.switcher.offer.take();
        if offer.is_some() {
            crate::keys::OFFERING.store(false, std::sync::atomic::Ordering::Relaxed);
            self.watch_outside();
        }
        if self.switcher.shown { self.switcher.fade_to(0.0); }
        if let (Some(h), Some(o)) = (to, offer) {
            // (no flight: it would go to the window's old place)
            self.bring_back(HWND(h as _));
            return crate::snap::take(h, o);
        }
        if let Some(h) = to && unsafe { GetForegroundWindow() }.0 as isize != h { self.activate_window(HWND(h as _)); }
    }

    fn switch_close_window(&mut self, i: usize) {
        // (it stays in the list until it is really gone: it may ask whether to save)
        if let Some(v) = self.switcher.views.get(i) { shell::close(HWND(v.hwnd as _)); }
    }

    /// The list of windows changed while choosing: keep the selection on the same window.
    pub(super) fn switch_changed(&mut self) {
        if self.switcher.open.is_none() { return; }
        let had = self.switcher.views.len();
        let gone = |v: &View| !unsafe { IsWindow(Some(HWND(v.hwnd as _))) }.as_bool();
        let before = self.switcher.views.iter().take(self.switcher.sel).filter(|v| gone(v)).count();
        self.switcher.views.retain(|v| !gone(v));
        if self.switcher.views.len() == had { return; }
        self.switcher.sel = (self.switcher.sel - before).min(self.switcher.views.len().saturating_sub(1));
        if self.switcher.views.is_empty() { return self.switch_end(false); }
        if self.switcher.shown { self.switch_previews(); self.switch_place(); }
    }

    fn switch_hidden(&mut self) {
        self.switcher.drop_thumbs();
        if std::mem::take(&mut self.switcher.shown) { unsafe { let _ = ShowWindow(self.switcher.surf.hwnd, SW_HIDE); } }
        self.switcher.layout = None;
    }

    pub(super) fn draw_switcher(&mut self) {
        let mut acts = Vec::new();
        let s = &mut self.switcher;
        let alpha = s.alpha();
        let moving = s.fade.2.elapsed().as_secs_f32() < 0.16;
        for (t, v) in s.thumbs.iter().zip(&s.views) {
            if !v.live { continue; }
            let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_OPACITY, opacity: (alpha * 255.0) as u8, ..Default::default() };
            unsafe { let _ = DwmUpdateThumbnailProperties(*t, &p); }
        }
        let Some(l) = &s.layout else { return };
        let (views, sel) = (&s.views, s.offer.is_none().then_some(s.sel));
        s.surf.frame(&self.dev, &self.icons.textures, |ui| { ui.multiply_opacity(alpha.max(0.02)); ui::switcher::draw(ui, l, views, sel, &mut acts); });
        if moving { s.surf.request(); }
        else if s.open.is_none() { return self.switch_hidden(); }
        if self.switcher.open.is_none() { return; }
        for a in acts {
            match a {
                Act::Pick(i) => { self.switcher.sel = i; return self.switch_end(true); }
                Act::Close(i) => self.switch_close_window(i),
            }
        }
    }
}

/// The part of a window that fills a preview of shape `a` (width / height) exactly, from its top.
pub(super) fn crop((w, h): (f32, f32), a: f32) -> RECT {
    if w / h > a { let c = h * a; RECT { left: ((w - c) / 2.0) as i32, top: 0, right: ((w + c) / 2.0) as i32, bottom: h as i32 } }
    else { RECT { left: 0, top: 0, right: w as i32, bottom: (w / a) as i32 } }
}
