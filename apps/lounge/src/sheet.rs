//! The settings sheet (⋯ in the title bar): a small native One UI card that drops down under the button,
//! drawn with Direct2D like the menus (frosted acrylic, DWM rounded corners and shadow, 1 px edge).
//! Short list of switches with one line of explanation each (SUITE.md "Simplicity rule"), zoom, updates,
//! log out (with an inline confirmation) and About. It closes when it loses focus or on Esc.
//!
//! The sheet only shows a `Model` and reports clicks as `Ev::Sheet(Act)`; the App does the work and
//! sends the new model back with `update`.
use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};
use windows_numerics::Vector2;

use crate::events::{Ev, post};
use crate::theme::*;
use crate::titlebar::{R, col, text_format, wtext};

const CLASS: PCWSTR = w!("GalaxyStudio.Lounge.Sheet");
pub const WIDTH: f32 = 400.0;
const ROW_H: f32 = 64.0;
const PAD: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act { CloseToTray, Autostart, Notifications, NotifSettings, GalaxyLook, ZoomIn, ZoomOut, ZoomReset, CheckUpdates, RestartToUpdate, AskLogout, CancelLogout, Logout, Close }

#[derive(Clone, Default, PartialEq)]
pub struct Model {
    pub close_to_tray: bool,
    pub autostart: bool,
    pub notifications: bool,
    /// The WebView2 runtime hands notifications to us (else WebView2 shows its own).
    pub native_notifications: bool,
    /// Discord never sent one: show the way to its own switch.
    pub notif_setup: bool,
    pub galaxy_look: bool,
    /// The last try to switch the look worked.
    pub look_ok: bool,
    pub zoom: u32,
    pub upd_line: String,
    pub upd_ok: bool,
    pub upd_busy: bool,
    pub upd_ready: Option<String>,
    /// GalaxyUpdate.exe is installed next to the app (needed to install anything).
    pub upd_helper: bool,
    pub confirm_logout: bool,
    pub version: String,
}

fn card1_height(m: &Model) -> f32 { ROW_H * if m.notif_setup { 6.0 } else { 5.0 } + 8.0 }

pub fn height(m: &Model) -> f32 {
    PAD + 40.0 + 8.0 + card1_height(m) + 12.0 + (ROW_H + 8.0) + 12.0 + (ROW_H + 8.0 + if m.confirm_logout { 52.0 } else { 0.0 }) + 12.0 + 44.0 + PAD
}

struct Gfx {
    factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    head: IDWriteTextFormat,
    label: IDWriteTextFormat,
    desc: IDWriteTextFormat,
    button: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    small: IDWriteTextFormat,
}

