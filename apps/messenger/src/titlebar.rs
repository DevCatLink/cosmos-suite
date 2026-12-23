//! Our own pixels in the main window, drawn with Direct2D + DirectWrite: the slim One UI title bar
//! (app icon, title, unread chip, update chip, ⋯, and Windows-style caption buttons) and the skeleton
//! shown until WhatsApp Web has loaded. Everything here is in DIPs; the render target carries the DPI.
//! The WebView2 child window covers everything below the title bar once the page is up.
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::w;
use windows_numerics::Vector2;

use crate::theme::*;

pub const TITLE_H: f32 = 40.0;
const BTN_W: f32 = 46.0;
const MORE_W: f32 = 40.0;
const CHIP_H: f32 = 28.0;
const UPDATE_W: f32 = 148.0;
pub const TITLE: &str = "Cosmos Messenger";

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn contains(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hit { #[default] None, Caption, Min, Max, Close, More, Update }

pub struct Layout { pub close: R, pub max: R, pub min: R, pub more: R, pub update: Option<R> }

pub fn layout(width: f32, update_ready: bool) -> Layout {
    let close = R { x: width - BTN_W, y: 0.0, w: BTN_W, h: TITLE_H };
    let max = R { x: close.x - BTN_W, ..close };
    let min = R { x: max.x - BTN_W, ..close };
    let more = R { x: min.x - 4.0 - MORE_W, y: (TITLE_H - 32.0) / 2.0, w: MORE_W, h: 32.0 };
    let update = update_ready.then(|| R { x: more.x - 8.0 - UPDATE_W, y: (TITLE_H - CHIP_H) / 2.0, w: UPDATE_W, h: CHIP_H });
    Layout { close, max, min, more, update }
}

/// What is under a point of the title bar (DIPs). `None` below it.
pub fn hit(width: f32, update_ready: bool, x: f32, y: f32) -> Hit {
    if !(0.0..TITLE_H).contains(&y) { return Hit::None; }
    let l = layout(width, update_ready);
    if l.close.contains(x, y) { Hit::Close }
    else if l.max.contains(x, y) { Hit::Max }
    else if l.min.contains(x, y) { Hit::Min }
    else if l.more.contains(x, y) { Hit::More }
    else if l.update.is_some_and(|u| u.contains(x, y)) { Hit::Update }
    else { Hit::Caption }
}

pub struct View<'a> {
    /// false in full screen: the page fills the window.
    pub title_bar: bool,
    pub active: bool,
    pub maximized: bool,
    pub unread: u32,
    pub hover: Hit,
    pub pressed: Hit,
    pub update_ready: bool,
    pub sheet_open: bool,
    pub hint: Option<&'a str>,
    /// Until the page is shown: the skeleton with this line of text.
    pub skeleton: Option<&'a str>,
}

pub struct Renderer {
    factory: ID2D1Factory,
    dw: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    fmt_title: IDWriteTextFormat,
    fmt_caption: IDWriteTextFormat,
    fmt_icon: IDWriteTextFormat,
    fmt_chip: IDWriteTextFormat,
    fmt_center: IDWriteTextFormat,
    title_w: f32,
    dpi: f32,
}

pub fn col(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((c >> 16) & 255) as f32 / 255.0, g: ((c >> 8) & 255) as f32 / 255.0, b: (c & 255) as f32 / 255.0, a }
}

pub fn wtext(s: &str) -> Vec<u16> { s.encode_utf16().collect() }

pub fn text_format(dw: &IDWriteFactory, family: windows::core::PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32, align: DWRITE_TEXT_ALIGNMENT) -> windows::core::Result<IDWriteTextFormat> {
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

pub fn text_width(dw: &IDWriteFactory, f: &IDWriteTextFormat, s: &str) -> f32 {
    if s.is_empty() { return 0.0; }
    unsafe {
        let Ok(l) = dw.CreateTextLayout(&wtext(s), f, 4000.0, 40.0) else { return s.chars().count() as f32 * 7.5 };
        let mut m = DWRITE_TEXT_METRICS::default();
        if l.GetMetrics(&mut m).is_ok() { m.widthIncludingTrailingWhitespace } else { s.chars().count() as f32 * 7.5 }
    }
}

/// The app icon as vectors (a green squircle with a white speech bubble), so it is crisp at every scale
/// without loading the .ico into Direct2D. `s` = edge length.
pub fn draw_app_icon(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, x: f32, y: f32, s: f32) {
    unsafe {
        let k = s / 24.0;
        b.SetColor(&col(PAL.accent, 1.0));
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + s, bottom: y + s }, radiusX: 7.0 * k, radiusY: 7.0 * k }, b);
        b.SetColor(&col(0xFFFFFF, 1.0));
        let bubble = D2D_RECT_F { left: x + 4.5 * k, top: y + 5.0 * k, right: x + 19.5 * k, bottom: y + 16.0 * k };
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bubble, radiusX: 4.0 * k, radiusY: 4.0 * k }, b);
        // the tail, bottom right (a few overlapping strokes: no path geometry needed at this size)
        for i in 0..4 {
            let t = i as f32 * 0.9 * k;
            rt.DrawLine(Vector2 { X: x + (12.5 * k) + t, Y: y + 15.0 * k }, Vector2 { X: x + 16.5 * k, Y: y + 19.0 * k }, b, 1.6 * k, None);
        }
        b.SetColor(&col(PAL.accent, 1.0));
        rt.DrawLine(Vector2 { X: x + 8.0 * k, Y: y + 9.0 * k }, Vector2 { X: x + 16.0 * k, Y: y + 9.0 * k }, b, 1.5 * k, None);
        rt.DrawLine(Vector2 { X: x + 8.0 * k, Y: y + 12.2 * k }, Vector2 { X: x + 13.0 * k, Y: y + 12.2 * k }, b, 1.5 * k, None);
    }
}

