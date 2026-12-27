//! The small see-through window behind the Copilot key: one box to ask the local AI in, in the middle above the taskbar.
//! It grows upwards for the steps and the answer, and it closes when the user goes on elsewhere; `panel.rs` and the Now Bar
//! then say how the work goes. The whole chat is on the page in the main window.
//!
//! It is drawn like the taskbar's panels (`apps/common/glass`): blurred glass, or a solid card while Windows' transparency is
//! off or the energy saver is on, and wherever see-through windows can't be made.
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCWSTR, w};
use windows_numerics::Vector2;

use super::field::Field;
use super::panel::{Press, WM_PRESS};
use crate::draw::{col, format, text_width, wtext};
use crate::theme::{DANGER, Palette};

#[path = "../../../common/glass/glass.rs"]
mod glass;

const CLASS: PCWSTR = w!("GalaxyStudio.ChatAsk");
const W: f32 = 600.0;
const PAD: f32 = 16.0;
const GAP: f32 = 12.0;
const RADIUS: f32 = 26.0;
const HEAD: f32 = 32.0;
/// The box: at least this high, at most this many lines.
const BOX: f32 = 48.0;
const LINES: f32 = 5.0;
const HIGHEST: f32 = 600.0;
/// Between the card and the taskbar.
const LIFT: f32 = 12.0;
const BTN: f32 = 38.0;
/// A question that has just appeared isn't answered by a click meant for something else.
const SETTLE: Duration = Duration::from_millis(500);
const BLINK: usize = 1;
const GROW: usize = 2;
const LEAVE: usize = 3;
/// Opening and closing, like the taskbar's panels: the card rises out of the taskbar and fades in, and goes the same way back.
const OPEN_S: f32 = 0.26;
const CLOSE_S: f32 = 0.20;
/// While Windows' animations or the full power are off, it only fades, for a moment.
const FADE_S: f32 = 0.08;
const RISE: f32 = 28.0;

/// The window is open: the agent waits for it to go before it works in another one.
pub static OPEN: AtomicBool = AtomicBool::new(false);
/// The window the user was in when this one opened: "this window" means that one.
pub static BEFORE: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone, PartialEq, Debug)]
pub enum Part { Step { icon: &'static str, text: String, state: &'static str, bad: bool }, Answer(String), Note { text: String, bad: bool } }

#[derive(Clone, PartialEq, Debug)]
pub struct Question { pub id: u64, pub title: String, pub detail: String }

/// What it shows: the last question and what came of it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct View {
    pub question: String,
    pub parts: Vec<Part>,
    pub ask: Option<Question>,
    pub busy: bool,
    /// What it is doing while there is nothing to read yet, and how far it is if that is known.
    pub wait: Option<(String, Option<f32>)>,
    pub state: String,
    pub bad: bool,
    /// The model is on this PC.
    pub ready: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act { Send, Stop, Full, New, Copy, Allow(u64), Deny(u64) }

#[derive(Clone, Copy, PartialEq, Default, Debug)]
struct R { x: f32, y: f32, w: f32, h: f32 }
impl R {
    fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
}

struct Button { act: Act, label: String, at: R, main: bool, in_body: bool }

/// A piece of the body; its place counts from the body's top.
enum Piece {
    Text { l: IDWriteTextLayout, x: f32, y: f32, ink: Tone },
    Back { r: R, radius: f32, tone: Tone },
    Edge { r: R, radius: f32 },
    Icon { s: String, r: R, ink: Tone },
    Bar { r: R, p: f32 },
}

#[derive(Clone, Copy, PartialEq)]
enum Tone { Text, Muted, Danger, Accent, Item, Bubble, Code }

/// The colours over glass or on the solid card.
#[derive(Clone, Copy)]
struct Ink { p: Palette, glass: bool, tint: f32 }
impl Ink {
    fn of(&self, t: Tone) -> D2D1_COLOR_F {
        let (p, g) = (&self.p, self.glass);
        match t {
            Tone::Text => col(p.text, 1.0),
            Tone::Muted => col(if g { 0xD6D6DC } else { p.muted }, 1.0),
            Tone::Danger => col(if g { 0xFF9A94 } else { DANGER }, 1.0),
            Tone::Accent => col(if g { 0xA9CDFF } else { p.accent_text }, 1.0),
            Tone::Item => if g { col(0xFFFFFF, 0.10) } else { col(p.item, 1.0) },
            Tone::Bubble => if g { col(p.accent, 0.45) } else { col(p.accent_bg, 1.0) },
            Tone::Code => if g { col(0x000000, 0.22) } else { col(p.item, 1.0) },
        }
    }
    fn hover(&self) -> D2D1_COLOR_F { if self.glass { col(0xFFFFFF, 0.20) } else { col(self.p.hover, 1.0) } }
    fn card(&self) -> D2D1_COLOR_F { if self.glass { col(0x0B0B0F, self.tint) } else { col(0x121214, 1.0) } }
    fn edge(&self) -> D2D1_COLOR_F { if self.glass { col(0xFFFFFF, 0.12) } else { col(self.p.line, 1.0) } }
}

struct Fonts { dw: IDWriteFactory, title: IDWriteTextFormat, body: IDWriteTextFormat, small: IDWriteTextFormat, tiny: IDWriteTextFormat, label: IDWriteTextFormat, chip: IDWriteTextFormat, icon: IDWriteTextFormat }

/// What the window is drawn on.
enum Paper {
    Glass { swap: IDXGISwapChain1, ctx: ID2D1DeviceContext, page: Option<ID2D1Bitmap1>, _tree: (IDCompositionDevice, IDCompositionTarget, IDCompositionVisual), blur: Option<glass::Backdrop>, size: (u32, u32) },
    Plain(ID2D1HwndRenderTarget),
}

