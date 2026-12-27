//! The tab strip and the rest of the window's own pixels (split divider, empty state, loading labels),
//! drawn with Direct2D + DirectWrite: anti-aliased One UI pills, Segoe UI text, no per-frame allocations
//! beyond a few text layouts. Everything here is in DIPs; the render target carries the window DPI.
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, w};
use windows_numerics::Vector2;

use crate::app::Page;
use crate::draw::{col, wtext};
use crate::events::TabId;
use crate::theme::Palette;

// One UI spacing scale: 40 px pills (touch targets), 8 px gaps and margins.
pub const STRIP_H: f32 = 56.0;
const PILL_Y: f32 = 8.0;
const PILL_H: f32 = 40.0;
const GAP: f32 = 8.0;
const PICK_W: f32 = 28.0;
/// The local AI's button with its name (only the icon in narrow windows).
const AGENT_W: f32 = 112.0;
pub const DIVIDER_W: f32 = 8.0;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn contains(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
    fn center(&self) -> (f32, f32) { (self.x + self.w / 2.0, self.y + self.h / 2.0) }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Hit { #[default] None, Tab(TabId), TabClose(TabId), Plus, Pick, Agent, Split, Gear, Divider, EmptyAccount(u64), Toast, Strip }

pub struct StripLayout {
    pub tabs: Vec<(TabId, R)>,
    pub plus: R,
    pub pick: R,
    pub agent: R,
    pub split: R,
    pub gear: R,
    pub tabs_right: f32,
    /// How far the tabs can scroll (0 = they all fit).
    pub max_scroll: f32,
}

impl StripLayout {
    /// The scroll position that brings tab `id` fully into view, moving as little as possible.
    pub fn scroll_to(&self, id: TabId, scroll: f32) -> f32 {
        let scroll = scroll.clamp(0.0, self.max_scroll);
        let Some((_, r)) = self.tabs.iter().find(|(t, _)| *t == id) else { return scroll };
        let by = if r.x < GAP { r.x - GAP } else { (r.x + r.w - self.tabs_right).max(0.0) };
        (scroll + by).clamp(0.0, self.max_scroll)
    }
}

pub fn compact(r: &R) -> bool { r.w < 104.0 }
/// The tab's close button: a 28 px circle at the right end of the pill.
pub fn close_rect(r: &R) -> R {
    let d = 28.0;
    R { x: r.x + r.w - d - (PILL_H - d) / 2.0, y: r.y + (PILL_H - d) / 2.0, w: d, h: d }
}

/// `scroll`: how far the tabs are scrolled to the left when there are more than fit.
pub fn layout(width: f32, tabs: &[TabId], scroll: f32) -> StripLayout {
    let gear = R { x: width - GAP - PILL_H, y: PILL_Y, w: PILL_H, h: PILL_H };
    let split = R { x: gear.x - GAP - PILL_H, ..gear };
    let aw = if width >= 720.0 { AGENT_W } else { PILL_H };
    let agent = R { x: split.x - GAP - aw, w: aw, ..gear };
    // "+" and the account chevron are one split pill right after the tabs
    let buttons_w = PILL_H + PICK_W + GAP;
    let avail = (agent.x - GAP * 2.0 - GAP - buttons_w).max(0.0);
    let n = tabs.len().max(1) as f32;
    let tw = (avail / n - GAP).clamp(48.0, 240.0);
    let end = GAP + tabs.len() as f32 * (tw + GAP);
    // When there are more tabs than fit, the buttons stay reachable and the tabs scroll under them.
    let bx = end.min(GAP + avail + GAP);
    let max_scroll = (end - bx).max(0.0);
    let mut x = GAP - scroll.clamp(0.0, max_scroll);
    let mut out = Vec::with_capacity(tabs.len());
    for &id in tabs {
        out.push((id, R { x, y: PILL_Y, w: tw, h: PILL_H }));
        x += tw + GAP;
    }
    let plus = R { x: bx, y: PILL_Y, w: PILL_H, h: PILL_H };
    let pick = R { x: plus.x + PILL_H, y: PILL_Y, w: PICK_W, h: PILL_H };
    StripLayout { tabs: out, plus, pick, agent, split, gear, tabs_right: bx - GAP, max_scroll }
}

/// Buttons in the empty state ("no tabs"): one per account, centred.
pub fn empty_buttons(width: f32, height: f32, accounts: &[(u64, String, u32)]) -> Vec<(u64, R)> {
    let widths: Vec<f32> = accounts.iter().map(|(_, n, _)| (72.0 + n.chars().count() as f32 * 8.2).min(260.0)).collect();
    let total: f32 = widths.iter().sum::<f32>() + 12.0 * (widths.len().saturating_sub(1)) as f32;
    let mut x = ((width - total) / 2.0).max(16.0);
    let y = STRIP_H + (height - STRIP_H) / 2.0 + 24.0;
    accounts.iter().zip(widths).map(|((id, _, _), w)| { let r = R { x, y, w, h: 44.0 }; x += w + 12.0; (*id, r) }).collect()
}

/// `account` is empty with a single account: the name would just repeat on every tab.
pub struct TabView { pub id: TabId, pub account: String, pub color: u32, pub title: String, pub loading: bool, pub focused: bool, pub visible: bool, pub sleeping: bool, pub discarded: bool }

pub struct View<'a> {
    pub pal: &'a Palette,
    pub tabs: Vec<TabView>,
    pub layout: StripLayout,
    pub hover: Hit,
    pub dragging: Option<TabId>,
    pub split_on: bool,
    pub page: Page,
    pub empty: Option<Vec<(u64, String, u32, R)>>,
    pub panes: Vec<(R, String)>,
    pub divider: Option<R>,
    pub toast: Option<&'a str>,
    /// The toast can be clicked (e.g. "Saved … · Show").
    pub toast_action: bool,
}

pub struct Renderer {
    factory: ID2D1Factory,
    dw: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    fmt_tab: IDWriteTextFormat,
    fmt_icon: IDWriteTextFormat,
    fmt_center: IDWriteTextFormat,
    fmt_big: IDWriteTextFormat,
    dpi: f32,
    /// Where the toast was last drawn (DIPs), for clicks on it.
    pub toast_rect: Option<R>,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Renderer> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mk = |family: windows::core::PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32, center: bool| -> windows::core::Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetTextAlignment(if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING })?;
                let sign = dw.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
                Ok(f)
            };
            Ok(Renderer {
                fmt_tab: mk(w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_NORMAL, 13.5, false)?,
                fmt_icon: mk(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 15.0, true)?,
                fmt_center: mk(w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0, true)?,
                fmt_big: mk(w!("Segoe UI Variable Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 28.0, true)?,
                factory,
                dw,
                rt: None,
                brush: None,
                dpi: 96.0,
                toast_rect: None,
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
                dpiX: self.dpi,
                dpiY: self.dpi,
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

    /// Paints the whole client area (webview child windows are clipped out by WS_CLIPCHILDREN).
    /// Ok(false): the graphics device was lost (standby, driver update), nothing is on screen; paint again.
    pub fn paint(&mut self, hwnd: HWND, v: &View) -> windows::core::Result<bool> {
        self.ensure_target(hwnd)?;
        let rt = self.rt.clone().unwrap();
        let b = self.brush.clone().unwrap();
        let p = v.pal;
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&col(p.bg, 1.0)));
            let fill = |r: &R, c: u32, a: f32, radius: f32| {
                b.SetColor(&col(c, a));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b);
            };
            let stroke = |r: &R, c: u32, a: f32, radius: f32, width: f32| {
                b.SetColor(&col(c, a));
                let i = width / 2.0;
                let rr = D2D_RECT_F { left: r.x + i, top: r.y + i, right: r.x + r.w - i, bottom: r.y + r.h - i };
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rr, radiusX: radius - i, radiusY: radius - i }, &b, width, None);
            };
            let icon = |r: &R, glyph: &str, c: u32| {
                b.SetColor(&col(c, 1.0));
                rt.DrawText(&wtext(glyph), &self.fmt_icon, &r.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            };

            // Tabs: pill per tab, account dot + account name (in its colour) + page title.
            let tabs_clip = D2D_RECT_F { left: 0.0, top: 0.0, right: v.layout.tabs_right.max(0.0), bottom: STRIP_H };
            rt.PushAxisAlignedClip(&tabs_clip, D2D1_ANTIALIAS_MODE_ALIASED);
            for (tv, (_, r)) in v.tabs.iter().zip(v.layout.tabs.iter()) {
                let hovered = matches!(v.hover, Hit::Tab(id) | Hit::TabClose(id) if id == tv.id);
                let bgc = if tv.focused || v.dragging == Some(tv.id) { p.item } else if hovered { p.hover } else { p.card };
                fill(r, bgc, 1.0, PILL_H / 2.0);
                if tv.focused && v.page == Page::None { stroke(r, tv.color, 0.95, PILL_H / 2.0, 1.5); }
                else if tv.visible && v.page == Page::None { stroke(r, tv.color, 0.45, PILL_H / 2.0, 1.0); }
                let show_close = tv.focused || hovered;
                let (cx, cy) = (if compact(r) && !show_close { r.x + r.w / 2.0 } else { r.x + 20.0 }, r.y + r.h / 2.0);
                // Dot: filled = live, dimmed = sleeping, dim ring = discarded (reloads when opened), ring = loading.
                b.SetColor(&col(tv.color, if tv.sleeping || tv.discarded { 0.45 } else { 1.0 }));
                let dot = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 4.5, radiusY: 4.5 };
                if tv.loading || tv.discarded { rt.DrawEllipse(&dot, &b, 1.6, None); } else { rt.FillEllipse(&dot, &b); }
                if !compact(r) {
                    let tx = r.x + 34.0;
                    let right = if show_close { close_rect(r).x - 4.0 } else { r.x + r.w - 16.0 };
                    let title = if tv.title.is_empty() { "New chat" } else { tv.title.as_str() };
                    let text = wtext(&if tv.account.is_empty() { title.to_string() } else { format!("{}  {}", tv.account, title) });
                    if let Ok(layout) = self.dw.CreateTextLayout(&text, &self.fmt_tab, (right - tx).max(1.0), PILL_H) {
                        let name_len = tv.account.encode_utf16().count() as u32;
                        let name_range = DWRITE_TEXT_RANGE { startPosition: 0, length: name_len };
                        let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, name_range);
                        let dim = if tv.discarded && !tv.focused { 0.55 } else { 1.0 };
                        if name_len > 0
                            && let Ok(nb) = rt.CreateSolidColorBrush(&col(tv.color, dim), None)
                                && let Ok(unk) = nb.cast::<windows::core::IUnknown>() { let _ = layout.SetDrawingEffect(&unk, name_range); }
                        b.SetColor(&col(if tv.focused { p.text } else { p.muted }, dim));
                        rt.DrawTextLayout(Vector2 { X: tx, Y: r.y }, &layout, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
                if show_close {
                    let c = close_rect(r);
                    if v.hover == Hit::TabClose(tv.id) { fill(&c, p.hover, 1.0, c.h / 2.0); }
                    let (x0, y0) = c.center();
                    b.SetColor(&col(p.text, 0.9));
                    let k = 4.5;
                    rt.DrawLine(Vector2 { X: x0 - k, Y: y0 - k }, Vector2 { X: x0 + k, Y: y0 + k }, &b, 1.4, None);
                    rt.DrawLine(Vector2 { X: x0 + k, Y: y0 - k }, Vector2 { X: x0 - k, Y: y0 + k }, &b, 1.4, None);
                }
            }
            rt.PopAxisAlignedClip();

            // New tab (+) and the account chevron: one split pill, each half lights up on hover.
            let l = &v.layout;
            let both = R { w: l.plus.w + l.pick.w, ..l.plus };
            fill(&both, p.card, 1.0, PILL_H / 2.0);
            if v.hover == Hit::Plus || v.hover == Hit::Pick {
                let half = if v.hover == Hit::Plus { l.plus } else { l.pick };
                rt.PushAxisAlignedClip(&half.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
                fill(&both, p.hover, 1.0, PILL_H / 2.0);
                rt.PopAxisAlignedClip();
            }
            b.SetColor(&col(p.line, 1.0));
            rt.FillRectangle(&D2D_RECT_F { left: l.pick.x, top: l.pick.y + 10.0, right: l.pick.x + 1.0, bottom: l.pick.y + l.pick.h - 10.0 }, &b);
            icon(&l.plus, "\u{E710}", p.text);
            icon(&R { x: l.pick.x - 2.0, y: l.pick.y + 1.0, ..l.pick }, "\u{E70D}", p.muted);

            // The local AI.
            let on = v.page == Page::Agent;
            fill(&l.agent, if on { p.accent_bg } else if v.hover == Hit::Agent { p.hover } else { p.card }, 1.0, PILL_H / 2.0);
            let fg = if on { p.accent_text } else { p.text };
            icon(&R { w: PILL_H, x: l.agent.x + if l.agent.w > PILL_H { 6.0 } else { 0.0 }, ..l.agent }, "\u{E99A}", fg);
            if l.agent.w > PILL_H {
                b.SetColor(&col(fg, 1.0));
                let tr = R { x: l.agent.x + 42.0, w: l.agent.w - 50.0, ..l.agent };
                rt.DrawText(&wtext("Local AI"), &self.fmt_tab, &tr.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }

            // Split view toggle (drawn: a rounded frame with a divider) and Settings.
            let sbg = if v.split_on { p.accent_bg } else if v.hover == Hit::Split { p.hover } else { p.card };
            fill(&l.split, sbg, 1.0, PILL_H / 2.0);
            let (sx, sy) = l.split.center();
            let fg = if v.split_on { p.accent_text } else { p.text };
            let frame = R { x: sx - 8.0, y: sy - 6.0, w: 16.0, h: 12.0 };
            stroke(&frame, fg, 1.0, 2.5, 1.3);
            b.SetColor(&col(fg, 1.0));
            rt.DrawLine(Vector2 { X: sx, Y: sy - 6.0 }, Vector2 { X: sx, Y: sy + 6.0 }, &b, 1.3, None);
            let gbg = if v.page == Page::Settings { p.accent_bg } else if v.hover == Hit::Gear { p.hover } else { p.card };
            fill(&l.gear, gbg, 1.0, PILL_H / 2.0);
            icon(&l.gear, "\u{E713}", if v.page == Page::Settings { p.accent_text } else { p.text });

            // Toast: a measured accent pill over the right end of the strip (never under the buttons).
            self.toast_rect = None;
            if let Some(t) = v.toast {
                let text = wtext(t);
                let mut tw = t.chars().count() as f32 * 7.4;
                if let Ok(lay) = self.dw.CreateTextLayout(&text, &self.fmt_center, 2000.0, PILL_H) {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    if lay.GetMetrics(&mut m).is_ok() { tw = m.widthIncludingTrailingWhitespace; }
                }
                let maxw = (l.agent.x - GAP * 2.0 - GAP).max(80.0);
                let w = (tw + 32.0).min(maxw);
                let r = R { x: (l.agent.x - GAP - w).max(GAP), y: PILL_Y + 4.0, w, h: PILL_H - 8.0 };
                fill(&r, if v.hover == Hit::Toast && v.toast_action { p.accent } else { p.accent_bg }, 1.0, r.h / 2.0);
                b.SetColor(&col(if v.hover == Hit::Toast && v.toast_action { p.on_accent } else { p.accent_text }, 1.0));
                let tr = R { x: r.x + 16.0, w: r.w - 32.0, ..r };
                rt.DrawText(&text, &self.fmt_center, &tr.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                self.toast_rect = Some(r);
            }

            // Content area: what shows until a page's webview covers it.
            for (r, label) in &v.panes {
                b.SetColor(&col(p.muted, 1.0));
                rt.DrawText(&wtext(label), &self.fmt_center, &r.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            if let Some(d) = v.divider {
                let hot = matches!(v.hover, Hit::Divider);
                let (cx, cy) = d.center();
                let grip = R { x: cx - 2.0, y: cy - 22.0, w: 4.0, h: 44.0 };
                fill(&grip, if hot { p.accent } else { p.line }, 1.0, 2.0);
            }
            if let Some(btns) = &v.empty {
                let size = rt.GetSize();
                let mid = STRIP_H + (size.height - STRIP_H) / 2.0;
                b.SetColor(&col(p.text, 1.0));
                rt.DrawText(&wtext("No tabs open"), &self.fmt_big, &D2D_RECT_F { left: 0.0, top: mid - 64.0, right: size.width, bottom: mid - 24.0 }, &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                b.SetColor(&col(p.muted, 1.0));
                let _ = self.fmt_tab.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                rt.DrawText(&wtext("Open claude.ai with one of your accounts  ·  Ctrl+T, or ask the local AI  ·  Ctrl+Shift+A"), &self.fmt_tab, &D2D_RECT_F { left: 0.0, top: mid - 20.0, right: size.width, bottom: mid + 8.0 }, &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                let _ = self.fmt_tab.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                for (id, name, color, r) in btns {
                    let hot = v.hover == Hit::EmptyAccount(*id);
                    fill(r, if hot { p.hover } else { p.card }, 1.0, r.h / 2.0);
                    b.SetColor(&col(*color, 1.0));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.x + 24.0, Y: r.y + r.h / 2.0 }, radiusX: 5.0, radiusY: 5.0 }, &b);
                    b.SetColor(&col(p.text, 1.0));
                    let tr = R { x: r.x + 36.0, w: r.w - 48.0, ..*r };
                    rt.DrawText(&wtext(name), &self.fmt_center, &tr.d2d(), &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                }
            }
            if rt.EndDraw(None, None).is_err() { self.rt = None; self.brush = None; return Ok(false); }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_tabs_fit_without_scrolling() {
        let l = layout(1180.0, &[1, 2, 3], 50.0);
        assert_eq!(l.max_scroll, 0.0);
        assert_eq!(l.tabs[0].1.x, GAP);
        assert_eq!(l.plus.x, l.tabs[2].1.x + l.tabs[2].1.w + GAP);
    }

    #[test]
    fn every_tab_can_be_brought_into_view() {
        for width in [520.0, 768.0, 1180.0, 1536.0, 2560.0] {
            for n in [1u64, 5, 12, 30, 80] {
                let ids: Vec<TabId> = (1..=n).collect();
                let mut scroll = 0.0;
                for &id in ids.iter().chain(ids.iter().rev()) {
                    scroll = layout(width, &ids, scroll).scroll_to(id, scroll);
                    let l = layout(width, &ids, scroll);
                    let r = l.tabs[id as usize - 1].1;
                    assert!(r.x >= GAP - 0.01 && r.x + r.w <= l.tabs_right + 0.01, "width {width}, {n} tabs, tab {id}");
                    assert!(l.pick.x + l.pick.w <= l.agent.x, "buttons overlap at width {width}, {n} tabs");
                }
            }
        }
    }
}
