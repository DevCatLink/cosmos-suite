//! The small panel in the corner while the agent works in other programs: what it is doing, its questions, and Stop.
//! It never takes the focus, so the program the agent works in stays in front.
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};
use windows_numerics::Vector2;

use crate::draw::{col, format, text_width, wtext};
use crate::theme::Palette;

const CLASS: PCWSTR = w!("GalaxyStudio.ChatAgent");
/// To the main window: button number (wParam) of question lParam was pressed.
pub const WM_PRESS: u32 = WM_APP + 3;
const W: f32 = 400.0;
const PAD: f32 = 20.0;
const BTN: f32 = 40.0;
/// Highest text of a question, in DIPs. A longer one has to be read in the window.
const MAX_DETAIL: f32 = 240.0;
/// A question that has just appeared under the mouse isn't answered by a click meant for something else.
const SETTLE: Duration = Duration::from_millis(500);

#[derive(Clone, PartialEq, Debug)]
pub enum Show { Step { text: String, progress: Option<f32> }, Ask { id: u64, title: String, detail: String }, Done { text: String } }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Press {
    Allow(u64), Deny(u64), Stop, Open, Close,
    // of the small window (`ask.rs`): a question was typed, it lost the focus, show the whole chat, start afresh, copy the answer
    Sent, Left, Full, New, Copy,
}
impl Press {
    pub fn raw(self) -> (usize, isize) { match self { Press::Allow(i) => (1, i as _), Press::Deny(i) => (3, i as _), Press::Stop => (4, 0), Press::Open => (5, 0), Press::Close => (6, 0), Press::Sent => (7, 0), Press::Left => (8, 0), Press::Full => (9, 0), Press::New => (10, 0), Press::Copy => (11, 0) } }
    pub fn from(w: WPARAM, l: LPARAM) -> Option<Press> { let i = l.0 as u64; Some(match w.0 { 1 => Press::Allow(i), 3 => Press::Deny(i), 4 => Press::Stop, 5 => Press::Open, 6 => Press::Close, 7 => Press::Sent, 8 => Press::Left, 9 => Press::Full, 10 => Press::New, 11 => Press::Copy, _ => return None }) }
}

struct Button { x: f32, y: f32, w: f32, label: String, press: Press, main: bool }

struct Face {
    owner: isize,
    show: Show,
    pal: Palette,
    buttons: Vec<Button>,
    title: Option<IDWriteTextLayout>,
    detail: Option<(f32, f32, IDWriteTextLayout)>,
    hover: Option<usize>,
    pressed: Option<usize>,
    since: Instant,
    factory: ID2D1Factory,
    dw: IDWriteFactory,
    head: IDWriteTextFormat,
    body: IDWriteTextFormat,
    label: IDWriteTextFormat,
    rt: Option<ID2D1HwndRenderTarget>,
}

pub struct Panel { hwnd: HWND }

fn face(h: HWND) -> *mut Face { unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Face } }

