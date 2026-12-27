//! The picture of a window on its way into its app icon: it shrinks evenly to the eye, its corners
//! round off to the icon's shape, its content blends into the icon, and it lands with a small bounce.
//!
//! The window's live picture as a DirectComposition visual comes from a function of dwmapi.dll that
//! Windows' own shell uses and Microsoft doesn't document (ordinal 147); only a visual can get round
//! corners and lie under the icon. If it is missing or refuses, `flight.rs` shows the plain picture
//! instead; if it should ever end the program, a mark on disk keeps it from being used again.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HRESULT, Interface, PCSTR, w};
use windows_numerics::Matrix3x2;

/// What the bar gives a flight: its graphics device and the app's icon.
pub struct Look { pub dxgi: IDXGIDevice, pub ctx: ID3D11DeviceContext, pub icon: ID3D11ShaderResourceView }
// The device is made without the single-thread flag and its context is protected (gfx::Device::new).
unsafe impl Send for Look {}

/// (destination window, source window, flags, properties, IDCompositionDevice, visual, thumbnail)
type SharedThumbnail = unsafe extern "system" fn(HWND, HWND, u32, *const DWM_THUMBNAIL_PROPERTIES, *mut std::ffi::c_void, *mut *mut std::ffi::c_void, *mut isize) -> HRESULT;

/// The graphics device went away (new driver, reset): the bar makes a new one, so the next flight
/// may work again.
fn device_lost(e: &windows::core::Error) -> bool {
    use windows::Win32::Graphics::Dxgi::*;
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DEVICE_HUNG].contains(&e.code())
}

static BROKEN: AtomicBool = AtomicBool::new(false);
static PROVEN: AtomicBool = AtomicBool::new(false);

fn mark() -> std::path::PathBuf { crate::config::suite_dir().join("Taskbar").join("morph.try") }

pub struct Morph {
    dev: IDCompositionDevice3,
    _target: IDCompositionTarget,
    clip: IDCompositionRectangleClip,
    window: IDCompositionVisual2,
    picture: IDCompositionVisual3,
    icon: IDCompositionVisual3,
    thumb: isize,
    /// The window as one sees it, on the screen, and its corners' radius.
    place: [f32; 4],
    radius: f32,
    icon_px: f32,
    origin: (i32, i32),
}

impl Morph {
    /// None: show the plain picture instead.
    pub fn new(host: HWND, src: HWND, win: RECT, origin: (i32, i32), look: &Look) -> Option<Morph> {
        if BROKEN.load(Ordering::Relaxed) { return None; }
        let fail = |why: &str| {
            if !BROKEN.swap(true, Ordering::Relaxed) { crate::modules::log(&format!("minimize: plain picture instead of the icon ({why})")); }
        };
        if !PROVEN.load(Ordering::Relaxed) {
            if mark().exists() { fail("it ended the taskbar once"); return None; }
            let _ = std::fs::write(mark(), "");
        }
        let r = unsafe { Morph::build(host, src, win, origin, look) };
        if !PROVEN.swap(true, Ordering::Relaxed) { let _ = std::fs::remove_file(mark()); }
        match r {
            Ok(m) => m,
            Err(e) => { if !device_lost(&e) { fail(&e.to_string()); } None }
        }
    }

    /// Ok(None): this window has no picture, but others may.
    unsafe fn build(host: HWND, src: HWND, win: RECT, origin: (i32, i32), look: &Look) -> windows::core::Result<Option<Morph>> {
        unsafe {
            // how much of the window's rect is its invisible border
            let edge = border(src, win);
            let (w, h) = (win.right - win.left - edge.left - edge.right, win.bottom - win.top - edge.top - edge.bottom);
            if w < 60 || h < 40 { return Ok(None); }
            let create = GetModuleHandleW(w!("dwmapi.dll")).ok().and_then(|m| GetProcAddress(m, PCSTR(147 as _)));
            let Some(create) = create else { return Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL)) };
            let create: SharedThumbnail = std::mem::transmute(create);

