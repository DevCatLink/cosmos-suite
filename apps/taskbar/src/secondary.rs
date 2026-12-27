//! Simple bars on the other monitors (a desktop PC with two 1440p screens; Cosmos Display's
//! tablet screen counts as one too). Each one is its own AppBar on its monitor's bottom edge with
//! the same glass as the full bar, the Start button, the apps whose windows are on that monitor (regrouped live as
//! windows move: MonitorFromWindow after every move) and a clock with the date. The full bar
//! stays on the primary monitor; with a single screen none of this exists.

use egui::{Align2, Color32, FontId, Id, Rect, Sense, Stroke, TextureId, pos2, vec2};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::appbar::AppBar;
use crate::gfx::Device;
use crate::surface::Surface;
use crate::ui::pal;

/// One app on a simple bar: its group (icon, name) and its windows on this monitor.
#[derive(Clone, PartialEq)]
pub struct Item { pub key: String, pub name: String, pub hwnds: Vec<isize> }

pub struct SecBar {
    pub mon: isize,
    /// The monitor's full rect (physical pixels) and the bar window's rect.
    pub mon_rect: RECT,
    pub win: RECT,
    pub surf: Surface,
    appbar: AppBar,
    pub items: Vec<Item>,
    /// Where each of them is (bar points), as last drawn.
    pub places: Vec<Rect>,
    /// The clock text the last frame showed (a new minute redraws it).
    pub shown_clock: String,
    /// Whether the window accent (glass) is on for this window, and with which tint.
    accent: Option<u32>,
    /// A full-screen app is on this monitor: the bar steps behind it.
    pub fullscreen: bool,
}

impl SecBar {
    pub fn new(dev: &Device, mon: isize, callback: u32) -> Option<SecBar> {
        let h = crate::create_secondary_bar_window()?;
        let Ok(mut surf) = Surface::make_glass_surface(dev, h, "other-screen bar", true) else { unsafe { let _ = DestroyWindow(h); } return None };
        // like the full bar: edge to edge, the transparent strip is all bar, never cut to a card
        surf.clip_to_card = false;
        crate::modules::log(&format!("other screens: simple bar created for monitor {mon:#x}"));
        Some(SecBar { mon, mon_rect: RECT::default(), win: RECT::default(), surf, appbar: AppBar::new_secondary(h, callback), items: Vec::new(), places: Vec::new(), shown_clock: String::new(), accent: None, fullscreen: false })
    }

    pub fn hwnd(&self) -> HWND { self.surf.hwnd }

    /// The monitor's DPI scale.
    pub fn scale(&self) -> f32 {
        use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
        let (mut x, mut y) = (96u32, 96u32);
        unsafe { let _ = GetDpiForMonitor(HMONITOR(self.mon as _), MDT_EFFECTIVE_DPI, &mut x, &mut y); }
        x.max(96) as f32 / 96.0
    }

    /// Reserve the strip and put the window there. `size` = the bar height in points.
    pub fn place(&mut self, mon_rect: RECT, size: f32) {
        self.mon_rect = mon_rect;
        let h = (size * self.scale()).round() as i32;
        let bottom = if crate::shellmode::active() {
            // no Explorer: we own each monitor's work area
            crate::shellmode::set_work_area(RECT { bottom: mon_rect.bottom - h, ..mon_rect });
            mon_rect.bottom
        } else { self.appbar.set_pos(mon_rect, h) };
        let win = RECT { left: mon_rect.left, top: bottom - h, right: mon_rect.right, bottom };
        let z = if self.fullscreen { HWND_BOTTOM } else { HWND_TOPMOST };
        if win != self.win || self.fullscreen {
            self.win = win;
            unsafe { let _ = SetWindowPos(self.surf.hwnd, Some(z), win.left, win.top, win.right - win.left, win.bottom - win.top, SWP_NOACTIVATE | SWP_SHOWWINDOW); }
            self.surf.request();
        }
    }

    /// The same glass as the full bar: the plain blur-behind accent when the docked bar uses it,
    /// else the composition backdrop (the window never activates; WM_NCACTIVATE keeps it "active").
    pub fn apply_glass(&mut self, on: bool, accent: bool, tint: u32) {
        let want = (on && accent).then_some(tint);
        if want != self.accent {
            crate::glass::set_accent(self.surf.hwnd, want);
            self.accent = want;
        }
        self.surf.allow_backdrop = on && !accent;
        crate::ui::apply_visuals(&self.surf.ctx);
        self.surf.request();
    }

    /// Which of `groups`' windows are on this monitor. Returns true when that changed.
    pub fn regroup(&mut self, groups: &[crate::tasks::Group]) -> bool {
        let items: Vec<Item> = groups.iter().filter_map(|g| {
            let hwnds: Vec<isize> = g.windows.iter().map(|w| w.hwnd).filter(|h| on_monitor(*h) == self.mon).collect();
            (!hwnds.is_empty()).then(|| Item { key: g.key.clone(), name: g.name.clone(), hwnds })
        }).collect();
        if items == self.items { return false; }
        self.items = items;
        self.surf.request();
        true
    }
}

impl Drop for SecBar {
    fn drop(&mut self) {
        self.appbar.remove();
        if crate::shellmode::active() && self.mon_rect.right > self.mon_rect.left { crate::shellmode::set_work_area(self.mon_rect); }
        unsafe { let _ = DestroyWindow(self.surf.hwnd); }
    }
}

/// The monitor a window is on (the one with most of it).
pub fn on_monitor(h: isize) -> isize { unsafe { MonitorFromWindow(HWND(h as _), MONITOR_DEFAULTTONEAREST) }.0 as isize }

// ------------------------------------------------------------------ drawing

