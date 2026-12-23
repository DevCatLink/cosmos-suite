//! The suite's One UI context menu (SUITE.md "Context menus"; Cosmos Chat's, used here for the tray menu)
//! instead of a plain Win32 popup menu: a frosted card (Windows 11 acrylic backdrop + dark tint, DWM rounded corners,
//! shadow and a 1 px edge), 40 px touch rows with a Segoe Fluent icon or account dot, label and
//! shortcut, an accent hover pill, section headers and separators, keyboard navigation
//! (Up/Down/Home/End, Enter/Space picks, Esc closes). Clicking anywhere else closes it.
//!
//! `track` runs its own small modal loop like TrackPopupMenu does, so it is called with the App
//! not borrowed (see main.rs `show_popup`). The window exists only while the menu is open.
use std::cell::{Cell, RefCell};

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

use crate::theme::{DANGER, MENU_EDGE, MENU_TINT, Palette};

const CLASS: PCWSTR = w!("GalaxyStudio.Lounge.Menu");
const ITEM_H: f32 = 40.0;
const SEP_H: f32 = 9.0;
const HEAD_H: f32 = 30.0;
const PAD: f32 = 6.0;
const MIN_W: f32 = 232.0;
const MAX_W: f32 = 360.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Action, Separator, Header }

#[derive(Clone)]
pub struct Item {
    pub kind: Kind,
    pub id: u32,
    pub icon: &'static str,
    /// Account colour: a dot instead of an icon.
    pub dot: Option<u32>,
    pub label: String,
    pub shortcut: &'static str,
    pub danger: bool,
}

impl Item {
    pub fn new(id: u32, icon: &'static str, label: impl Into<String>) -> Item {
        Item { kind: Kind::Action, id, icon, dot: None, label: label.into(), shortcut: "", danger: false }
    }
    pub fn header(label: impl Into<String>) -> Item { Item { kind: Kind::Header, ..Item::new(0, "", label) } }
    pub fn sep() -> Item { Item { kind: Kind::Separator, ..Item::new(0, "", "") } }
    pub fn key(mut self, k: &'static str) -> Item { self.shortcut = k; self }
    fn height(&self) -> f32 { match self.kind { Kind::Action => ITEM_H, Kind::Separator => SEP_H, Kind::Header => HEAD_H } }
}

struct Gfx {
    factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    label: IDWriteTextFormat,
    small: IDWriteTextFormat,
    head: IDWriteTextFormat,
    icon: IDWriteTextFormat,
}

struct State {
    items: Vec<Item>,
    tops: Vec<f32>,
    /// Measured width of each row's shortcut text.
    short_w: Vec<f32>,
    width: f32,
    hover: Option<usize>,
    result: Option<u32>,
    pal: Palette,
    dpi: f32,
    /// The acrylic backdrop is on: paint a translucent tint, else an opaque card.
    glass: bool,
    tracking: bool,
    gfx: Gfx,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
    static DONE: Cell<bool> = const { Cell::new(false) };
}

/// A menu is on screen: the main window keeps its caption looking active meanwhile.
pub fn is_open() -> bool { OPEN.with(|o| o.get()) }

fn col(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((c >> 16) & 255) as f32 / 255.0, g: ((c >> 8) & 255) as f32 / 255.0, b: (c & 255) as f32 / 255.0, a }
}
fn wtext(s: &str) -> Vec<u16> { s.encode_utf16().collect() }

fn format(dw: &IDWriteFactory, family: PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32, align: DWRITE_TEXT_ALIGNMENT) -> windows::core::Result<IDWriteTextFormat> {
    unsafe {
        let f = dw.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetTextAlignment(align)?;
        let sign = dw.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
        Ok(f)
    }
}

fn text_width(dw: &IDWriteFactory, f: &IDWriteTextFormat, s: &str) -> f32 {
    if s.is_empty() { return 0.0; }
    unsafe {
        let Ok(l) = dw.CreateTextLayout(&wtext(s), f, 2000.0, 40.0) else { return s.chars().count() as f32 * 7.5 };
        let mut m = DWRITE_TEXT_METRICS::default();
        if l.GetMetrics(&mut m).is_ok() { m.widthIncludingTrailingWhitespace } else { s.chars().count() as f32 * 7.5 }
    }
}