impl Paper {
    /// Needs a window without a picture of its own (WS_EX_NOREDIRECTIONBITMAP).
    fn glass(h: HWND, size: (u32, u32)) -> windows::core::Result<Paper> {
        unsafe {
            let make = |kind| {
                let mut d: Option<ID3D11Device> = None;
                D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, None)?;
                d.ok_or_else(|| windows::core::Error::from(E_FAIL))
            };
            let d3d = make(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| make(D3D_DRIVER_TYPE_WARP))?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let sd = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0.max(1), Height: size.1.max(1), Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&d3d, &sd, None)?;
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let ctx = d2d.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = dc.CreateTargetForHwnd(h, true)?;
            let visual = dc.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dc.Commit()?;
            let blur = if glass::init() { glass::Backdrop::new(h).ok() } else { None };
            Ok(Paper::Glass { swap, ctx, page: None, _tree: (dc, target, visual), blur, size })
        }
    }

    fn plain(h: HWND, size: (u32, u32)) -> windows::core::Result<Paper> {
        unsafe {
            let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, ..Default::default() };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: h, pixelSize: D2D_SIZE_U { width: size.0.max(1), height: size.1.max(1) }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            Ok(Paper::Plain(f.CreateHwndRenderTarget(&props, &hp)?))
        }
    }

    fn resize(&mut self, to: (u32, u32)) -> windows::core::Result<()> {
        unsafe {
            match self {
                Paper::Plain(rt) => rt.Resize(&D2D_SIZE_U { width: to.0.max(1), height: to.1.max(1) }),
                Paper::Glass { size, .. } if *size == to => Ok(()),
                Paper::Glass { swap, ctx, page, size, .. } => {
                    ctx.SetTarget(None);
                    *page = None;
                    swap.ResizeBuffers(0, to.0.max(1), to.1.max(1), DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                    *size = to;
                    Ok(())
                }
            }
        }
    }

    fn target(&mut self) -> windows::core::Result<ID2D1RenderTarget> {
        unsafe {
            match self {
                Paper::Plain(rt) => rt.cast(),
                Paper::Glass { swap, ctx, page, .. } => {
                    if page.is_none() {
                        let back: IDXGISurface = swap.GetBuffer(0)?;
                        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
                        let b = ctx.CreateBitmapFromDxgiSurface(&back, Some(&props))?;
                        ctx.SetTarget(&b);
                        *page = Some(b);
                    }
                    ctx.cast()
                }
            }
        }
    }

    /// `wait`: for the screen, so that a movement has exactly one picture for each of the screen's.
    fn present(&self, wait: bool) -> windows::core::Result<()> { match self { Paper::Glass { swap, .. } => unsafe { swap.Present(wait as u32, DXGI_PRESENT(0)) }.ok(), Paper::Plain(_) => Ok(()) } }
    fn can_blur(&self) -> bool { matches!(self, Paper::Glass { blur: Some(_), .. }) }
}

/// The way in or out. It starts from where the card is, so a second press in between simply turns it round.
#[derive(Clone, Copy)]
struct Motion { from: f32, since: Option<Instant>, out: bool, full: bool }
impl Motion {
    /// How far the card is there: 0 gone, 1 open. And whether it has arrived.
    fn at(&self) -> (f32, bool) {
        let Some(t) = self.since else { return (self.from, false) };
        self.after(t.elapsed().as_secs_f32())
    }
    fn after(&self, s: f32) -> (f32, bool) {
        let t = (s / if !self.full { FADE_S } else if self.out { CLOSE_S } else { OPEN_S }).min(1.0);
        (if self.out { self.from * (1.0 - t * t) } else { self.from + (1.0 - self.from) * (1.0 - (1.0 - t).powi(5)) }, t >= 1.0)
    }
}

struct Face {
    owner: isize,
    motion: Option<Motion>,
    see_through: bool,
    paper: Option<Paper>,
    fonts: Fonts,
    ink: Ink,
    view: View,
    field: Field,
    /// What was typed when Send was pressed, for the main window to fetch.
    sent: Option<String>,
    /// The highest the card can get here, and how high it is and should be.
    most: f32,
    now: f32,
    goal: f32,
    pieces: Vec<Piece>,
    body: R,
    body_all: f32,
    scroll: f32,
    /// Stays at the end while more is written.
    follow: bool,
    buttons: Vec<Button>,
    input: R,
    typed: Option<IDWriteTextLayout>,
    /// How far the typed text is scrolled.
    shift: f32,
    hover: Option<Act>,
    pressed: Option<Act>,
    /// Reached with Tab.
    key: Option<Act>,
    selecting: bool,
    caret: bool,
    since: Instant,
}

fn face(h: HWND) -> *mut Face { unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Face } }

/// The model's Markdown as plain text, with the places that are bold or code.
fn rich(s: &str) -> (String, Vec<(u32, u32, bool)>) {
    let (mut out, mut marks, mut n, mut fence) = (String::new(), vec![], 0u32, false);
    let mut put = |out: &mut String, t: &str| { out.push_str(t); let a = n; n += t.encode_utf16().count() as u32; (a, n) };
    for (i, line) in s.trim().split('\n').enumerate() {
        if i > 0 && !line.trim_start().starts_with("```") { put(&mut out, "\n"); }
        if line.trim_start().starts_with("```") { fence = !fence; continue; }
        if fence { let (a, b) = put(&mut out, line); marks.push((a, b, false)); continue; }
        let lead = line.trim_start();
        let head = lead.trim_start_matches('#');
        let level = lead.len() - head.len();
        if (1..=6).contains(&level) && head.starts_with(' ') { let (a, b) = put(&mut out, &head.trim().replace("**", "")); marks.push((a, b, true)); continue; }
        let mut rest = line;
        if let Some(t) = lead.strip_prefix("- ").or_else(|| lead.strip_prefix("* ")) { put(&mut out, if line.len() - lead.len() >= 2 { "    •  " } else { "•  " }); rest = t; }
        while !rest.is_empty() {
            let next = [("**", true), ("`", false)].into_iter().filter_map(|(m, bold)| {
                let a = rest.find(m)?;
                let len = rest[a + m.len()..].find(m).filter(|l| *l > 0)?;
                Some((a, m.len(), len, bold))
            }).min_by_key(|x| x.0);
            let Some((a, m, len, bold)) = next else { put(&mut out, rest); break };
            put(&mut out, &rest[..a]);
            let (x, y) = put(&mut out, &rest[a + m..a + m + len]);
            marks.push((x, y, bold));
            rest = &rest[a + 2 * m + len..];
        }
    }
    (out, marks)
}

impl Fonts {
    fn new() -> windows::core::Result<Fonts> {
        unsafe {
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let f = |weight, size, align| format(&dw, w!("Segoe UI Variable Text"), weight, size, align);
            let wrap = |f: IDWriteTextFormat| -> windows::core::Result<IDWriteTextFormat> { f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?; f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?; Ok(f) };
            let (normal, bold, left, mid) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER);
            Ok(Fonts {
                title: f(bold, 14.0, left)?, body: wrap(f(normal, 15.0, left)?)?, small: wrap(f(normal, 14.0, left)?)?, tiny: f(normal, 13.0, left)?,
                label: f(bold, 14.0, mid)?, chip: f(normal, 13.0, mid)?,
                icon: format(&dw, w!("Segoe Fluent Icons"), normal, 15.0, mid)?, dw,
            })
        }
    }
    fn lay(&self, s: &[u16], f: &IDWriteTextFormat, w: f32) -> Option<(IDWriteTextLayout, f32, f32)> {
        unsafe {
            let l = self.dw.CreateTextLayout(s, f, w.max(1.0), 100_000.0).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok()?;
            Some((l, m.widthIncludingTrailingWhitespace, m.height))
        }
    }
}