            let desktop: IDCompositionDesktopDevice = DCompositionCreateDevice3(&look.dxgi)?;
            let dev: IDCompositionDevice3 = desktop.cast()?;
            let target = desktop.CreateTargetForHwnd(host, true)?;
            let root = dev.CreateVisual()?;
            target.SetRoot(&root)?;
            let clip = dev.CreateRectangleClip()?;
            root.SetClip(&clip)?;
            root.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;

            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT { left: 0, top: 0, right: w, bottom: h },
                rcSource: RECT { left: edge.left, top: edge.top, right: edge.left + w, bottom: edge.top + h },
                opacity: 255, fVisible: BOOL(1), fSourceClientAreaOnly: BOOL(0)
            };
            let (mut raw, mut thumb) = (std::ptr::null_mut(), 0isize);
            create(host, src, 2, &props, dev.as_raw(), &mut raw, &mut thumb).ok()?;
            if raw.is_null() { return Err(windows::core::Error::from(windows::Win32::Foundation::E_POINTER)); }
            let window = IDCompositionVisual2::from_raw(raw);
            // a window that was minimized before we came has no picture, only a stub
            let size = DwmQueryThumbnailSourceSize(thumb).unwrap_or_default();
            if size.cx <= 170 || size.cy <= 60 { let _ = DwmUnregisterThumbnail(thumb); return Ok(None); }
            // from here on `Drop` lets go of it
            let picture: IDCompositionVisual3 = dev.CreateVisual()?.cast()?;
            let icon: IDCompositionVisual3 = dev.CreateVisual()?.cast()?;
            let m = Morph {
                clip, window, picture, icon, thumb, origin, _target: target,
                place: [(win.left + edge.left) as f32, (win.top + edge.top) as f32, w as f32, h as f32],
                radius: corner(src), icon_px: icon_size(look)?.0 as f32, dev,
            };
            m.picture.AddVisual(&m.window, true, None)?;
            m.icon.SetContent(&m.icon_surface(look)?)?;
            m.icon.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            root.AddVisual(&m.picture, true, None)?;
            root.AddVisual(&m.icon, true, &m.picture)?;
            Ok(Some(m))
        }
    }

    /// The bar's own icon texture, copied into a surface that the compositor can scale.
    unsafe fn icon_surface(&self, look: &Look) -> windows::core::Result<IDCompositionSurface> {
        unsafe {
            let (w, h, format) = icon_size(look)?;
            let s = self.dev.CreateSurface(w, h, format, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
            let mut at = POINT::default();
            let to: ID3D11Texture2D = s.BeginDraw(None, &mut at)?;
            look.ctx.CopySubresourceRegion(&to, 0, at.x as u32, at.y as u32, 0, &look.icon.GetResource()?, 0, None);
            drop(to);
            s.EndDraw()?;
            Ok(s)
        }
    }

    /// Show the flight `p` of the way from the window to the icon.
    pub fn show(&self, p: f32, icon: RECT) {
        let to = [icon.left as f32, icon.top as f32, (icon.right - icon.left) as f32, (icon.bottom - icon.top) as f32];
        let f = frame(self.place, self.radius, to, p);
        let (x, y) = (f.x - self.origin.0 as f32, f.y - self.origin.1 as f32);
        let scaled = |k: f32| Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: x, m32: y };
        // the picture keeps its proportions and is cut off at the bottom or on the right
        let k = (f.w / self.place[2]).max(f.h / self.place[3]);
        let r = || -> windows::core::Result<()> {
            unsafe {
                self.clip.SetLeft2(x)?;
                self.clip.SetTop2(y)?;
                self.clip.SetRight2(x + f.w)?;
                self.clip.SetBottom2(y + f.h)?;
                self.clip.SetTopLeftRadiusX2(f.radius)?;
                self.clip.SetTopLeftRadiusY2(f.radius)?;
                self.clip.SetTopRightRadiusX2(f.radius)?;
                self.clip.SetTopRightRadiusY2(f.radius)?;
                self.clip.SetBottomLeftRadiusX2(f.radius)?;
                self.clip.SetBottomLeftRadiusY2(f.radius)?;
                self.clip.SetBottomRightRadiusX2(f.radius)?;
                self.clip.SetBottomRightRadiusY2(f.radius)?;
                self.window.SetTransform2(&scaled(k))?;
                self.picture.SetOpacity2(f.picture)?;
                // (the icon fills the tile's width, in its middle while the tile isn't square yet)
                let mut m = scaled(f.w / self.icon_px);
                m.m32 += (f.h - f.w) / 2.0;
                IDCompositionVisual::SetTransform2(&self.icon, &m)?;
                self.icon.SetOpacity2(f.icon)?;
                self.dev.Commit()
            }
        };
        if let Err(e) = r() && !device_lost(&e) && !BROKEN.swap(true, Ordering::Relaxed) { crate::modules::log(&format!("minimize: the picture can't be moved ({e})")); }
    }
}