impl Face {
    fn new(owner: HWND, pal: Palette) -> windows::core::Result<Face> {
        unsafe {
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wrap = |f: IDWriteTextFormat| -> windows::core::Result<IDWriteTextFormat> { f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?; f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?; Ok(f) };
            Ok(Face {
                owner: owner.0 as isize, show: Show::Step { text: String::new(), progress: None }, pal, buttons: vec![], title: None, detail: None, hover: None, pressed: None, since: Instant::now(),
                factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                head: wrap(format(&dw, w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 16.0, DWRITE_TEXT_ALIGNMENT_LEADING)?)?,
                body: wrap(format(&dw, w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_NORMAL, 14.0, DWRITE_TEXT_ALIGNMENT_LEADING)?)?,
                label: format(&dw, w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                dw, rt: None,
            })
        }
    }

    fn text(&self, s: &str, f: &IDWriteTextFormat, w: f32) -> Option<(IDWriteTextLayout, f32)> {
        unsafe {
            let l = self.dw.CreateTextLayout(&wtext(s), f, w, 10_000.0).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok()?;
            Some((l, m.height))
        }
    }

    /// Lays everything out and gives the height it needs.
    fn layout(&mut self) -> f32 {
        let inner = W - 2.0 * PAD;
        let (title, detail, mut buttons): (String, String, Vec<(&str, Press, bool)>) = match &self.show {
            Show::Step { text, .. } => ("Cosmos AI is working".into(), text.clone(), vec![("Open", Press::Open, false), ("Stop", Press::Stop, true)]),
            Show::Done { text } => ("Cosmos AI is finished".into(), text.chars().take(280).collect(), vec![("Close", Press::Close, false), ("Open", Press::Open, true)]),
            Show::Ask { id, title, detail } => (title.clone(), detail.clone(), vec![("Stop", Press::Stop, false), ("Don't allow", Press::Deny(*id), false), ("Allow", Press::Allow(*id), true)]),
        };
        let mut y = PAD;
        self.title = self.text(&title, &self.head, inner).map(|(l, h)| { y += h + 6.0; l });
        let mut cut = false;
        self.detail = self.text(&detail, &self.body, inner).map(|(l, h)| {
            cut = h > MAX_DETAIL;
            let h = h.min(MAX_DETAIL);
            unsafe { let _ = l.SetMaxHeight(h); }
            let at = y;
            y += h + 16.0;
            (at, h, l)
        });
        // nobody should allow something they can't read to the end
        if cut && let Show::Ask { .. } = self.show { buttons.pop(); buttons.push(("Read all of it", Press::Open, true)); }
        self.buttons.clear();
        let gap = 8.0;
        let n = buttons.len() as f32;
        let mut widths: Vec<f32> = buttons.iter().map(|b| text_width(&self.dw, &self.label, b.0) + 28.0).collect();
        let spare = (inner - gap * (n - 1.0) - widths.iter().sum::<f32>()) / n;
        let mut x = PAD;
        for ((label, press, main), w) in buttons.into_iter().zip(widths.iter_mut()) {
            *w += spare;
            self.buttons.push(Button { x, y, w: *w, label: label.into(), press, main });
            x += *w + gap;
        }
        y + BTN + PAD
    }

    fn paint(&mut self, h: HWND) -> windows::core::Result<()> {
        unsafe {
            let dpi = GetDpiForWindow(h).max(96) as f32;
            let mut rc = RECT::default();
            GetClientRect(h, &mut rc)?;
            if self.rt.is_none() {
                let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, ..Default::default() };
                let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: h, pixelSize: D2D_SIZE_U { width: rc.right.max(1) as u32, height: rc.bottom.max(1) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
                let rt = self.factory.CreateHwndRenderTarget(&props, &hp)?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                self.rt = Some(rt);
            }
            let Some(rt) = self.rt.clone() else { return Ok(()) };
            let p = self.pal;
            rt.SetDpi(dpi, dpi);
            let b = rt.CreateSolidColorBrush(&col(p.text, 1.0), None)?;
            rt.BeginDraw();
            rt.Clear(Some(&col(p.card, 1.0)));
            if let Some(t) = &self.title { rt.DrawTextLayout(Vector2 { X: PAD, Y: PAD }, t, &b, D2D1_DRAW_TEXT_OPTIONS_NONE); }
            if let Some((y, hh, t)) = &self.detail {
                b.SetColor(&col(p.muted, 1.0));
                rt.PushAxisAlignedClip(&D2D_RECT_F { left: PAD, top: *y, right: W - PAD, bottom: y + hh }, D2D1_ANTIALIAS_MODE_ALIASED);
                rt.DrawTextLayout(Vector2 { X: PAD, Y: *y }, t, &b, D2D1_DRAW_TEXT_OPTIONS_NONE);
                rt.PopAxisAlignedClip();
            }
            for (i, n) in self.buttons.iter().enumerate() {
                let hot = self.hover == Some(i);
                let r = D2D_RECT_F { left: n.x, top: n.y, right: n.x + n.w, bottom: n.y + BTN };
                b.SetColor(&col(if n.main { p.accent } else if hot { p.hover } else { p.item }, if n.main && hot { 0.88 } else { 1.0 }));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: BTN / 2.0, radiusY: BTN / 2.0 }, &b);
                b.SetColor(&col(if n.main { p.on_accent } else { p.text }, 1.0));
                let inner = D2D_RECT_F { left: r.left + 12.0, right: r.right - 12.0, ..r };
                rt.DrawText(&wtext(&n.label), &self.label, &inner, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if rt.EndDraw(None, None).is_err() { self.rt = None; }
        }
        Ok(())
    }

    fn hit(&self, h: HWND, lp: LPARAM) -> Option<usize> {
        let s = unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0;
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s);
        self.buttons.iter().position(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + BTN)
    }
}