impl Face {
    fn k(h: HWND) -> f32 { unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0 }
    fn field_w(&self) -> f32 { W - 2.0 * PAD - 20.0 - 52.0 }

    /// Places everything and says how high the card should be.
    fn layout(&mut self) {
        self.buttons.clear();
        self.pieces.clear();
        let inner = W - 2.0 * PAD;

        // the box at the bottom
        let line = self.fonts.lay(&[b'x' as u16], &self.fonts.body, 100.0).map_or(20.0, |x| x.2);
        let laid = self.fonts.lay(&self.field.text, &self.fonts.body, self.field_w());
        let high = laid.as_ref().map_or(line, |x| x.2.max(line));
        self.typed = laid.map(|x| x.0);
        let shown = high.min(line * LINES);
        let input_h = (shown + BOX - line).max(BOX);
        if let Some(c) = self.caret_at() { self.shift = self.shift.clamp((c.y + c.h - shown).max(0.0), c.y.max(0.0)); }
        self.shift = self.shift.min((high - shown).max(0.0));

        // the body
        let mut y = 0.0;
        let v = self.view.clone();
        if !v.question.is_empty() && let Some((l, w, h)) = self.fonts.lay(&wtext(&v.question), &self.fonts.small, inner * 0.8 - 32.0) {
            let r = R { x: inner - w - 32.0, y, w: w + 32.0, h: h + 18.0 };
            self.pieces.push(Piece::Back { r, radius: 18.0, tone: Tone::Bubble });
            self.pieces.push(Piece::Text { l, x: r.x + 16.0, y: y + 9.0, ink: Tone::Text });
            y += r.h + 10.0;
        }
        let mut i = 0;
        while i < v.parts.len() {
            match &v.parts[i] {
                Part::Step { .. } => {
                    // steps that follow each other share one card
                    let (top, first) = (y, self.pieces.len());
                    y += 4.0;
                    while let Some(Part::Step { icon, text, state, bad }) = v.parts.get(i) {
                        let sw = text_width(&self.fonts.dw, &self.fonts.tiny, state);
                        if let Some((l, _, h)) = self.fonts.lay(&wtext(text), &self.fonts.small, inner - 16.0 - 30.0 - 12.0 - sw - 16.0) {
                            self.pieces.push(Piece::Icon { s: (*icon).into(), r: R { x: 14.0, y: y + 8.0, w: 20.0, h: 19.0 }, ink: if *bad { Tone::Danger } else { Tone::Accent } });
                            self.pieces.push(Piece::Text { l, x: 46.0, y: y + 8.0, ink: Tone::Text });
                            if let Some((l, ..)) = self.fonts.lay(&wtext(state), &self.fonts.tiny, sw + 2.0) { unsafe { let _ = l.SetMaxHeight(20.0); } self.pieces.push(Piece::Text { l, x: inner - 16.0 - sw, y: y + 6.0, ink: if *bad { Tone::Danger } else { Tone::Muted } }); }
                            y += h + 16.0;
                        }
                        i += 1;
                    }
                    y += 4.0;
                    self.pieces.insert(first, Piece::Back { r: R { x: 0.0, y: top, w: inner, h: y - top }, radius: 20.0, tone: Tone::Item });
                    y += 10.0;
                    continue;
                }
                Part::Answer(t) => {
                    let (t, marks) = rich(t);
                    if let Some((l, ..)) = self.fonts.lay(&wtext(&t), &self.fonts.body, inner - 8.0) {
                        for (a, b, bold) in marks {
                            let r = DWRITE_TEXT_RANGE { startPosition: a, length: b - a };
                            unsafe { let _ = if bold { l.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, r) } else { l.SetFontFamilyName(w!("Consolas"), r) }; }
                        }
                        let mut m = DWRITE_TEXT_METRICS::default();
                        unsafe { let _ = l.GetMetrics(&mut m); }
                        self.pieces.push(Piece::Text { l, x: 4.0, y, ink: Tone::Text });
                        y += m.height + 10.0;
                    }
                }
                Part::Note { text, bad } => if let Some((l, _, h)) = self.fonts.lay(&wtext(text), &self.fonts.small, inner - 8.0) {
                    self.pieces.push(Piece::Text { l, x: 4.0, y, ink: if *bad { Tone::Danger } else { Tone::Muted } });
                    y += h + 10.0;
                }
            }
            i += 1;
        }
        let mut ask_top = None;
        if let Some(q) = &v.ask {
            ask_top = Some(y);
            let (top, first) = (y, self.pieces.len());
            y += 16.0;
            if let Some((l, _, h)) = self.fonts.lay(&wtext(&q.title), &self.fonts.body, inner - 40.0) {
                unsafe { let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX }); }
                self.pieces.push(Piece::Text { l, x: 20.0, y, ink: Tone::Text });
                y += h + 4.0;
            }
            if !q.detail.is_empty() && let Some((l, _, h)) = self.fonts.lay(&wtext(&q.detail), &self.fonts.small, inner - 40.0) {
                self.pieces.push(Piece::Text { l, x: 20.0, y, ink: Tone::Muted });
                y += h;
            }
            y += 14.0;
            let mut x = 20.0;
            for (label, act, main) in [("Allow", Act::Allow(q.id), true), ("Don’t allow", Act::Deny(q.id), false)] {
                let w = text_width(&self.fonts.dw, &self.fonts.label, label) + 36.0;
                self.buttons.push(Button { act, label: label.into(), at: R { x, y, w, h: BTN }, main, in_body: true });
                x += w + 8.0;
            }
            y += BTN + 16.0;
            let r = R { x: 0.0, y: top, w: inner, h: y - top };
            self.pieces.insert(first, Piece::Edge { r, radius: 20.0 });
            self.pieces.insert(first, Piece::Back { r, radius: 20.0, tone: Tone::Code });
            y += 10.0;
        } else if let Some((text, p)) = &v.wait && let Some((l, _, h)) = self.fonts.lay(&wtext(text), &self.fonts.small, inner - 8.0) {
            self.pieces.push(Piece::Text { l, x: 4.0, y, ink: Tone::Muted });
            y += h + 8.0;
            if let Some(p) = p { self.pieces.push(Piece::Bar { r: R { x: 4.0, y, w: inner - 8.0, h: 4.0 }, p: *p }); y += 4.0; }
            y += 10.0;
        }
        self.body_all = (y - 10.0).max(0.0);

        let rest = PAD + HEAD + GAP + input_h + PAD;
        let room = (self.most - rest - GAP).max(0.0);
        let body_h = self.body_all.min(room);
        self.goal = rest + if body_h > 0.0 { body_h + GAP } else { 0.0 };
        self.body = R { x: PAD, y: PAD + HEAD + GAP, w: inner, h: body_h };
        let end = (self.body_all - body_h).max(0.0);
        // a question is read from its beginning: what doesn't fit has to be scrolled to before it can be allowed
        self.scroll = if let (Some(t), true) = (ask_top, self.follow) { t.min(end) } else if self.follow { end } else { self.scroll.min(end) };

        self.input = R { x: PAD, y: self.goal - PAD - input_h, w: inner, h: input_h };
        self.buttons.push(Button { act: if v.busy { Act::Stop } else { Act::Send }, label: if v.busy { "\u{E71A}" } else { "\u{E724}" }.into(), at: R { x: PAD + inner - 42.0, y: self.input.y + input_h - 42.0, w: 36.0, h: 36.0 }, main: true, in_body: false });
        let mut x = PAD + inner;
        let mut chips = vec![("Open in Cosmos AI", Act::Full)];
        if !v.busy && !v.question.is_empty() { chips.push(("New chat", Act::New)); }
        if !v.busy && v.parts.iter().any(|p| matches!(p, Part::Answer(_))) { chips.push(("Copy", Act::Copy)); }
        for (label, act) in chips {
            let w = text_width(&self.fonts.dw, &self.fonts.chip, label) + 28.0;
            x -= w;
            self.buttons.push(Button { act, label: label.into(), at: R { x, y: PAD, w, h: HEAD }, main: false, in_body: false });
            x -= 6.0;
        }
        if !self.buttons.iter().any(|b| Some(b.act) == self.key) { self.key = None; }
    }

    /// Where the caret is in the typed text.
    fn caret_at(&self) -> Option<R> {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe { self.typed.as_ref()?.HitTestTextPosition(self.field.at as u32, false, &mut x, &mut y, &mut m).ok()?; }
        Some(R { x, y, w: 1.5, h: m.height })
    }
    fn text_origin(&self) -> (f32, f32) {
        let line = self.caret_at().map_or(20.0, |c| c.h);
        (self.input.x + 20.0, self.input.y + (BOX - line) / 2.0 - self.shift)
    }
    fn place_at(&self, x: f32, y: f32) -> usize {
        let Some(l) = &self.typed else { return 0 };
        let (ox, oy) = self.text_origin();
        let (mut tail, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe { let _ = l.HitTestPoint(x - ox, y - oy, &mut tail, &mut inside, &mut m); }
        (m.textPosition + if tail.as_bool() { m.length } else { 0 }) as usize
    }
    fn up_down(&mut self, down: bool, keep: bool) {
        let Some(c) = self.caret_at() else { return };
        let (ox, oy) = self.text_origin();
        let to = c.y + if down { c.h * 1.5 } else { -c.h * 0.5 };
        let i = if to < 0.0 { 0 } else { self.place_at(ox + c.x, oy + to) };
        self.field.go(i, keep);
    }

    fn at(&self, b: &Button) -> R { if b.in_body { R { x: b.at.x + self.body.x, y: b.at.y + self.body.y - self.scroll, ..b.at } } else { b.at } }
    fn hit(&self, x: f32, y: f32) -> Option<Act> { self.buttons.iter().find(|b| self.at(b).has(x, y) && (!b.in_body || self.body.has(x, y))).map(|b| b.act) }
    /// Everything counts from the card's top edge, which is in the window's lower part.
    fn point(&self, h: HWND, lp: LPARAM) -> (f32, f32) {
        let k = Face::k(h);
        ((lp.0 & 0xFFFF) as i16 as f32 / k, (lp.0 >> 16 & 0xFFFF) as i16 as f32 / k - (self.most - self.now) + (self.goal - self.now))
    }

    fn paint(&mut self, h: HWND) -> windows::core::Result<()> {
        unsafe {
            let mut rc = RECT::default();
            GetClientRect(h, &mut rc)?;
            let size = (rc.right.max(1) as u32, rc.bottom.max(1) as u32);
            // an error leaves none, and the next picture gets a new one
            let mut paper = match self.paper.take() { Some(p) => p, None if self.see_through => Paper::glass(h, size)?, None => Paper::plain(h, size)? };
            // Windows blurs only behind the active window: a card that goes because the user went on elsewhere fades without it
            let (e, moves) = self.motion.map_or((1.0, false), |m| (m.at().0, m.full));
            let blurs = self.motion.is_none_or(|m| !m.out) || GetForegroundWindow() == h;
            let ink = Ink { glass: self.ink.glass && paper.can_blur(), tint: if blurs { self.ink.tint } else { 0.85 }, ..self.ink };
            paper.resize(size)?;
            let rt = paper.target()?;
            let k = Face::k(h);
            rt.SetDpi(96.0 * k, 96.0 * k);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let b = rt.CreateSolidColorBrush(&col(0, 1.0), None)?;
            let round = |r: &R, radius: f32| D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            let clear = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
            // the card's way in or out: smaller and lower, from the middle of its lower edge
            let (size, low) = if moves { (0.98 + 0.02 * e, (1.0 - e) * RISE) } else { (1.0, 0.0) };
            let (side, down) = (W / 2.0 * (1.0 - size), self.most * (1.0 - size) + low);
            let to = |x: f32, y: f32| windows_numerics::Matrix3x2 { M11: size, M12: 0.0, M21: 0.0, M22: size, M31: x * size + side, M32: y * size + down };
            let faded = e < 1.0 && matches!(paper, Paper::Glass { .. });
            rt.BeginDraw();
            rt.Clear(Some(&clear));
            rt.SetTransform(&to(0.0, 0.0));
            if faded {
                let all = D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 };
                rt.PushLayer(&D2D1_LAYER_PARAMETERS { contentBounds: all, maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: windows_numerics::Matrix3x2::identity(), opacity: e, ..Default::default() }, None);
            }
            // while it grows, the box stays where it is and the rest comes from above
            let (top, slip) = (self.most - self.now, self.now - self.goal);
            let card = R { x: 0.0, y: top, w: W, h: self.now };
            b.SetColor(&ink.card());
            rt.FillRoundedRectangle(&round(&card, RADIUS), &b);
            b.SetColor(&ink.edge());
            rt.DrawRoundedRectangle(&round(&R { x: 0.5, y: top + 0.5, w: W - 1.0, h: self.now - 1.0 }, RADIUS - 0.5), &b, 1.0, None);

            // the head stays at the card's top
            rt.SetTransform(&to(0.0, top));
            let draw = |s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: D2D1_COLOR_F| { b.SetColor(&c); rt.DrawText(&wtext(s), f, &r, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL); };
            let button = |n: &Button, r: &R| {
                let hot = self.hover == Some(n.act);
                let off = n.act == Act::Send && (!self.view.ready || self.field.text.iter().all(|u| *u <= 32));
                b.SetColor(&if n.main && !off { col(ink.p.accent, if hot { 0.85 } else { 1.0 }) } else if hot && !off { ink.hover() } else { ink.of(Tone::Item) });
                rt.FillRoundedRectangle(&round(r, r.h / 2.0), &b);
                if self.key == Some(n.act) { b.SetColor(&ink.of(Tone::Text)); rt.DrawRoundedRectangle(&round(&R { x: r.x + 1.0, y: r.y + 1.0, w: r.w - 2.0, h: r.h - 2.0 }, r.h / 2.0 - 1.0), &b, 2.0, None); }
                let f = match n.act { Act::Send | Act::Stop => &self.fonts.icon, Act::Full | Act::New | Act::Copy => &self.fonts.chip, _ => &self.fonts.label };
                let pad = if n.at.w > 40.0 { 10.0 } else { 0.0 };
                draw(&n.label, f, D2D_RECT_F { left: r.x + pad, top: r.y, right: r.x + r.w - pad, bottom: r.y + r.h }, if off { ink.of(Tone::Muted) } else if n.main { col(ink.p.on_accent, 1.0) } else { ink.of(Tone::Text) });
            };
            let left = self.buttons.iter().filter(|n| n.at.y == PAD && !n.in_body).map(|n| n.at.x).fold(W, f32::min);
            draw("Local AI", &self.fonts.title, D2D_RECT_F { left: PAD + 6.0, top: PAD, right: PAD + 70.0, bottom: PAD + HEAD }, ink.of(Tone::Text));
            draw(&self.view.state, &self.fonts.tiny, D2D_RECT_F { left: PAD + 72.0, top: PAD, right: left - 12.0, bottom: PAD + HEAD }, ink.of(if self.view.bad { Tone::Danger } else { Tone::Muted }));
            for n in self.buttons.iter().filter(|n| !n.in_body && n.at.y == PAD) { button(n, &n.at); }

            // the body, as far as there is room already
            let clip = D2D_RECT_F { left: 0.0, top: self.body.y, right: W, bottom: (self.body.y + self.body.h + slip).max(self.body.y) };
            rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            rt.SetTransform(&to(self.body.x, top + slip + self.body.y - self.scroll));
            for p in &self.pieces {
                match p {
                    Piece::Text { l, x, y, ink: t } => { b.SetColor(&ink.of(*t)); rt.DrawTextLayout(Vector2 { X: *x, Y: *y }, l, &b, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT); }
                    Piece::Back { r, radius, tone } => { b.SetColor(&ink.of(*tone)); rt.FillRoundedRectangle(&round(r, *radius), &b); }
                    Piece::Edge { r, radius } => { b.SetColor(&col(ink.p.accent, 1.0)); rt.DrawRoundedRectangle(&round(&R { x: r.x + 0.5, y: r.y + 0.5, w: r.w - 1.0, h: r.h - 1.0 }, *radius), &b, 1.0, None); }
                    Piece::Icon { s, r, ink: t } => draw(s, &self.fonts.icon, r.d2d(), ink.of(*t)),
                    Piece::Bar { r, p } => {
                        b.SetColor(&ink.hover());
                        rt.FillRoundedRectangle(&round(r, 2.0), &b);
                        b.SetColor(&col(ink.p.accent, 1.0));
                        rt.FillRoundedRectangle(&round(&R { w: (r.w * p.clamp(0.0, 1.0)).max(4.0), ..*r }, 2.0), &b);
                    }
                }
            }
            for n in self.buttons.iter().filter(|n| n.in_body) { button(n, &n.at); }
            rt.SetTransform(&to(0.0, top));
            rt.PopAxisAlignedClip();
            if self.body_all > self.body.h + 1.0 {
                let (h, all) = (self.body.h, self.body_all);
                let bar = (h * h / all).max(24.0);
                b.SetColor(&ink.hover());
                rt.FillRoundedRectangle(&round(&R { x: W - 9.0, y: self.body.y + (h - bar) * self.scroll / (all - h) + slip, w: 4.0, h: bar }, 2.0), &b);
            }

            // the box
            rt.SetTransform(&to(0.0, top + slip));
            let i = self.input;
            b.SetColor(&ink.of(Tone::Item));
            rt.FillRoundedRectangle(&round(&i, BOX / 2.0), &b);
            let (ox, oy) = self.text_origin();
            if self.field.text.is_empty() {
                let hint = if !self.view.ready { "The model isn’t on this PC yet. Open Cosmos AI to get it." } else if self.view.busy { "Working…" } else { "Ask something, or say what to do on this PC" };
                draw(hint, &self.fonts.body, D2D_RECT_F { left: ox, top: oy, right: ox + self.field_w(), bottom: oy + 24.0 }, ink.of(Tone::Muted));
            }
            if let Some(l) = &self.typed {
                rt.PushAxisAlignedClip(&D2D_RECT_F { left: i.x + 12.0, top: i.y + 8.0, right: i.x + i.w - 50.0, bottom: i.y + i.h - 8.0 }, D2D1_ANTIALIAS_MODE_ALIASED);
                let (a, z) = self.field.range();
                if z > a {
                    let mut n = 0;
                    let mut m = vec![DWRITE_HIT_TEST_METRICS::default(); 64];
                    if l.HitTestTextRange(a as u32, (z - a) as u32, ox, oy, Some(&mut m), &mut n).is_ok() {
                        b.SetColor(&col(ink.p.accent, 0.55));
                        for m in &m[..(n as usize).min(64)] { rt.FillRectangle(&D2D_RECT_F { left: m.left, top: m.top, right: m.left + m.width.max(3.0), bottom: m.top + m.height }, &b); }
                    }
                }
                b.SetColor(&ink.of(Tone::Text));
                rt.DrawTextLayout(Vector2 { X: ox, Y: oy }, l, &b, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                if self.caret && let Some(c) = self.caret_at() { rt.FillRectangle(&D2D_RECT_F { left: ox + c.x, top: oy + c.y, right: ox + c.x + 1.5, bottom: oy + c.y + c.h }, &b); }
                rt.PopAxisAlignedClip();
            }
            for n in self.buttons.iter().filter(|n| matches!(n.act, Act::Send | Act::Stop)) { button(n, &n.at); }
            if faded { rt.PopLayer(); }
            rt.SetTransform(&windows_numerics::Matrix3x2::identity());
            rt.EndDraw(None, None)?;
            paper.present(self.motion.is_some())?;

            // the window is always as large as the card can get; only the card's shape is cut out of it
            let px = |v: f32| (v * k).round();
            let (l, t, r, bottom) = (px(side), px(top * size + down), px(W - side), px(self.most * size + down));
            let d = (RADIUS * 2.0 * k) as i32;
            let _ = SetWindowRgn(h, Some(CreateRoundRectRgn(l as i32, t as i32, r as i32 + 1, bottom as i32 + 1, d, d)), true);
            if let Paper::Glass { blur: Some(blur), .. } = &mut paper { if ink.glass && blurs { blur.show([l, t, r, bottom], RADIUS * k, e) } else { blur.hide() } }
            self.paper = Some(paper);
        }
        Ok(())
    }

    fn say(&self, p: Press) { let (w, l) = p.raw(); unsafe { let _ = PostMessageW(Some(HWND(self.owner as _)), WM_PRESS, WPARAM(w), LPARAM(l)); } }

    fn act(&mut self, a: Act) {
        if matches!(a, Act::Allow(_) | Act::Deny(_)) && self.since.elapsed() < SETTLE { return; }
        match a {
            Act::Send => {
                let t = self.field.string().trim().to_string();
                if t.is_empty() || self.view.busy || !self.view.ready { return; }
                (self.sent, self.follow) = (Some(t), true);
                self.field.clear();
                self.say(Press::Sent);
            }
            Act::Stop => self.say(Press::Stop),
            Act::Full => self.say(Press::Full),
            Act::New => self.say(Press::New),
            Act::Copy => self.say(Press::Copy),
            Act::Allow(i) => self.say(Press::Allow(i)),
            Act::Deny(i) => self.say(Press::Deny(i)),
        }
    }

    /// True: the text or the caret changed.
    fn key(&mut self, h: HWND, vk: VIRTUAL_KEY) -> bool {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let (shift, ctrl) = (down(VK_SHIFT), down(VK_CONTROL) && !down(VK_MENU));
        let f = &mut self.field;
        match vk {
            VK_ESCAPE => { self.say(Press::Left); return false; }
            VK_TAB => {
                // the box comes first, then the buttons from top to bottom
                let mut order: Vec<(f32, f32, Act)> = self.buttons.iter().map(|b| { let r = self.at(b); (r.y, r.x, b.act) }).collect();
                order.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap_or(std::cmp::Ordering::Equal));
                let n = order.len() + 1;
                let at = self.key.and_then(|k| order.iter().position(|o| o.2 == k)).map_or(0, |i| i + 1);
                let to = if shift { (at + n - 1) % n } else { (at + 1) % n };
                self.key = (to > 0).then(|| order[to - 1].2);
                if let Some(b) = self.buttons.iter().find(|b| b.in_body && Some(b.act) == self.key) {
                    self.follow = false;
                    self.scroll = self.scroll.clamp((b.at.y + b.at.h - self.body.h).max(0.0), b.at.y);
                }
                return true;
            }
            VK_RETURN if self.key.is_some() => { if let Some(a) = self.key { self.act(a); } }
            VK_RETURN if !shift => self.act(Act::Send),
            VK_RETURN => f.insert(&[10]),
            VK_BACK => f.delete(true, ctrl),
            VK_DELETE if shift => { if f.at != f.from && crate::util::copy_text(h, &f.selected()) { f.delete(true, false); } }
            VK_DELETE => f.delete(false, ctrl),
            VK_LEFT => f.arrow(false, ctrl, shift),
            VK_RIGHT => f.arrow(true, ctrl, shift),
            VK_UP => self.up_down(false, shift),
            VK_DOWN => self.up_down(true, shift),
            VK_HOME => { let to = if ctrl { 0 } else { f.text[..f.at].iter().rposition(|u| *u == 10).map_or(0, |i| i + 1) }; f.go(to, shift); }
            VK_END => { let to = if ctrl { f.text.len() } else { f.text[f.at..].iter().position(|u| *u == 10).map_or(f.text.len(), |i| f.at + i) }; f.go(to, shift); }
            VK_PRIOR | VK_NEXT => { let d = self.body.h * 0.8; self.roll(if vk == VK_PRIOR { d } else { -d }); return true; }
            VK_INSERT if shift => f.insert(&wtext(&crate::util::paste_text(h))),
            VK_A if ctrl => f.all(),
            VK_Z if ctrl => f.undo(),
            VK_V if ctrl => f.insert(&wtext(&crate::util::paste_text(h))),
            VK_C | VK_INSERT if ctrl => { if f.at != f.from { crate::util::copy_text(h, &f.selected()); } }
            VK_X if ctrl => if f.at != f.from && crate::util::copy_text(h, &f.selected()) { f.delete(true, false); },
            _ => return false,
        }
        true
    }

    fn roll(&mut self, by: f32) {
        let end = (self.body_all - self.body.h).max(0.0);
        self.scroll = (self.scroll - by).clamp(0.0, end);
        self.follow = self.scroll >= end - 1.0;
    }
}