impl Renderer {
    pub fn new() -> windows::core::Result<Renderer> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = w!("Segoe UI Variable Text");
            let fmt_title = text_format(&dw, text, DWRITE_FONT_WEIGHT_NORMAL, 13.0, DWRITE_TEXT_ALIGNMENT_LEADING)?;
            let title_w = text_width(&dw, &fmt_title, TITLE);
            Ok(Renderer {
                fmt_caption: text_format(&dw, w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 10.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                fmt_icon: text_format(&dw, w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 16.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                fmt_chip: text_format(&dw, text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                fmt_center: text_format(&dw, text, DWRITE_FONT_WEIGHT_NORMAL, 14.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                fmt_title, title_w, factory, dw, rt: None, brush: None, dpi: 96.0,
            })
        }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi as f32;
        if let Some(rt) = &self.rt { unsafe { rt.SetDpi(self.dpi, self.dpi) } }
    }

    pub fn resize(&mut self, hwnd: HWND) {
        if let Some(rt) = &self.rt {
            let mut rc = Default::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut rc);
                if rt.Resize(&D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 }).is_err() { self.rt = None; }
            }
        }
    }

    fn ensure_target(&mut self, hwnd: HWND) -> windows::core::Result<()> {
        if self.rt.is_some() { return Ok(()); }
        unsafe {
            let mut rc = Default::default();
            GetClientRect(hwnd, &mut rc)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: self.dpi, dpiY: self.dpi,
                ..Default::default()
            };
            let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = self.factory.CreateHwndRenderTarget(&props, &hprops)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.brush = Some(rt.CreateSolidColorBrush(&col(0xFFFFFF, 1.0), None)?);
            self.rt = Some(rt);
        }
        Ok(())
    }

    /// Paints the client area (the webview child is clipped out by WS_CLIPCHILDREN). If the graphics
    /// device was lost (driver update, standby), it is painted once more with a new target.
    pub fn paint(&mut self, hwnd: HWND, v: &View) -> windows::core::Result<()> {
        if !self.try_paint(hwnd, v)? { self.try_paint(hwnd, v)?; }
        Ok(())
    }

    /// False: the render target is gone, nothing was painted.
    fn try_paint(&mut self, hwnd: HWND, v: &View) -> windows::core::Result<bool> {
        self.ensure_target(hwnd)?;
        let (Some(rt), Some(b)) = (self.rt.clone(), self.brush.clone()) else { return Ok(true) };
        let p = PAL;
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&col(p.bg, 1.0)));
            let size = rt.GetSize();
            let fill = |r: &R, c: u32, radius: f32| {
                b.SetColor(&col(c, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b);
            };
            let text = |s: &str, f: &IDWriteTextFormat, r: &R, c: u32| {
                b.SetColor(&col(c, 1.0));
                rt.DrawText(&wtext(s), f, &r.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            };

            if v.title_bar {
                let l = layout(size.width, v.update_ready);
                let fg = if v.active { p.text } else { p.muted };
                draw_app_icon(&rt, &b, 12.0, (TITLE_H - 18.0) / 2.0, 18.0);
                let title_r = R { x: 40.0, y: 0.0, w: self.title_w + 4.0, h: TITLE_H };
                text(TITLE, &self.fmt_title, &title_r, fg);
                let mut left_end = title_r.x + title_r.w;
                // unread chip: count from the page title, never the messages
                if v.unread > 0 {
                    let label = if v.unread > 999 { "999+".to_string() } else { v.unread.to_string() };
                    let w = (text_width(&self.dw, &self.fmt_chip, &label) + 14.0).max(22.0);
                    let r = R { x: left_end + 6.0, y: (TITLE_H - 22.0) / 2.0, w, h: 22.0 };
                    fill(&r, p.accent, r.h / 2.0);
                    text(&label, &self.fmt_chip, &r, p.on_accent);
                    left_end = r.x + r.w;
                }
                // a short hint ("Opened … in your browser", "Zoom 110 %") in the free middle of the bar
                let right_start = l.update.map(|u| u.x).unwrap_or(l.more.x);
                if let Some(h) = v.hint {
                    let w = (text_width(&self.dw, &self.fmt_center, h) + 32.0).min(right_start - left_end - 32.0);
                    if w > 80.0 {
                        let cx = ((left_end + right_start) / 2.0).clamp(left_end + 16.0 + w / 2.0, right_start - 16.0 - w / 2.0);
                        let r = R { x: cx - w / 2.0, y: (TITLE_H - CHIP_H) / 2.0, w, h: CHIP_H };
                        fill(&r, p.item, r.h / 2.0);
                        text(h, &self.fmt_center, &R { x: r.x + 16.0, w: r.w - 32.0, ..r }, p.text);
                    }
                }
                if let Some(u) = l.update {
                    let hot = v.hover == Hit::Update;
                    fill(&u, if hot { p.accent } else { p.accent_bg }, u.h / 2.0);
                    text("Restart to update", &self.fmt_chip, &u, if hot { p.on_accent } else { p.accent_text });
                }
                let more_bg = if v.sheet_open { Some(p.accent_bg) } else if v.hover == Hit::More { Some(p.hover) } else { None };
                if let Some(c) = more_bg { fill(&l.more, c, l.more.h / 2.0); }
                text("\u{E712}", &self.fmt_icon, &l.more, if v.sheet_open { p.accent_text } else { fg });
                // caption buttons, Windows 11 metrics (46 px wide, 10 px glyphs, red close)
                for (r, hit, glyph) in [(l.min, Hit::Min, "\u{E921}"), (l.max, Hit::Max, if v.maximized { "\u{E923}" } else { "\u{E922}" }), (l.close, Hit::Close, "\u{E8BB}")] {
                    let hot = v.hover == hit;
                    let down = v.pressed == hit && hot;
                    let mut c = fg;
                    if hit == Hit::Close && hot {
                        b.SetColor(&col(if down { CLOSE_PRESSED } else { CLOSE_HOVER }, 1.0));
                        rt.FillRectangle(&r.d2d(), &b);
                        c = 0xFFFFFF;
                    } else if hot {
                        b.SetColor(&col(if down { p.item } else { p.hover }, 1.0));
                        rt.FillRectangle(&r.d2d(), &b);
                    }
                    text(glyph, &self.fmt_caption, &r, c);
                }
            }

            if let Some(msg) = v.skeleton {
                self.skeleton(&rt, &b, size, if v.title_bar { TITLE_H } else { 0.0 }, msg);
            }
            if rt.EndDraw(None, None).is_err() { self.rt = None; self.brush = None; return Ok(false); }
        }
        Ok(true)
    }

    /// A calm stand-in for WhatsApp Web's two panes (chat list on the left) while the page loads. Static:
    /// no animation, so the CPU stays idle if the network is slow.
    fn skeleton(&self, rt: &ID2D1HwndRenderTarget, b: &ID2D1SolidColorBrush, size: D2D_SIZE_F, top: f32, msg: &str) {
        let p = PAL;
        unsafe {
            let fill = |r: D2D_RECT_F, c: u32, radius: f32| {
                b.SetColor(&col(c, 1.0));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, b);
            };
            let lw = (size.width * 0.32).clamp(300.0, 440.0).min(size.width);
            fill(D2D_RECT_F { left: 0.0, top, right: lw, bottom: top + 60.0 }, p.card, 0.0);
            b.SetColor(&col(p.line, 1.0));
            rt.FillRectangle(&D2D_RECT_F { left: lw, top, right: lw + 1.0, bottom: size.height }, b);
            let mut y = top + 72.0;
            let mut i = 0;
            while y + 56.0 < size.height && i < 12 {
                b.SetColor(&col(p.item, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: 40.0, Y: y + 28.0 }, radiusX: 24.0, radiusY: 24.0 }, b);
                let w1 = (lw - 76.0 - 56.0 - (i % 3) as f32 * 28.0).max(40.0);
                fill(D2D_RECT_F { left: 76.0, top: y + 16.0, right: 76.0 + w1, bottom: y + 26.0 }, p.item, 5.0);
                fill(D2D_RECT_F { left: 76.0, top: y + 34.0, right: 76.0 + w1 * 0.6, bottom: y + 42.0 }, p.card, 4.0);
                y += 72.0;
                i += 1;
            }
            if size.width - lw > 220.0 {
                let cx = lw + (size.width - lw) / 2.0;
                let cy = top + (size.height - top) / 2.0;
                draw_app_icon(rt, b, cx - 32.0, cy - 72.0, 64.0);
                b.SetColor(&col(p.muted, 1.0));
                rt.DrawText(&wtext(msg), &self.fmt_center, &D2D_RECT_F { left: lw + 16.0, top: cy + 8.0, right: size.width - 16.0, bottom: cy + 40.0 }, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
}