fn register() {
    static DONE_REG: std::sync::Once = std::sync::Once::new();
    DONE_REG.call_once(|| unsafe {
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

/// Shows the menu at screen pixel (x, y) (it flips to stay on the monitor) and returns the picked
/// item's id, or None when it was dismissed.
pub fn track(owner: HWND, x: i32, y: i32, items: Vec<Item>, pal: Palette) -> Option<u32> {
    if items.iter().all(|i| i.kind != Kind::Action) || is_open() { return None; }
    register();
    unsafe {
        let dpi = GetDpiForWindow(owner).max(96) as f32;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let gfx = Gfx {
            label: format(&dw, w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_NORMAL, 14.0, DWRITE_TEXT_ALIGNMENT_LEADING).ok()?,
            small: format(&dw, w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_NORMAL, 12.0, DWRITE_TEXT_ALIGNMENT_TRAILING).ok()?,
            head: format(&dw, w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.0, DWRITE_TEXT_ALIGNMENT_LEADING).ok()?,
            icon: format(&dw, w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 16.0, DWRITE_TEXT_ALIGNMENT_CENTER).ok()?,
            factory, rt: None,
        };
        // width from the widest row: icon column + label + gap + shortcut
        let mut width: f32 = MIN_W;
        let mut short_w = Vec::with_capacity(items.len());
        for it in &items {
            let wl = text_width(&dw, if it.kind == Kind::Header { &gfx.head } else { &gfx.label }, &it.label);
            let ws = text_width(&dw, &gfx.small, it.shortcut);
            short_w.push(ws.ceil());
            width = width.max(52.0 + wl + if ws > 0.0 { 24.0 + ws } else { 0.0 } + 20.0);
        }
        let width = width.min(MAX_W).ceil();
        let mut tops = Vec::with_capacity(items.len());
        let mut h = PAD;
        for it in &items { tops.push(h); h += it.height(); }
        h += PAD;
        let (pw, ph) = ((width * dpi / 96.0).round() as i32, (h * dpi / 96.0).round() as i32);
        // keep it on the monitor's work area: flip up / left when there's no room
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wa = mi.rcWork;
        let px = if x + pw > wa.right { (x - pw).max(wa.left) } else { x };
        let py = if y + ph > wa.bottom { (y - ph).max(wa.top) } else { y };

        STATE.with(|s| *s.borrow_mut() = Some(State { items, tops, short_w, width, hover: None, result: None, pal, dpi, glass: false, tracking: false, gfx }));
        DONE.with(|d| d.set(false));
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        // WS_THICKFRAME (its frame removed in WM_NCCALCSIZE) gives the DWM shadow and rounded corners
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!(""), WS_POPUP | WS_THICKFRAME, px, py, pw, ph, Some(owner), None, Some(hinst.into()), None) else {
            STATE.with(|s| *s.borrow_mut() = None);
            return None;
        };
        let set = |attr: i32, v: u32| DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), &v as *const u32 as _, 4).is_ok();
        set(20, 1); // dark mode
        set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE = round
        let edge = ((MENU_EDGE & 0xFF) << 16) | (MENU_EDGE & 0xFF00) | ((MENU_EDGE >> 16) & 0xFF);
        set(34, edge); // DWMWA_BORDER_COLOR: the 1 px edge
        let glass = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 }).is_ok()
            && set(38, 3); // DWMWA_SYSTEMBACKDROP_TYPE = transient window (acrylic)
        STATE.with(|s| if let Some(st) = s.borrow_mut().as_mut() { st.glass = glass; });
        OPEN.with(|o| o.set(true));
        let _ = SetWindowPos(hwnd, None, px, py, pw, ph, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        let mut msg = MSG::default();
        let mut quit = None;
        while !DONE.with(|d| d.get()) {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                0 => { quit = Some(msg.wParam.0 as i32); break; }
                -1 => break,
                _ => { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
            }
        }
        OPEN.with(|o| o.set(false));
        let _ = DestroyWindow(hwnd);
        let result = STATE.with(|s| s.borrow_mut().take().and_then(|st| st.result));
        if let Some(code) = quit { PostQuitMessage(code); }
        result
    }
}

fn close(result: Option<u32>) {
    STATE.with(|s| if let Ok(mut g) = s.try_borrow_mut() { if let Some(st) = g.as_mut() { if result.is_some() { st.result = result; } } });
    DONE.with(|d| d.set(true));
}

fn hit(st: &State, y_dip: f32) -> Option<usize> {
    (0..st.items.len()).find(|&i| st.items[i].kind == Kind::Action && y_dip >= st.tops[i] && y_dip < st.tops[i] + ITEM_H)
}

fn step(st: &State, from: Option<usize>, dir: isize) -> Option<usize> {
    let n = st.items.len() as isize;
    let mut i = from.map(|i| i as isize).unwrap_or(if dir > 0 { -1 } else { n });
    for _ in 0..n {
        i = (i + dir).rem_euclid(n);
        if st.items[i as usize].kind == Kind::Action { return Some(i as usize); }
    }
    from
}