impl Panel {
    pub fn new(owner: HWND) -> Option<Panel> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc); // a second time it exists already
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, w!("Cosmos AI is working"), WS_POPUP, 0, 0, 10, 10, None, None, Some(inst.into()), None).ok()?;
            let f = Face::new(owner, crate::theme::PALETTES[2]).ok()?;
            SetWindowLongPtrW(h, GWLP_USERDATA, Box::into_raw(Box::new(f)) as isize);
            for (a, v) in [(33, 2u32), (20, 1)] { let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(a), &v as *const u32 as _, 4); } // round corners, dark frame
            Some(Panel { hwnd: h })
        }
    }

    pub fn visible(&self) -> bool { unsafe { IsWindowVisible(self.hwnd) }.as_bool() }
    pub fn hide(&self) { unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); } }

    pub fn show(&mut self, s: Show, pal: &Palette) {
        unsafe {
            let f = &mut *face(self.hwnd);
            // the progress is only drawn in the Now Bar
            let same = match (&f.show, &s) { (Show::Step { text: a, .. }, Show::Step { text: b, .. }) => a == b, (a, b) => a == b };
            if same && self.visible() { return; }
            if matches!(s, Show::Ask { .. }) || std::mem::discriminant(&f.show) != std::mem::discriminant(&s) { f.since = Instant::now(); }
            (f.show, f.pal, f.hover, f.pressed) = (s, *pal, None, None);
            let high = f.layout();
            // on the monitor the user is working on
            let m = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(m, &mut mi);
            let r = mi.rcWork;
            // first there, so that the scale is that monitor's
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            let k = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0;
            let (w, h, gap) = ((W * k).round() as i32, (high * k).round() as i32, (16.0 * k) as i32);
            f.rt = None;
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.right - w - gap, (r.bottom - h - gap).max(r.top), w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.hwnd); } }
}

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let p = face(h);
        if p.is_null() { return DefWindowProcW(h, m, wp, lp); }
        let f = &mut *p;
        match m {
            WM_PAINT => { let mut ps = PAINTSTRUCT::default(); BeginPaint(h, &mut ps); let _ = f.paint(h); let _ = EndPaint(h, &ps); LRESULT(0) }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let n = f.hit(h, lp);
                if n != f.hover { f.hover = n; let _ = InvalidateRect(Some(h), None, false); }
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => { f.hover = None; let _ = InvalidateRect(Some(h), None, false); LRESULT(0) }
            WM_LBUTTONDOWN => { f.pressed = if f.since.elapsed() > SETTLE { f.hit(h, lp) } else { None }; LRESULT(0) }
            WM_LBUTTONUP => {
                if let (Some(a), Some(b)) = (f.pressed.take(), f.hit(h, lp)) && a == b {
                    let (w, l) = f.buttons[a].press.raw();
                    let _ = PostMessageW(Some(HWND(f.owner as _)), WM_PRESS, WPARAM(w), LPARAM(l));
                }
                LRESULT(0)
            }
            WM_NCDESTROY => { SetWindowLongPtrW(h, GWLP_USERDATA, 0); drop(Box::from_raw(p)); DefWindowProcW(h, m, wp, lp) }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}