impl Drop for Morph { fn drop(&mut self) { unsafe { let _ = DwmUnregisterThumbnail(self.thumb); } } }

/// One moment of the flight, on the screen in pixels; `picture` and `icon` are opacities.
#[derive(Debug)]
struct Frame { x: f32, y: f32, w: f32, h: f32, radius: f32, picture: f32, icon: f32 }

/// `p` 0 = the window at `from` (x, y, width, height), 1 = the icon at `to`, more = the bounce.
fn frame(from: [f32; 4], radius: f32, to: [f32; 4], p: f32) -> Frame {
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let smooth = |a: f32, b: f32, t: f32| { let t = ((t - a) / (b - a)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };
    let (p, over) = (p.clamp(0.0, 1.0), 1.0 + (p - 1.0).max(0.0) * 7.0);
    // the size falls by the same share each moment, and the place follows the size: so it seems to
    // move away evenly instead of falling at the end
    let w = from[2] * (to[2] / from[2]).powf(p);
    let way = if from[2] > to[2] + 1.0 { (from[2] - w) / (from[2] - to[2]) } else { p };
    let h = w * mix(from[3] / from[2], to[3] / to[2], smooth(0.3, 0.9, p));
    let cx = mix(from[0] + from[2] / 2.0, to[0] + to[2] / 2.0, way);
    let cy = mix(from[1] + from[3] / 2.0, to[1] + to[3] / 2.0, way);
    let (w, h) = (w * over, h * over);
    Frame {
        x: cx - w / 2.0, y: cy - h / 2.0, w, h,
        radius: mix(radius, w.min(h) * 0.3, smooth(0.0, 0.75, p)),
        // the icon is there before the content is gone: nothing shines through in between
        picture: 1.0 - smooth(0.68, 0.88, p),
        icon: smooth(0.48, 0.74, p),
    }
}

fn icon_size(look: &Look) -> windows::core::Result<(u32, u32, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT)> {
    unsafe {
        let t: ID3D11Texture2D = look.icon.GetResource()?.cast()?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut d);
        Ok((d.Width, d.Height, d.Format))
    }
}

/// The invisible border around a window that can be resized, measured where the window is visible.
fn border(h: HWND, win: RECT) -> RECT {
    unsafe {
        let mut f = RECT::default();
        if !IsIconic(h).as_bool() && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut f as *mut _ as _, std::mem::size_of::<RECT>() as u32).is_ok() {
            let e = RECT { left: f.left - win.left, top: f.top - win.top, right: win.right - f.right, bottom: win.bottom - f.bottom };
            if [e.left, e.top, e.right, e.bottom].iter().all(|v| (0..60).contains(v)) { return e; }
        }
        let style = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32);
        if !style.contains(WS_THICKFRAME) || !style.contains(WS_CAPTION) { return RECT::default(); }
        let dpi = GetDpiForWindow(h).max(96);
        let b = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) - 1;
        let max = comes_back_maximized(h);
        // a maximized one hangs over the screen's edges on all sides
        let b = if max { b + 1 } else { b };
        RECT { left: b, top: if max { b } else { 0 }, right: b, bottom: b }
    }
}

fn comes_back_maximized(h: HWND) -> bool {
    let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(h, &mut p) }.is_ok() && (p.showCmd == SW_SHOWMAXIMIZED.0 as u32 || p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0)
}

/// Windows 11 rounds a window's corners by 8 pixels at 100 %, a maximized one's not at all.
fn corner(h: HWND) -> f32 { if comes_back_maximized(h) { 0.0 } else { 8.0 * unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0 } }