/// Windows' "Animation effects".
fn animations_on() -> bool {
    let mut on = BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default()); }
    on.as_bool()
}

/// Lays it out again and lets the card grow to its new height.
fn refresh(h: HWND) {
    let p = face(h);
    if p.is_null() { return; }
    unsafe {
        let f = &mut *p;
        f.layout();
        if !animations_on() || !IsWindowVisible(h).as_bool() { f.now = f.goal; }
        if f.now != f.goal { SetTimer(Some(h), GROW, 15, None); }
        let _ = InvalidateRect(Some(h), None, false);
    }
}

/// How bright the screen is there (0 to 1): glass over something bright needs more tint. Only this number is kept.
fn brightness(r: RECT) -> f32 {
    const N: i32 = 16;
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: N, biHeight: -N, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let mut out = 1.0;
        if let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bmp.into());
            SetStretchBltMode(dc, HALFTONE);
            if StretchBlt(dc, 0, 0, N, N, Some(screen), r.left, r.top, r.right - r.left, r.bottom - r.top, SRCCOPY).as_bool() {
                let _ = GdiFlush();
                let px = std::slice::from_raw_parts(bits as *const u8, (N * N * 4) as usize);
                out = px.chunks_exact(4).map(|p| (p[0] as f32 * 0.11 + p[1] as f32 * 0.59 + p[2] as f32 * 0.3) / 255.0).sum::<f32>() / (N * N) as f32;
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}