struct State {
    hwnd: HWND,
    model: Model,
    hits: Vec<(R, Act)>,
    hover: Option<Act>,
    tracking: bool,
    dpi: f32,
    glass: bool,
    gfx: Gfx,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn is_open() -> bool { STATE.with(|s| s.try_borrow().map(|g| g.is_some()).unwrap_or(true)) }

fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Opens the sheet with its top-right corner at screen pixel (right, top), kept on the monitor.
pub fn open(owner: HWND, right: i32, top: i32, model: Model) {
    if is_open() { return; }
    register();
    unsafe {
        let Ok(factory) = D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) else { return };
        let Ok(dw) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else { return };
        let text = w!("Segoe UI Variable Text");
        let mk = |fam, wt, size, al| text_format(&dw, fam, wt, size, al);
        let (Ok(head), Ok(label), Ok(desc), Ok(button), Ok(icon), Ok(small)) = (
            mk(w!("Segoe UI Variable Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0, DWRITE_TEXT_ALIGNMENT_LEADING),
            mk(text, DWRITE_FONT_WEIGHT_NORMAL, 15.0, DWRITE_TEXT_ALIGNMENT_LEADING),
            mk(text, DWRITE_FONT_WEIGHT_NORMAL, 13.0, DWRITE_TEXT_ALIGNMENT_LEADING),
            mk(text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.5, DWRITE_TEXT_ALIGNMENT_CENTER),
            mk(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 14.0, DWRITE_TEXT_ALIGNMENT_CENTER),
            mk(text, DWRITE_FONT_WEIGHT_NORMAL, 12.5, DWRITE_TEXT_ALIGNMENT_LEADING),
        ) else { return };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: right, y: top }, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wa = mi.rcWork;
        // On a low screen with large scaling the sheet is drawn smaller, so that its last row stays in reach.
        let full = height(&Model { confirm_logout: true, notif_setup: model.notif_setup, ..Default::default() });
        let dpi = (GetDpiForWindow(owner).max(96) as f32).min((wa.bottom - wa.top) as f32 * 96.0 / full);
        let (pw, ph) = ((WIDTH * dpi / 96.0).round() as i32, (height(&model) * dpi / 96.0).round() as i32);
        let x = (right - pw).clamp(wa.left, (wa.right - pw).max(wa.left));
        let y = top.clamp(wa.top, (wa.bottom - ph).max(wa.top));
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        // WS_THICKFRAME (its frame removed in WM_NCCALCSIZE) gives the DWM shadow and rounded corners
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Cosmos Lounge settings"), WS_POPUP | WS_THICKFRAME, x, y, pw, ph, Some(owner), None, Some(hinst.into()), None) else { return };
        let set = |attr: i32, v: u32| DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), &v as *const u32 as _, 4).is_ok();
        set(20, 1); // dark mode
        set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE = round
        set(34, colorref(MENU_EDGE)); // the 1 px edge
        let glass = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 }).is_ok()
            && set(38, 3); // DWMWA_SYSTEMBACKDROP_TYPE = transient window (acrylic)
        STATE.with(|s| *s.borrow_mut() = Some(State {
            hwnd, model, hits: Vec::new(), hover: None, tracking: false, dpi, glass,
            gfx: Gfx { factory, rt: None, head, label, desc, button, icon, small },
        }));
        let _ = SetWindowPos(hwnd, None, x, y, pw, ph, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

/// New state from the App (a switch flipped, update progress…). Grows/shrinks for the log-out confirmation.
pub fn update(model: Model) {
    with(|st| {
        if st.model == model { return; }
        let grow = height(&st.model) != height(&model);
        st.model = model;
        unsafe {
            if grow {
                let mut r = RECT::default();
                let _ = GetWindowRect(st.hwnd, &mut r);
                let ph = (height(&st.model) * st.dpi / 96.0).round() as i32;
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(st.hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
                // the new buttons must not end up below the screen
                let y = r.top.min(mi.rcWork.bottom - ph).max(mi.rcWork.top);
                let _ = SetWindowPos(st.hwnd, None, r.left, y, r.right - r.left, ph, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let _ = InvalidateRect(Some(st.hwnd), None, false);
        }
    });
}

pub fn close() {
    if let Some(h) = with(|st| st.hwnd) { unsafe { let _ = DestroyWindow(h); } }
}

fn paint(st: &mut State) -> windows::core::Result<()> {
    unsafe {
        if st.gfx.rt.is_none() {
            let mut rc = RECT::default();
            GetClientRect(st.hwnd, &mut rc)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: if st.glass { D2D1_ALPHA_MODE_PREMULTIPLIED } else { D2D1_ALPHA_MODE_IGNORE },
                },
                dpiX: st.dpi, dpiY: st.dpi, ..Default::default()
            };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: st.hwnd, pixelSize: D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let rt = st.gfx.factory.CreateHwndRenderTarget(&props, &hp)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            st.gfx.rt = Some(rt);
        }
        let Some(rt) = st.gfx.rt.clone() else { return Ok(()) };
        let p = PAL;
        let m = st.model.clone();
        let g = &st.gfx;
        let b = rt.CreateSolidColorBrush(&col(p.text, 1.0), None)?;
        let mut hits: Vec<(R, Act)> = Vec::new();
        let hover = st.hover;
        rt.BeginDraw();
        let tint = if st.glass { let a = 0.80; let c = col(MENU_TINT, 1.0); D2D1_COLOR_F { r: c.r * a, g: c.g * a, b: c.b * a, a } } else { col(0x101012, 1.0) };
        rt.Clear(Some(&tint));
        let fill = |r: &R, c: u32, radius: f32| {
            b.SetColor(&col(c, 1.0));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }, radiusX: radius, radiusY: radius }, &b);
        };
        let text = |s: &str, f: &IDWriteTextFormat, r: &R, c: u32| {
            b.SetColor(&col(c, 1.0));
            rt.DrawText(&wtext(s), f, &D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        };
        let w = WIDTH;
        let inner = w - 2.0 * PAD;

        // header
        let mut y = PAD;
        text("Settings", &g.head, &R { x: 24.0, y, w: 240.0, h: 40.0 }, p.text);
        let close = R { x: w - PAD - 40.0, y, w: 40.0, h: 40.0 };
        if hover == Some(Act::Close) { fill(&close, p.hover, 20.0); }
        text("\u{E711}", &g.icon, &close, p.text);
        hits.push((close, Act::Close));
        y += 48.0;

        // a list row: title + one line of explanation; the whole row is the hit target
        let row = |hits: &mut Vec<(R, Act)>, y: f32, title: &str, desc: &str, act: Option<Act>, title_c: u32| {
            let r = R { x: PAD + 4.0, y, w: inner - 8.0, h: ROW_H };
            if act.is_some() && hover == act { fill(&r, p.hover, 16.0); }
            text(title, &g.label, &R { x: PAD + 16.0, y: y + 11.0, w: inner - 100.0, h: 22.0 }, title_c);
            text(desc, &g.desc, &R { x: PAD + 16.0, y: y + 33.0, w: inner - 100.0, h: 18.0 }, p.muted);
            if let Some(a) = act { hits.push((r, a)); }
        };
        let switch = |y: f32, on: bool| {
            let t = R { x: w - PAD - 16.0 - 44.0, y: y + (ROW_H - 24.0) / 2.0, w: 44.0, h: 24.0 };
            fill(&t, if on { p.accent } else { 0x3A3A3E }, 12.0);
            let kx = if on { t.x + t.w - 12.0 } else { t.x + 12.0 };
            b.SetColor(&col(if on { 0xFFFFFF } else { p.muted }, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: kx, Y: t.y + 12.0 }, radiusX: 8.0, radiusY: 8.0 }, &b);
        };
        let pill = |hits: &mut Vec<(R, Act)>, r: R, label: &str, act: Act, bg: u32, bg_hot: u32, fg: u32, enabled: bool| {
            fill(&r, if enabled && hover == Some(act) { bg_hot } else { bg }, r.h / 2.0);
            text(label, &g.button, &r, if enabled { fg } else { DISABLED });
            if enabled { hits.push((r, act)); }
        };

        // card 1: behaviour
        let card1 = R { x: PAD, y, w: inner, h: card1_height(&m) };
        fill(&card1, p.card, 20.0);
        let mut ry = y + 4.0;
        row(&mut hits, ry, "Keep running in the tray", "Closing the window keeps calls and messages on", Some(Act::CloseToTray), p.text);
        switch(ry, m.close_to_tray);
        ry += ROW_H;
        row(&mut hits, ry, "Start with Windows", "Opens quietly in the tray when you sign in", Some(Act::Autostart), p.text);
        switch(ry, m.autostart);
        ry += ROW_H;
        let ndesc = if m.native_notifications { "As Windows notifications, as set in Discord" } else { "Shown by Microsoft Edge WebView2" };
        row(&mut hits, ry, "Notifications", ndesc, Some(Act::Notifications), p.text);
        switch(ry, m.notifications);
        ry += ROW_H;
        if m.notif_setup {
            row(&mut hits, ry, "No messages popping up?", "Switch on Desktop Notifications in Discord", Some(Act::NotifSettings), p.text);
            text("\u{E76C}", &g.icon, &R { x: w - PAD - 16.0 - 32.0, y: ry + (ROW_H - 32.0) / 2.0, w: 32.0, h: 32.0 }, p.muted);
            ry += ROW_H;
        }
        let ldesc = if m.look_ok { "Off: Discord's own look (page reloads)" } else { "Didn't work with this WebView2 version" };
        row(&mut hits, ry, "Cosmos look", ldesc, Some(Act::GalaxyLook), p.text);
        switch(ry, m.galaxy_look);
        ry += ROW_H;
        row(&mut hits, ry, "Page zoom", "Ctrl + and Ctrl − work too", None, p.text);
        let cy = ry + (ROW_H - 32.0) / 2.0;
        let plus = R { x: w - PAD - 16.0 - 32.0, y: cy, w: 32.0, h: 32.0 };
        let pct = R { x: plus.x - 64.0, y: cy, w: 64.0, h: 32.0 };
        let minus = R { x: pct.x - 32.0, y: cy, w: 32.0, h: 32.0 };
        for (r, glyph, act, ok) in [(minus, "\u{E738}", Act::ZoomOut, m.zoom > crate::config::ZOOM_MIN), (plus, "\u{E710}", Act::ZoomIn, m.zoom < crate::config::ZOOM_MAX)] {
            fill(&r, if ok && hover == Some(act) { p.hover } else { p.item }, 16.0);
            text(glyph, &g.icon, &r, if ok { p.text } else { DISABLED });
            if ok { hits.push((r, act)); }
        }
        if hover == Some(Act::ZoomReset) && m.zoom != 100 { fill(&pct, p.hover, 16.0); }
        text(&format!("{} %", m.zoom), &g.button, &pct, p.text);
        if m.zoom != 100 { hits.push((pct, Act::ZoomReset)); }
        y += card1.h + 12.0;

        // card 2: updates (Cosmos Update)
        let card2 = R { x: PAD, y, w: inner, h: ROW_H + 8.0 };
        fill(&card2, p.card, 20.0);
        let line = if !m.upd_helper { "Install Cosmos Update to get updates".to_string() }
            else if m.upd_line.is_empty() { format!("Version {}", m.version) } else { m.upd_line.clone() };
        row(&mut hits, y + 4.0, "Updates", &line, None, p.text);
        if m.upd_helper {
            let r = R { x: w - PAD - 16.0 - 136.0, y: y + 4.0 + (ROW_H - 36.0) / 2.0, w: 136.0, h: 36.0 };
            match &m.upd_ready {
                Some(_) => pill(&mut hits, r, "Restart to update", Act::RestartToUpdate, p.accent, p.accent_text, p.on_accent, true),
                None => pill(&mut hits, r, if m.upd_busy { "Checking…" } else { "Check now" }, Act::CheckUpdates, p.item, p.hover, p.text, !m.upd_busy),
            }
        }
        y += card2.h + 12.0;

        // card 3: log out (confirmation inline, no dialog box)
        let card3 = R { x: PAD, y, w: inner, h: ROW_H + 8.0 + if m.confirm_logout { 52.0 } else { 0.0 } };
        fill(&card3, p.card, 20.0);
        if m.confirm_logout {
            row(&mut hits, y + 4.0, "Sign out on this PC?", "You'll sign in again to use Discord here", None, DANGER);
            let by = y + 4.0 + ROW_H;
            let lo = R { x: w - PAD - 16.0 - 112.0, y: by, w: 112.0, h: 36.0 };
            let ca = R { x: lo.x - 8.0 - 96.0, y: by, w: 96.0, h: 36.0 };
            pill(&mut hits, ca, "Cancel", Act::CancelLogout, p.item, p.hover, p.text, true);
            pill(&mut hits, lo, "Sign out", Act::Logout, DANGER, 0xFF7A73, 0x000000, true);
        } else {
            row(&mut hits, y + 4.0, "Sign out on this PC", "Removes everything Discord stored here", Some(Act::AskLogout), DANGER);
        }
        y += card3.h + 12.0;

        // about
        text(&format!("Cosmos Lounge {} · for Discord", m.version), &g.small, &R { x: 24.0, y, w: inner - 16.0, h: 20.0 }, p.muted);
        text("Unofficial. Not affiliated with Discord.", &g.small, &R { x: 24.0, y: y + 20.0, w: inner - 16.0, h: 20.0 }, p.muted);

        if rt.EndDraw(None, None).is_err() { st.gfx.rt = None; }
        st.hits = hits;
    }
    Ok(())
}