pub enum Act {
    /// Start: Cosmos Start opens on this monitor (x of the button in bar points), its right-click menu.
    Start(f32),
    StartMenu(f32),
    /// Tap on an app: its windows on this monitor (switch / minimize / cycle).
    Activate(usize),
    /// Middle-click or Shift+click: a new window of the app.
    NewInstance(String),
    /// Right-click on an app (x in bar points).
    Menu(String, f32),
    /// The clock: the notification center opens on this monitor.
    Clock,
}

pub struct View<'a> {
    pub items: &'a [Item],
    pub icons: &'a [Option<TextureId>],
    pub active: isize,
    pub clock: &'a crate::status::Clock,
    pub centered: bool,
}

pub fn draw(ui: &mut egui::Ui, v: &View, places: &mut Vec<Rect>, out: &mut Vec<Act>) {
    places.clear();
    let p = pal();
    let painter = ui.painter().clone();
    let pill = ui.max_rect();
    if crate::ui::glass_on() { crate::ui::glass(&painter, pill, 0.0, crate::ui::Level::Bar); }
    else {
        painter.rect_filled(pill, 0.0, p.bar);
        painter.hline(pill.x_range(), pill.top() + 0.5, Stroke::new(1.0, p.line));
    }
    let h = pill.height();
    let cell = (h - 8.0).max(28.0);
    let icon = (cell * 0.6).round();
    let cy = pill.center().y;

    // the clock with the date, at the right edge
    let small = FontId::proportional(12.0);
    let tw = ui.ctx().fonts_mut(|f| {
        let a = f.layout_no_wrap(v.clock.time.clone(), FontId::proportional(13.0), p.text).size().x;
        let b = f.layout_no_wrap(v.clock.date.clone(), small.clone(), p.text).size().x;
        a.max(b)
    });
    let cr = Rect::from_min_max(pos2(pill.right() - 8.0 - tw - 20.0, cy - cell / 2.0), pos2(pill.right() - 8.0, cy + cell / 2.0));
    let r = ui.interact(cr, Id::unique("sec-clock"), Sense::click());
    if r.hovered() { painter.rect_filled(cr, 12.0, p.hover); }
    painter.text(pos2(cr.right() - 10.0, cy - 1.0), Align2::RIGHT_BOTTOM, &v.clock.time, FontId::proportional(13.0), p.text);
    painter.text(pos2(cr.right() - 10.0, cy + 1.0), Align2::RIGHT_TOP, &v.clock.date, small, p.muted);
    if r.on_hover_text(&v.clock.long_date).clicked() { out.push(Act::Clock); }

    // Start, then the apps with windows on this monitor
    const GAP: f32 = 4.0;
    let n = v.items.len();
    let total = cell + n as f32 * (GAP + cell);
    let right_edge = cr.left() - 12.0;
    let mut x = if v.centered { (pill.center().x - total / 2.0).min(right_edge - total) } else { pill.left() + 8.0 }.max(pill.left() + 8.0);
    let cp = painter.with_clip_rect(Rect::from_min_max(pill.min, pos2(right_edge, pill.bottom())));
    let sr = Rect::from_center_size(pos2(x + cell / 2.0, cy), vec2(cell, cell));
    x += cell + GAP;
    let r = ui.interact(sr, Id::unique("sec-start"), Sense::click());
    if r.is_pointer_button_down_on() { cp.rect_filled(sr, 12.0, p.line); }
    else if r.hovered() { cp.rect_filled(sr, 12.0, p.hover); }
    let k = ui.ctx().animate_value_with_time(Id::unique("sec-start-press"), if r.is_pointer_button_down_on() { 0.9 } else { 1.0 }, 0.12);
    crate::ui::bar::win11_logo(&cp, sr.center(), (cell * 0.5).round() * k);
    let r = r.on_hover_text("Start");
    if r.clicked() { out.push(Act::Start(sr.center().x)); }
    if r.secondary_clicked() { out.push(Act::StartMenu(sr.center().x)); }
    for (i, it) in v.items.iter().enumerate() {
        let rect = Rect::from_center_size(pos2(x + cell / 2.0, cy), vec2(cell, cell));
        x += cell + GAP;
        places.push(rect);
        let r = ui.interact(rect, Id::unique(("sec-app", &it.key)), Sense::click());
        let active = it.hwnds.contains(&v.active);
        if r.is_pointer_button_down_on() { cp.rect_filled(rect, 12.0, p.line); }
        else if active || r.hovered() { cp.rect_filled(rect, 12.0, if r.hovered() { p.hover } else { p.item }); }
        let k = if r.is_pointer_button_down_on() { 0.88 } else { 1.0 };
        let ir = Rect::from_center_size(rect.center() - vec2(0.0, 1.0), vec2(icon, icon) * k);
        match v.icons.get(i).copied().flatten() {
            Some(t) => { cp.image(t, ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
            None => {
                cp.rect_filled(ir, icon * 0.28, p.hover);
                cp.text(ir.center(), Align2::CENTER_CENTER, it.name.chars().next().unwrap_or('?').to_uppercase().to_string(), FontId::proportional(icon * 0.55), p.text);
            }
        }
        let w = ui.ctx().animate_value_with_time(Id::unique(("sec-ind", &it.key)), if active { 16.0 } else { 6.0 }, 0.15);
        cp.rect_filled(Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 1.5), vec2(w, 3.0)), 1.5, if active { p.accent } else { p.muted });
        let r = r.on_hover_text(&it.name);
        if r.clicked() {
            out.push(if ui.input(|i| i.modifiers.shift) { Act::NewInstance(it.key.clone()) } else { Act::Activate(i) });
        }
        if r.middle_clicked() { out.push(Act::NewInstance(it.key.clone())); }
        if r.secondary_clicked() { out.push(Act::Menu(it.key.clone(), rect.center().x)); }
    }
}