/// `--test-flight <file>`: a small blue window of our own flies into an orange square, beside
/// itself and for a second. The file says whether Windows offers what this needs, and whether the
/// colours are where they belong; only single points inside that area are looked at.
pub fn self_test(out: &str) {
    use windows::Win32::Graphics::Gdi::*;
    PROVEN.store(true, Ordering::Relaxed);
    let mut lines = vec![format!("flight test, version {}", env!("CARGO_PKG_VERSION"))];
    let r = || -> windows::core::Result<()> {
        unsafe {
            let dev = crate::gfx::Device::new()?;
            let orange: Vec<u8> = [255u8, 140, 0, 255].repeat(64 * 64);
            let icon = crate::gfx::texture_from_rgba(&dev, 64, 64, &orange).ok_or(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            let look = Look { dxgi: dev.dxgi.clone(), ctx: dev.ctx.clone(), icon };
            let make = |ex: WINDOW_EX_STYLE, x: i32, w: i32, h: i32| CreateWindowExW(ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP, x, 100, w, h, None, None, None, None);
            let src = make(WINDOW_EX_STYLE(0), 100, 400, 300)?;
            let _ = ShowWindow(src, SW_SHOWNOACTIVATE);
            let dc = GetDC(Some(src));
            let blue = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0xFF_91_3E));
            FillRect(dc, &RECT { left: 0, top: 0, right: 400, bottom: 300 }, blue);
            ReleaseDC(Some(src), dc);
            let host = make(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, 520, 400, 460)?;
            SetLayeredWindowAttributes(host, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA)?;
            for _ in 0..3 { let _ = DwmFlush(); }
            let win = RECT { left: 520, top: 100, right: 920, bottom: 400 };
            let to = RECT { left: 700, top: 500, right: 740, bottom: 540 };
            let m = Morph::build(host, src, win, (520, 100), &look)?;
            lines.push(format!("picture: {}", if m.is_some() { "yes" } else { "none for this window" }));
            if let Some(m) = &m {
                m.show(0.0, to);
                let _ = ShowWindow(host, SW_SHOWNOACTIVATE);
                for p in [0.0, 0.25, 0.5, 0.6, 0.8, 1.0] {
                    m.show(p, to);
                    for _ in 0..4 { let _ = DwmFlush(); }
                    let f = frame(m.place, m.radius, [700.0, 500.0, 40.0, 40.0], p);
                    let screen = GetDC(None);
                    let at = |x: f32, y: f32| { let c = GetPixel(screen, x as i32, y as i32).0; format!("{:02x}{:02x}{:02x}", c & 255, c >> 8 & 255, c >> 16 & 255) };
                    lines.push(format!("{p}: {:.0}x{:.0} radius {:.0}, middle {}, corner {}, bottom edge {}", f.w, f.h, f.radius,
                        at(f.x + f.w / 2.0, f.y + f.h / 2.0), at(f.x + 1.0, f.y + 1.0), at(f.x + f.w / 2.0, f.y + f.h - 3.0)));
                    ReleaseDC(None, screen);
                }
            }
            drop(m);
            let _ = DestroyWindow(host);
            let _ = DestroyWindow(src);
            let _ = DeleteObject(blue.into());
            Ok(())
        }
    }();
    lines.push(match r { Ok(()) => "done".into(), Err(e) => format!("refused: {e}") });
    let _ = std::fs::write(out, lines.join("\r\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_becomes_its_icon() {
        let (win, icon) = ([100.0, 50.0, 1600.0, 900.0], [1140.0, 1036.0, 40.0, 40.0]);
        let f = frame(win, 8.0, icon, 0.0);
        assert!((f.x, f.y, f.w, f.h) == (100.0, 50.0, 1600.0, 900.0) && f.radius == 8.0 && f.picture == 1.0 && f.icon == 0.0, "{f:?}");
        let f = frame(win, 8.0, icon, 1.0);
        for (a, b) in [f.x, f.y, f.w, f.h].iter().zip(icon) { assert!((a - b).abs() < 0.01, "{f:?}"); }
        assert!(f.picture == 0.0 && f.icon == 1.0 && (f.radius - 12.0).abs() < 0.01);
        // smaller all the way, never a hole between the content and the icon, the radius fits
        let mut before = 1601.0;
        for i in 0..=100 {
            let f = frame(win, 8.0, icon, i as f32 / 100.0);
            assert!(f.w < before && f.radius <= f.w.min(f.h) / 2.0 && 1.0 - (1.0 - f.picture) * (1.0 - f.icon) > 0.85, "{i}: {f:?}");
            before = f.w;
        }
        // the bounce grows around the icon's middle
        let f = frame(win, 8.0, icon, 1.005);
        assert!(f.w > 41.0 && f.w < 43.0 && (f.x + f.w / 2.0 - 1160.0).abs() < 0.01, "{f:?}");
    }
}
