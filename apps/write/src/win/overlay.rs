//! What appears on top of other programs: a wavy line under each mistake, the round counter in the
//! corner of the text box, the correction card and the tray menu. None of them takes the keyboard
//! focus (except the menu), and the lines let every click through.

use std::sync::mpsc::Sender;

use galaxy_write::engine::Kind;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::paint::{Canvas, Font, Rgb};
use super::watch::{Cmd, Mark, View};

pub const ACCENT: Rgb = 0x6E74FF;
const ACCENT_TEXT: Rgb = 0xA9ACFF;
const RAISED: Rgb = 0x1F1F1F;
const HOVER: Rgb = 0x2E2E2E;
const TEXT: Rgb = 0xFAFAFA;
const MUTED: Rgb = 0xA6A6AB;
const RED: Rgb = 0xFF5A52;
const AMBER: Rgb = 0xFFB224;

const CARD: PCWSTR = w!("GalaxyStudio.Write.Card");
const LINES: PCWSTR = w!("GalaxyStudio.Write.Lines");

fn color(k: Kind) -> Rgb { match k { Kind::Spelling => RED, Kind::Grammar => ACCENT, Kind::Comma | Kind::Capital => AMBER } }
fn title(k: Kind) -> &'static str { match k { Kind::Spelling => "Spelling", Kind::Grammar => "Grammar", Kind::Comma => "Comma", Kind::Capital => "Capital letter" } }

#[derive(Clone, PartialEq, Debug)]
pub enum Hit { Fix(String), Ignore, Learn, Prev, Next, Menu(u32), Badge }

struct Button { r: RECT, hit: Hit }

/// A window that is drawn once and shown with per-pixel transparency.
struct Layer { hwnd: HWND, at: RECT, visible: bool }
impl Layer {
    fn new(class: PCWSTR, through: bool) -> Layer {
        let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        if through { ex |= WS_EX_TRANSPARENT; }
        let hwnd = unsafe { CreateWindowExW(ex, class, w!("Cosmos Write"), WS_POPUP, 0, 0, 1, 1, None, None, GetModuleHandleW(None).ok().map(Into::into), None) }.unwrap_or_default();
        Layer { hwnd, at: RECT::default(), visible: false }
    }
    fn hide(&mut self) { if self.visible { unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); } self.visible = false; } }
    fn show(&mut self, c: &mut Canvas, x: i32, y: i32) {
        c.show(self.hwnd, POINT { x, y });
        self.at = RECT { left: x, top: y, right: x + c.w, bottom: y + c.h };
        if !self.visible { unsafe { let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); } self.visible = true; }
    }
    fn move_to(&mut self, x: i32, y: i32) {
        if (self.at.left, self.at.top) == (x, y) { return; }
        unsafe { let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
        self.at = RECT { left: x, top: y, right: x + self.at.right - self.at.left, bottom: y + self.at.bottom - self.at.top };
    }
}
impl Drop for Layer { fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.hwnd); } } }

struct LineWin { layer: Layer, key: (i32, Rgb, u32) }

pub struct MenuItem { pub id: u32, pub icon: &'static str, pub label: String }

/// What the card window shows right now.
#[derive(Clone, Copy, PartialEq)]
enum Open { Nothing, Mark { id: u64, from_badge: bool }, Menu }

pub struct Overlay {
    tx: Sender<Cmd>,
    lines: Vec<LineWin>,
    badge: Layer,
    badge_key: (usize, u32),
    card: Layer,
    buttons: Vec<Button>,
    hot: Option<usize>,
    open: Open,
    opened_typed: u64,
    menu: Vec<MenuItem>,
    menu_at: POINT,
    view: View,
    /// Ticks the pointer has been away from the card and its word.
    away: u32,
}

pub fn register(proc: WNDPROC) {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default().into();
        for (class, cursor) in [(CARD, IDC_HAND), (LINES, IDC_ARROW)] {
            RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: proc, hInstance: inst, lpszClassName: class,
                hCursor: LoadCursorW(None, cursor).unwrap_or_default(), ..Default::default() });
        }
    }
}