fn paint(hwnd: HWND, st: &mut State) -> windows::core::Result<()> {
    unsafe {
        if st.gfx.rt.is_none() {
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: if st.glass { D2D1_ALPHA_MODE_PREMULTIPLIED } else { D2D1_ALPHA_MODE_IGNORE },
                },
                dpiX: st.dpi, dpiY: st.dpi, ..Default::default()
            };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let rt = st.gfx.factory.CreateHwndRenderTarget(&props, &hp)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            st.gfx.rt = Some(rt);
        }
        let rt = st.gfx.rt.clone().unwrap();
        let p = st.pal;
        let b = rt.CreateSolidColorBrush(&col(p.text, 1.0), None)?;
        rt.BeginDraw();
        // frosted: premultiplied tint over the acrylic blur; otherwise an opaque raised card
        let tint = if st.glass { let a = 0.80; D2D1_COLOR_F { r: col(MENU_TINT, 1.0).r * a, g: col(MENU_TINT, 1.0).g * a, b: col(MENU_TINT, 1.0).b * a, a } } else { col(0x1C1C1E, 1.0) };
        rt.Clear(Some(&tint));
        let w = st.width;
        for (i, it) in st.items.iter().enumerate() {
            let top = st.tops[i];
            match it.kind {
                Kind::Separator => {
                    b.SetColor(&col(p.line, 1.0));
                    rt.FillRectangle(&D2D_RECT_F { left: 16.0, top: top + 4.0, right: w - 16.0, bottom: top + 5.0 }, &b);
                }
                Kind::Header => {
                    b.SetColor(&col(p.muted, 1.0));
                    let r = D2D_RECT_F { left: 20.0, top: top + 4.0, right: w - 16.0, bottom: top + HEAD_H };
                    rt.DrawText(&wtext(&it.label), &st.gfx.head, &r, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
                Kind::Action => {
                    let hot = st.hover == Some(i);
                    if hot {
                        b.SetColor(&col(p.accent_bg, 1.0));
                        let r = D2D_RECT_F { left: PAD, top, right: w - PAD, bottom: top + ITEM_H };
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: ITEM_H / 2.0, radiusY: ITEM_H / 2.0 }, &b);
                    }
                    let fg = if it.danger { DANGER } else if hot { p.accent_text } else { p.text };
                    let cy = top + ITEM_H / 2.0;
                    if let Some(c) = it.dot {
                        b.SetColor(&col(c, 1.0));
                        rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: 28.0, Y: cy }, radiusX: 5.0, radiusY: 5.0 }, &b);
                    } else if !it.icon.is_empty() {
                        b.SetColor(&col(if it.danger { DANGER } else if hot { p.accent_text } else { p.muted }, 1.0));
                        rt.DrawText(&wtext(it.icon), &st.gfx.icon, &D2D_RECT_F { left: 16.0, top, right: 40.0, bottom: top + ITEM_H }, &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let sw = st.short_w[i];
                    let right = if sw > 0.0 { w - 20.0 - sw - 16.0 } else { w - 20.0 };
                    b.SetColor(&col(fg, 1.0));
                    rt.DrawText(&wtext(&it.label), &st.gfx.label, &D2D_RECT_F { left: 52.0, top, right: right.max(60.0), bottom: top + ITEM_H }, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    if !it.shortcut.is_empty() {
                        b.SetColor(&col(p.muted, 1.0));
                        rt.DrawText(&wtext(it.shortcut), &st.gfx.small, &D2D_RECT_F { left: w - 20.0 - sw - 4.0, top, right: w - 20.0, bottom: top + ITEM_H }, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        }
        if rt.EndDraw(None, None).is_err() { st.gfx.rt = None; }
    }
    Ok(())
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn y_dip(lp: LPARAM, dpi: f32) -> f32 { ((lp.0 >> 16) & 0xFFFF) as i16 as f32 * 96.0 / dpi }

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // the whole window is client area (no visible frame), and it can't be resized
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                with_state(|st| { let _ = paint(hwnd, st); });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                with_state(|st| {
                    if !st.tracking {
                        let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut tme);
                        st.tracking = true;
                    }
                    let h = hit(st, y_dip(lp, st.dpi));
                    if h != st.hover { st.hover = h; let _ = InvalidateRect(Some(hwnd), None, false); }
                });
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                with_state(|st| { st.tracking = false; if st.hover.is_some() { st.hover = None; let _ = InvalidateRect(Some(hwnd), None, false); } });
                LRESULT(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let pick = with_state(|st| hit(st, y_dip(lp, st.dpi)).map(|i| st.items[i].id)).flatten();
                if pick.is_some() { close(pick); }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                let mut pick = None;
                let mut dismiss = false;
                with_state(|st| {
                    let next = match vk {
                        VK_DOWN | VK_TAB => step(st, st.hover, 1),
                        VK_UP => step(st, st.hover, -1),
                        VK_HOME => step(st, None, 1),
                        VK_END => step(st, None, -1),
                        VK_RETURN | VK_SPACE => { pick = st.hover.map(|i| st.items[i].id); st.hover }
                        VK_ESCAPE | VK_MENU | VK_LEFT => { dismiss = true; st.hover }
                        _ => st.hover,
                    };
                    if next != st.hover { st.hover = next; let _ = InvalidateRect(Some(hwnd), None, false); }
                });
                if pick.is_some() || dismiss { close(pick); }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE { close(None); }
                LRESULT(0)
            }
            WM_CANCELMODE | WM_CLOSE => { close(None); LRESULT(0) }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