/// The free part of the monitor. Cosmos Taskbar reserves its place too, but right after a start or in its shell mode Windows
/// may still count that place as free.
fn above_taskbar(mi: &MONITORINFO) -> RECT {
    let (mut r, m) = (mi.rcWork, mi.rcMonitor);
    unsafe {
        for class in [w!("GalaxyStudio.Taskbar"), w!("Shell_TrayWnd")] {
            let mut b = RECT::default();
            if FindWindowW(class, None).is_ok_and(|h| IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut b).is_ok()) {
                // only a bar along the bottom of this monitor
                let high = b.bottom - b.top;
                if b.left < m.right && b.right > m.left && b.top < m.bottom && b.bottom + 2 * high >= m.bottom && high * 6 < m.bottom - m.top { r.bottom = r.bottom.min(b.top); }
            }
        }
    }
    r
}

pub struct AskWindow { hwnd: HWND }

impl AskWindow {
    pub fn new(owner: HWND) -> Option<AskWindow> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc); // a second time it exists already
            let make = |more: WINDOW_EX_STYLE| CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | more, CLASS, w!("Ask Cosmos AI"), WS_POPUP, 0, 0, 10, 10, None, None, Some(inst.into()), None).ok();
            let mut h = make(WS_EX_NOREDIRECTIONBITMAP)?;
            let paper = Paper::glass(h, (10, 10)).ok();
            let see_through = paper.is_some();
            if !see_through { let _ = DestroyWindow(h); h = make(WINDOW_EX_STYLE(0))?; }
            let f = Face {
                owner: owner.0 as isize, motion: None, see_through, paper, fonts: Fonts::new().ok()?, ink: Ink { p: crate::theme::PALETTES[2], glass: false, tint: 0.5 },
                view: View::default(), field: Field::default(), sent: None, most: 400.0, now: 0.0, goal: 0.0, pieces: vec![], body: R::default(), body_all: 0.0, scroll: 0.0, follow: true,
                buttons: vec![], input: R::default(), typed: None, shift: 0.0, hover: None, pressed: None, key: None, selecting: false, caret: true, since: Instant::now(),
            };
            SetWindowLongPtrW(h, GWLP_USERDATA, Box::into_raw(Box::new(f)) as isize);
            Some(AskWindow { hwnd: h })
        }
    }

    /// Open, and not on its way out.
    pub fn visible(&self) -> bool { unsafe { IsWindowVisible(self.hwnd).as_bool() && (*face(self.hwnd)).motion.is_none_or(|m| !m.out) } }

    /// Shows it in the middle above the taskbar, on the monitor the user is working on.
    pub fn open(&mut self, v: View, pal: &Palette) {
        unsafe {
            let front = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(front, Some(&mut pid));
            // opened again while it was closing: the window from before is still the right one
            let again = IsWindowVisible(self.hwnd).as_bool();
            if front != self.hwnd { BEFORE.store(if pid == std::process::id() { 0 } else { front.0 as isize }, Relaxed); }
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY), &mut mi);
            let r = above_taskbar(&mi);
            // first there, so that the scale is that monitor's
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            let k = Face::k(self.hwnd);
            let most = HIGHEST.min((r.bottom - r.top) as f32 / k - 2.0 * LIFT);
            let (w, h) = ((W * k).round() as i32, (most * k).round() as i32);
            let (x, bottom) = (r.left + (r.right - r.left - w) / 2, r.bottom - (LIFT * k) as i32);
            let glass = glass::transparency_on() && !glass::battery_saver();
            let light = if glass && again { ((*face(self.hwnd)).ink.tint - 0.42) / 0.28 } else if glass { brightness(RECT { left: x, top: bottom - h / 2, right: x + w, bottom }) } else { 0.0 };
            {
                let f = &mut *face(self.hwnd);
                f.ink = Ink { p: *pal, glass, tint: 0.42 + 0.28 * light };
                let from = if again { f.motion.map_or(1.0, |m| m.at().0) } else { 0.0 };
                f.motion = Some(Motion { from, since: None, out: false, full: animations_on() && !glass::battery_saver() });
                (f.view, f.most, f.follow, f.hover, f.pressed, f.key, f.caret, f.since) = (v, most, true, None, None, None, true, Instant::now());
            }
            // down to the taskbar, where the card comes from; only the card's own shape takes clicks
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, bottom - h, w, h + (LIFT * k) as i32, SWP_NOACTIVATE);
            refresh(self.hwnd);
            OPEN.store(true, Relaxed);
            let _ = (*face(self.hwnd)).paint(self.hwnd);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            if GetForegroundWindow() != self.hwnd {
                // a program may only take the front if the last input was its own: a mouse move by zero counts
                SendInput(&[INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } }], size_of::<INPUT>() as i32);
                let _ = SetForegroundWindow(self.hwnd);
            }
            let _ = SetFocus(Some(self.hwnd));
            SetTimer(Some(self.hwnd), BLINK, GetCaretBlinkTime().clamp(200, 2000), None);
            // everything is ready and what is typed already arrives: now the card comes
            if let Some(m) = &mut (*face(self.hwnd)).motion { m.since = Some(Instant::now()); }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn close(&self) { shut(self.hwnd); }

    pub fn show(&mut self, v: View) {
        unsafe {
            let f = &mut *face(self.hwnd);
            if f.view == v { return; }
            let id = |v: &View| v.ask.as_ref().map(|q| q.id);
            if id(&v).is_some() && id(&v) != id(&f.view) { (f.since, f.follow) = (Instant::now(), true); }
            f.view = v;
        }
        refresh(self.hwnd);
    }

    pub fn sent(&mut self) -> Option<String> { unsafe { (*face(self.hwnd)).sent.take() } }
}