fn inside(r: &RECT, p: POINT) -> bool { p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom }
fn grow(r: &RECT, by: i32) -> RECT { RECT { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by } }

fn work_area(p: POINT) -> RECT {
    unsafe {
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut m);
        m.rcWork
    }
}

impl Overlay {
    pub fn new(tx: Sender<Cmd>) -> Overlay {
        Overlay { tx, lines: vec![], badge: Layer::new(CARD, false), badge_key: (0, 0), card: Layer::new(CARD, false), buttons: vec![], hot: None, open: Open::Nothing,
            opened_typed: 0, menu: vec![], menu_at: POINT::default(), view: View::default(), away: 0 }
    }

    pub fn app(&self) -> &str { &self.view.app }

    pub fn update(&mut self, v: View) {
        self.view = v;
        let s = self.view.dpi.max(96) as f32 / 96.0;
        // one window per underlined piece, reused and only redrawn when width or colour change
        let mut n = 0;
        for m in &self.view.marks {
            for r in &m.rects {
                if n == self.lines.len() { self.lines.push(LineWin { layer: Layer::new(LINES, true), key: (0, 0, 0) }); }
                let l = &mut self.lines[n];
                n += 1;
                let (w, h) = (r.right - r.left, (6.0 * s) as i32);
                let (x, y) = (r.left, r.bottom - (3.0 * s) as i32);
                let key = (w, color(m.issue.kind), self.view.dpi);
                if l.key != key || !l.layer.visible {
                    if let Some(mut c) = Canvas::new(w, h) { c.wave(key.1, s); l.layer.show(&mut c, x, y); l.key = key; }
                } else { l.layer.move_to(x, y); }
            }
        }
        for l in &mut self.lines[n..] { l.layer.hide(); }
        self.lines.truncate(n.max(16));
        self.draw_badge(s);

        match self.open {
            Open::Menu => {}
            Open::Mark { id, .. } if self.view.typed != self.opened_typed || !self.view.marks.iter().any(|m| m.id == id) => self.close(),
            _ => {}
        }
        if self.open == Open::Nothing && let Some(id) = self.view.hover { self.open_mark(id, false); }
    }