fn dip(lp: LPARAM, dpi: f32) -> (f32, f32) {
    (((lp.0 & 0xFFFF) as i16 as f32) * 96.0 / dpi, (((lp.0 >> 16) & 0xFFFF) as i16 as f32) * 96.0 / dpi)
}

fn hit(st: &State, x: f32, y: f32) -> Option<Act> {
    // later entries (buttons) sit on top of their rows
    st.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                with(|st| { let _ = paint(st); });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SIZE => {
                with(|st| if let Some(rt) = &st.gfx.rt {
                    let (w, h) = ((lp.0 & 0xFFFF) as u32, ((lp.0 >> 16) & 0xFFFF) as u32);
                    if rt.Resize(&D2D_SIZE_U { width: w.max(1), height: h.max(1) }).is_err() { st.gfx.rt = None; }
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                with(|st| {
                    if !st.tracking {
                        let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut tme);
                        st.tracking = true;
                    }
                    let (x, y) = dip(lp, st.dpi);
                    let h = hit(st, x, y);
                    if h != st.hover { st.hover = h; let _ = InvalidateRect(Some(hwnd), None, false); }
                });
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                with(|st| { st.tracking = false; if st.hover.is_some() { st.hover = None; let _ = InvalidateRect(Some(hwnd), None, false); } });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if let Some(Some(a)) = with(|st| { let (x, y) = dip(lp, st.dpi); hit(st, x, y) }) { post(Ev::Sheet(a)); }
                LRESULT(0)
            }
            WM_KEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_ESCAPE => { post(Ev::Sheet(Act::Close)); LRESULT(0) }
            WM_ACTIVATE => {
                // a flyout: clicking anywhere else closes it
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                LRESULT(0)
            }
            WM_CLOSE => { let _ = DestroyWindow(hwnd); LRESULT(0) }
            WM_DESTROY => {
                STATE.with(|s| if let Ok(mut g) = s.try_borrow_mut() { *g = None; });
                post(Ev::SheetClosed);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