impl Drop for AskWindow {
    fn drop(&mut self) { OPEN.store(false, Relaxed); unsafe { let _ = DestroyWindow(self.hwnd); } }
}

/// Starts the way out; `gone` ends it. OPEN stays until then, so that the agent doesn't work underneath.
fn shut(h: HWND) {
    let p = face(h);
    unsafe {
        if p.is_null() || !IsWindowVisible(h).as_bool() || (*p).motion.is_some_and(|m| m.out) { return; }
        let _ = KillTimer(Some(h), BLINK);
        let from = (*p).motion.map_or(1.0, |m| m.at().0);
        (*p).motion = Some(Motion { from, since: Some(Instant::now()), out: true, full: animations_on() && !glass::battery_saver() });
        (*p).caret = false;
        // in case Windows asks for no more pictures, for example behind the lock screen
        SetTimer(Some(h), LEAVE, 400, None);
        let _ = InvalidateRect(Some(h), None, false);
    }
}

fn gone(h: HWND) {
    unsafe {
        let _ = KillTimer(Some(h), LEAVE);
        let _ = ShowWindow(h, SW_HIDE);
        (*face(h)).motion = None;
    }
    OPEN.store(false, Relaxed);
}

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let p = face(h);
        if p.is_null() { return DefWindowProcW(h, m, wp, lp); }
        let redraw = || { let _ = InvalidateRect(Some(h), None, false); };
        match m {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                // a restarted graphics driver: everything is made again with the next picture
                if (*p).paint(h).is_err() { let _ = (*p).paint(h); }
                let _ = EndPaint(h, &ps);
                if let Some(m) = (*p).motion && m.since.is_some() {
                    // keys and clicks come before the next picture
                    match m.at().1 { false => {} true if m.out => { gone(h); return LRESULT(0); } true => (*p).motion = None }
                    redraw();
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_ACTIVATE => {
                // the user goes on elsewhere, or the agent does
                if wp.0 & 0xFFFF == 0 && OPEN.load(Relaxed) && (*p).motion.is_none_or(|m| !m.out) { shut(h); (*p).say(Press::Left); }
                LRESULT(0)
            }
            WM_CLOSE => { (*p).say(Press::Left); LRESULT(0) }
            WM_TIMER if wp.0 == BLINK => { (*p).caret = !(*p).caret; redraw(); LRESULT(0) }
            WM_TIMER if wp.0 == LEAVE => { if (*p).motion.is_some_and(|m| m.out) { gone(h); } else { let _ = KillTimer(Some(h), LEAVE); } LRESULT(0) }
            WM_TIMER if wp.0 == GROW => {
                let f = &mut *p;
                let d = f.goal - f.now;
                f.now = if d.abs() < 1.0 { let _ = KillTimer(Some(h), GROW); f.goal } else { f.now + d * 0.35 };
                redraw();
                LRESULT(0)
            }
            WM_KEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if (*p).motion.is_some_and(|m| m.out) => LRESULT(0),
            WM_KEYDOWN => {
                let f = &mut *p;
                // a button reached with Tab is pressed with the space bar too
                if VIRTUAL_KEY(wp.0 as u16) == VK_SPACE && let Some(a) = f.key { f.act(a); }
                else if f.key(h, VIRTUAL_KEY(wp.0 as u16)) { f.caret = true; refresh(h); }
                LRESULT(0)
            }
            WM_CHAR => {
                let f = &mut *p;
                if wp.0 >= 32 && wp.0 != 127 && !(wp.0 == 32 && f.key.is_some()) { f.key = None; f.field.insert(&[wp.0 as u16]); f.caret = true; refresh(h); }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let f = &mut *p;
                let (x, y) = f.point(h, lp);
                if f.selecting { let i = f.place_at(x, y); f.field.go(i, true); refresh(h); return LRESULT(0); }
                let n = f.hit(x, y);
                if n != f.hover { f.hover = n; redraw(); }
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => { (*p).hover = None; redraw(); LRESULT(0) }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let f = &mut *p;
                let (x, y) = f.point(h, lp);
                f.pressed = f.hit(x, y);
                if f.pressed.is_none() && f.input.has(x, y) {
                    let i = f.place_at(x, y);
                    f.key = None;
                    if m == WM_LBUTTONDBLCLK { f.field.word(i); } else { f.field.go(i, GetKeyState(VK_SHIFT.0 as i32) < 0); f.selecting = true; SetCapture(h); }
                    f.caret = true;
                    refresh(h);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let f = &mut *p;
                let (x, y) = f.point(h, lp);
                if f.selecting { f.selecting = false; let _ = ReleaseCapture(); }
                if let (Some(a), Some(b)) = (f.pressed.take(), f.hit(x, y)) && a == b { f.act(a); refresh(h); }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => { (*p).selecting = false; LRESULT(0) }
            WM_MOUSEWHEEL => { (*p).roll((wp.0 >> 16) as i16 as f32 / 120.0 * 60.0); redraw(); LRESULT(0) }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let _ = ScreenToClient(h, &mut at);
                let f = &*p;
                let (x, y) = f.point(h, LPARAM(((at.y as u16 as isize) << 16) | at.x as u16 as isize));
                if let Ok(c) = LoadCursorW(None, if f.input.has(x, y) && f.hit(x, y).is_none() { IDC_IBEAM } else { IDC_ARROW }) { SetCursor(Some(c)); }
                LRESULT(1)
            }
            WM_NCDESTROY => { SetWindowLongPtrW(h, GWLP_USERDATA, 0); drop(Box::from_raw(p)); DefWindowProcW(h, m, wp, lp) }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_marks() {
        let (t, m) = rich("# Title\n- **bold** and `code`\n  - deeper\nHalf **open\n```\nlet x;\n```\nend");
        assert_eq!(t, "Title\n•  bold and code\n    •  deeper\nHalf **open\nlet x;\nend");
        let u = wtext(&t);
        let parts: Vec<(String, bool)> = m.iter().map(|(a, b, k)| (String::from_utf16_lossy(&u[*a as usize..*b as usize]), *k)).collect();
        assert_eq!(parts, [("Title".into(), true), ("bold".into(), true), ("code".into(), false), ("let x;".into(), false)]);
    }

    #[test]
    fn the_way_in_and_out() {
        let m = Motion { from: 0.0, since: None, out: false, full: true };
        assert_eq!((m.at(), m.after(0.0), m.after(OPEN_S)), ((0.0, false), (0.0, false), (1.0, true)));
        assert!(m.after(OPEN_S / 2.0).0 > 0.9);
        // turned round in between: no jump
        let half = m.after(0.05).0;
        let back = Motion { from: half, out: true, ..m };
        assert_eq!((back.after(0.0), back.after(CLOSE_S)), ((half, false), (0.0, true)));
        assert!(Motion { full: false, ..m }.after(FADE_S).1);
    }

    #[test]
    fn a_question_has_its_buttons() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let mut a = AskWindow::new(HWND::default()).expect("window");
        a.show(View { question: "Hi".into(), busy: true, ready: true, ask: Some(Question { id: 7, title: "Click?".into(), detail: "x\n".repeat(200) }), ..Default::default() });
        let f = unsafe { &mut *face(a.hwnd) };
        assert!(f.goal <= f.most && f.body_all > f.body.h);
        // the long text comes first, so Allow is out of reach until it was scrolled through
        let allow = f.buttons.iter().find(|b| b.act == Act::Allow(7)).map(|b| f.at(b)).unwrap();
        assert_eq!(f.hit(allow.x + 5.0, allow.y + 5.0), None);
        f.roll(-1e6);
        let allow = f.buttons.iter().find(|b| b.act == Act::Allow(7)).map(|b| f.at(b)).unwrap();
        assert_eq!(f.hit(allow.x + 5.0, allow.y + 5.0), Some(Act::Allow(7)));
    }
}