    fn draw_badge(&mut self, s: f32) {
        let n = self.view.marks.len();
        let b = self.view.bounds;
        if n == 0 || !self.view.counter || b.right - b.left < (90.0 * s) as i32 { self.badge.hide(); self.badge_key = (0, 0); return; }
        let d = (26.0 * s) as i32;
        let pad = (4.0 * s) as i32;
        let size = d + 2 * pad;
        let tall = b.bottom - b.top > (48.0 * s) as i32;
        let wa = work_area(POINT { x: b.right - 1, y: b.bottom - 1 });
        let x = b.right.min(wa.right) - size - pad;
        let y = if tall { b.bottom.min(wa.bottom) - size - pad } else { (b.top + b.bottom - size) / 2 };
        if self.badge_key != (n, self.view.dpi) || !self.badge.visible {
            let Some(mut c) = Canvas::new(size, size) else { return };
            let r = RECT { left: pad, top: pad, right: pad + d, bottom: pad + d };
            c.shadow(r, d as f32 / 2.0, pad as f32, 0.45);
            c.round_rect(r, d as f32 / 2.0, ACCENT, 1.0);
            let label = if n > 99 { "99".into() } else { n.to_string() };
            c.text(&label, r, Font::Bold, (13.0 * s) as i32, 0xFFFFFF, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            self.badge.show(&mut c, x, y);
            self.badge_key = (n, self.view.dpi);
        } else { self.badge.move_to(x, y); }
    }

    pub fn close(&mut self) {
        if self.open == Open::Nothing { return; }
        self.open = Open::Nothing;
        self.card.hide();
        self.buttons.clear();
        self.hot = None;
    }

    fn open_mark(&mut self, id: u64, from_badge: bool) {
        self.open = Open::Mark { id, from_badge };
        self.opened_typed = self.view.typed;
        self.away = 0;
        self.hot = None;
        self.draw_card();
    }

    pub fn open_menu(&mut self, at: POINT, items: Vec<MenuItem>) {
        self.menu = items;
        self.menu_at = at;
        self.open = Open::Menu;
        self.hot = None;
        self.draw_card();
        unsafe { let _ = SetForegroundWindow(self.card.hwnd); } // so a click elsewhere closes it
    }

    fn draw_card(&mut self) {
        match self.open { Open::Nothing => {} Open::Menu => self.draw_menu(), Open::Mark { id, from_badge } => {
            let Some(k) = self.view.marks.iter().position(|m| m.id == id) else { return self.close() };
            let m = self.view.marks[k].clone();
            self.draw_mark(&m, k, from_badge);
        } }
    }

    fn draw_mark(&mut self, m: &Mark, k: usize, from_badge: bool) {
        let s = self.view.dpi.max(96) as f32 / 96.0;
        let d = |v: f32| (v * s).round() as i32;
        let (edge, pad, width) = (d(16.0), d(16.0), d(320.0));
        let inner = width - 2 * pad;
        let left = edge + pad;
        // measure first, then draw into a canvas of the right height
        let Some(mut probe) = Canvas::new(1, 1) else { return };
        let mut message = m.issue.message.clone();
        if message.ends_with(char::is_alphanumeric) { message.push('.'); }
        let msg = probe.text(&message, RECT { right: inner, ..Default::default() }, Font::Text, d(13.0), 0, DT_WORDBREAK | DT_CALCRECT).cy.min(d(108.0));
        let rows = m.issue.fixes.len() as i32;
        let (head, row, foot) = (d(24.0), d(40.0), d(36.0));
        let height = pad + head + d(4.0) + msg + if rows > 0 { d(12.0) + rows * row + (rows - 1) * d(4.0) } else { 0 } + d(8.0) + foot + d(8.0);
        let Some(mut c) = Canvas::new(width + 2 * edge, height + 2 * edge) else { return };
        let body = RECT { left: edge, top: edge, right: edge + width, bottom: edge + height };
        c.shadow(body, 26.0 * s, edge as f32, 0.55);
        c.round_rect(body, 26.0 * s, RAISED, 1.0);
        c.outline(body, 26.0 * s, s, 0xFFFFFF, 0.09);

        let mut buttons = vec![];
        let hot = self.hot;
        let mut y = edge + pad;
        c.round_rect(RECT { left, top: y + d(8.0), right: left + d(8.0), bottom: y + d(16.0) }, 4.0 * s, color(m.issue.kind), 1.0);
        c.text(title(m.issue.kind), RECT { left: left + d(16.0), top: y, right: left + inner, bottom: y + head }, Font::Bold, d(13.0), MUTED, DT_VCENTER | DT_SINGLELINE);
        let total = self.view.marks.len();
        if from_badge && total > 1 {
            // ‹ 2 of 5 ›
            let (b, right) = (d(32.0), left + inner + d(8.0));
            for (hit, glyph, x) in [(Hit::Next, "\u{E76C}", right - b), (Hit::Prev, "\u{E76B}", right - 2 * b - d(48.0))] {
                let r = RECT { left: x, top: y - d(4.0), right: x + b, bottom: y - d(4.0) + b };
                if hot == Some(buttons.len()) { c.round_rect(r, 99.0, HOVER, 1.0); }
                c.text(glyph, r, Font::Icon, d(12.0), TEXT, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                buttons.push(Button { r, hit });
            }
            c.text(&format!("{} of {total}", k + 1), RECT { left: right - b - d(48.0), top: y, right: right - b, bottom: y + head }, Font::Text, d(13.0), MUTED, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        y += head + d(4.0);
        c.text(&message, RECT { left, top: y, right: left + inner, bottom: y + msg }, Font::Text, d(13.0), TEXT, DT_WORDBREAK | DT_END_ELLIPSIS);
        y += msg + d(12.0);
        for (i, f) in m.issue.fixes.iter().enumerate() {
            let r = RECT { left, top: y, right: left + inner, bottom: y + row };
            let over = hot == Some(buttons.len());
            // the first suggestion is the main action
            let (fill, ink) = if i == 0 { (if over { 0x8287FF } else { ACCENT }, 0xFFFFFF) } else { (if over { 0x3A3A3A } else { 0x2A2A2A }, TEXT) };
            c.round_rect(r, 99.0, fill, 1.0);
            let label = if f.is_empty() { format!("Remove “{}”", m.word) } else { f.clone() };
            c.text(&label, RECT { left: r.left + d(16.0), right: r.right - d(16.0), ..r }, Font::Bold, d(15.0), ink, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            buttons.push(Button { r, hit: Hit::Fix(f.clone()) });
            y += row + d(4.0);
        }
        if rows > 0 { y -= d(4.0); } else { y -= d(12.0); }
        y += d(8.0);
        let mut x = left - d(4.0);
        let mut actions = vec![("Ignore", Hit::Ignore)];
        if m.issue.kind == Kind::Spelling { actions.push(("Add to my words", Hit::Learn)); }
        for (label, hit) in actions {
            let w = c.text(label, RECT { right: 9999, ..Default::default() }, Font::Text, d(13.0), 0, DT_SINGLELINE | DT_CALCRECT).cx + d(24.0);
            let r = RECT { left: x, top: y, right: x + w, bottom: y + foot };
            let over = hot == Some(buttons.len());
            if over { c.round_rect(r, 99.0, HOVER, 1.0); }
            c.text(label, r, Font::Text, d(13.0), if over { TEXT } else { ACCENT_TEXT }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            buttons.push(Button { r, hit });
            x += w + d(4.0);
        }

        // under the word (or next to the counter), above it when there is no room
        let anchor = if from_badge { self.badge.at } else { m.rects.first().copied().unwrap_or(self.badge.at) };
        let wa = work_area(POINT { x: anchor.left, y: anchor.top });
        let mut px = if from_badge { anchor.right - width - edge } else { anchor.left - edge - d(16.0) };
        px = px.clamp(wa.left - edge + d(8.0), (wa.right - width - edge - d(8.0)).max(wa.left));
        let below = anchor.bottom + d(12.0); // the shadow starts under the word, so the word stays clickable
        let above = anchor.top - height - d(6.0);
        let fits_below = below + height <= wa.bottom - d(8.0);
        let top = if (from_badge && above >= wa.top) || !fits_below { above.max(wa.top + d(8.0)) } else { below };
        self.buttons = buttons;
        self.card.show(&mut c, px, top - edge);
    }

    fn draw_menu(&mut self) {
        let s = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as f32 / 96.0;
        let d = |v: f32| (v * s).round() as i32;
        let (edge, pad, width, row) = (d(16.0), d(6.0), d(280.0), d(40.0));
        let height = self.menu.len() as i32 * row + 2 * pad;
        let Some(mut c) = Canvas::new(width + 2 * edge, height + 2 * edge) else { return };
        let body = RECT { left: edge, top: edge, right: edge + width, bottom: edge + height };
        c.shadow(body, 16.0 * s, edge as f32, 0.55);
        c.round_rect(body, 16.0 * s, RAISED, 1.0);
        c.outline(body, 16.0 * s, s, 0xFFFFFF, 0.09);
        self.buttons.clear();
        for (i, it) in self.menu.iter().enumerate() {
            let top = edge + pad + i as i32 * row;
            let r = RECT { left: edge + pad, top, right: edge + width - pad, bottom: top + row };
            let over = self.hot == Some(i);
            if over { c.round_rect(r, 99.0, 0x272838, 1.0); }
            let ink = if over { ACCENT_TEXT } else { TEXT };
            c.text(it.icon, RECT { left: r.left + d(12.0), right: r.left + d(32.0), ..r }, Font::Icon, d(16.0), ink, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            c.text(&it.label, RECT { left: r.left + d(44.0), right: r.right - d(8.0), ..r }, Font::Text, d(14.0), ink, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            self.buttons.push(Button { r, hit: Hit::Menu(it.id) });
        }
        let wa = work_area(self.menu_at);
        let x = (self.menu_at.x - width / 2).clamp(wa.left + d(8.0), wa.right - width - d(8.0));
        let y = (self.menu_at.y - height - d(8.0)).clamp(wa.top + d(8.0), wa.bottom - height - d(8.0));
        self.card.show(&mut c, x - edge, y - edge);
    }

    /// Called a few times a second while a card is open: closes it when the pointer has left.
    /// Returns false when there is nothing to watch.
    pub fn watch_pointer(&mut self) -> bool {
        let Open::Mark { id, from_badge } = self.open else { return false };
        let mut p = POINT::default();
        unsafe { let _ = GetCursorPos(&mut p); }
        let near = inside(&self.card.at, p) || (from_badge && inside(&grow(&self.badge.at, 12), p))
            || self.view.marks.iter().find(|m| m.id == id).is_some_and(|m| m.rects.iter().any(|r| inside(&grow(r, 8), p)));
        self.away = if near { 0 } else { self.away + 1 };
        // straight from one marked word to the next: its card follows. The view that said so came
        // while this card was still open, so nothing else would open it.
        if self.away > 1 && !from_badge {
            let next = self.view.marks.iter().find(|m| m.id != id && m.rects.iter().any(|r| inside(r, p))).map(|m| m.id);
            if let Some(next) = next { self.open_mark(next, false); return true; }
        }
        // opened from the counter it stays longer: the way to it is longer, also by touch
        if self.away > if from_badge { 24 } else { 4 } { self.close(); return false; }
        true
    }
    pub fn card_open(&self) -> bool { matches!(self.open, Open::Mark { .. }) }

    fn go(&mut self, by: isize) {
        let Open::Mark { id, .. } = self.open else { return };
        let n = self.view.marks.len() as isize;
        let Some(k) = self.view.marks.iter().position(|m| m.id == id) else { return };
        let next = self.view.marks[(k as isize + by).rem_euclid(n) as usize].id;
        self.open_mark(next, true);
    }

    /// Mouse and touch on the card, the menu and the counter. Returns a chosen menu entry.
    pub fn message(&mut self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> (Option<LRESULT>, Option<u32>) {
        let at = POINT { x: (l.0 & 0xffff) as i16 as i32, y: (l.0 >> 16 & 0xffff) as i16 as i32 };
        match m {
            WM_MOUSEACTIVATE => return (Some(LRESULT(MA_NOACTIVATE as isize)), None),
            WM_ACTIVATE if h == self.card.hwnd && w.0 & 0xffff == WA_INACTIVE as usize && self.open == Open::Menu => { self.close(); }
            WM_KEYDOWN if w.0 == 0x1B => self.close(),
            WM_MOUSEMOVE if h == self.card.hwnd => {
                let hot = self.buttons.iter().position(|b| inside(&b.r, at));
                if hot != self.hot {
                    self.hot = hot;
                    self.draw_card();
                    unsafe { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); }
                }
            }
            WM_MOUSELEAVE if h == self.card.hwnd && self.hot.is_some() => { self.hot = None; self.draw_card(); }
            WM_LBUTTONUP => {
                let hit = if h == self.badge.hwnd { Some(Hit::Badge) } else { self.buttons.iter().find(|b| inside(&b.r, at)).map(|b| b.hit.clone()) };
                let mark = match self.open { Open::Mark { id, .. } => id, _ => 0 };
                match hit {
                    Some(Hit::Badge) => if self.card_open() { self.close() } else if let Some(m) = self.view.marks.first() { let id = m.id; self.open_mark(id, true) },
                    Some(Hit::Fix(fix)) => { self.close(); let _ = self.tx.send(Cmd::Fix { mark, fix }); }
                    Some(Hit::Ignore) => { self.close(); let _ = self.tx.send(Cmd::Ignore { mark }); }
                    Some(Hit::Learn) => { self.close(); let _ = self.tx.send(Cmd::Learn { mark }); }
                    Some(Hit::Prev) => self.go(-1),
                    Some(Hit::Next) => self.go(1),
                    Some(Hit::Menu(id)) => { self.close(); return (Some(LRESULT(0)), Some(id)); }
                    None => {}
                }
            }
            _ => return (None, None),
        }
        (Some(LRESULT(0)), None)
    }
}
