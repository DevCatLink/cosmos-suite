//! Screen sources, both change-driven (nothing changes = no frames = no work):
//! - [`Dupl`]: DXGI Desktop Duplication of one output (the virtual monitor, or the laptop screen
//!   for mirror mode). Gives dirty rectangles and the cursor separately from the picture, so the
//!   tablet draws the cursor itself and it stays smooth at any frame rate.
//! - [`WinCap`]: Windows.Graphics.Capture of a single window ("Send window to tablet"); the
//!   cursor is part of the picture there.
//!
//! Each copies the newest picture into `latest` (BGRA, shader-readable) and returns at once, so
//! the OS never waits on us.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

/// Cursor image, straight RGBA.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape { pub w: u32, pub h: u32, pub hx: i32, pub hy: i32, pub rgba: Vec<u8> }

#[derive(Default)]
pub struct Captured {
    /// `latest` holds a new picture.
    pub frame: bool,
    /// Changed pixels (dirty rectangles), for the perf log.
    pub dirty_px: u64,
    /// New cursor position (output pixels) and visibility.
    pub pointer: Option<(i32, i32, bool)>,
    pub shape: Option<Shape>,
    /// The source changed size (window resized): restart the stream.
    pub resized: Option<(u32, u32)>,
}

pub enum CapErr {
    /// Temporary (mode change, secure desktop, UAC prompt): recreate the source and go on.
    Retry(String),
    /// The source is gone (window closed).
    Gone(String),
}

/// A BGRA texture we own + a view for the NV12 converter.
pub struct Latest { pub tex: ID3D11Texture2D, pub srv: ID3D11ShaderResourceView, pub w: u32, pub h: u32 }

impl Latest {
    fn new(device: &ID3D11Device, w: u32, h: u32) -> windows::core::Result<Latest> {
        let td = D3D11_TEXTURE2D_DESC {
            Width: w.max(2), Height: h.max(2), MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
        };
        unsafe {
            let mut t = None;
            device.CreateTexture2D(&td, None, Some(&mut t))?;
            let tex = t.unwrap();
            let mut v = None;
            device.CreateShaderResourceView(&tex, None, Some(&mut v))?;
            Ok(Latest { tex, srv: v.unwrap(), w, h })
        }
    }
}

// ------------------------------------------------------------------ Desktop Duplication

/// Find the DXGI adapter + output for a GDI display name (`\\.\DISPLAY2`).
pub fn find_output(gdi_name: &str) -> Option<(IDXGIAdapter1, IDXGIOutput1)> {
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let mut j = 0;
            while let Ok(o) = a.EnumOutputs(j) {
                j += 1;
                let Ok(d) = o.GetDesc() else { continue };
                let n = d.DeviceName.iter().position(|&c| c == 0).unwrap_or(32);
                if String::from_utf16_lossy(&d.DeviceName[..n]).eq_ignore_ascii_case(gdi_name) {
                    return Some((a, o.cast().ok()?));
                }
            }
        }
        None
    }
}

pub struct Dupl {
    dupl: IDXGIOutputDuplication,
    pub latest: Latest,
    rects: Vec<RECT>,
}

impl Dupl {
    pub fn new(device: &ID3D11Device, output: &IDXGIOutput1) -> Result<Dupl, String> {
        let e = |r: windows::core::Error| format!("Desktop Duplication: {}", r.message());
        unsafe {
            // DuplicateOutput1 hands out BGRA even when the desktop is HDR / 10-bit
            let dupl = match output.cast::<IDXGIOutput5>() {
                Ok(o5) => o5.DuplicateOutput1(device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM]).or_else(|_| output.DuplicateOutput(device)),
                Err(_) => output.DuplicateOutput(device),
            }.map_err(e)?;
            let d = dupl.GetDesc();
            let latest = Latest::new(device, d.ModeDesc.Width, d.ModeDesc.Height).map_err(e)?;
            Ok(Dupl { dupl, latest, rects: vec![RECT::default(); 64] })
        }
    }

    pub fn next(&mut self, ctx: &ID3D11DeviceContext, timeout_ms: u32) -> Result<Captured, CapErr> {
        let mut out = Captured::default();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        unsafe {
            if let Err(e) = self.dupl.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                return if e.code() == DXGI_ERROR_WAIT_TIMEOUT { Ok(out) } else { Err(CapErr::Retry(e.message().to_string())) };
            }
            if info.LastPresentTime != 0 && info.AccumulatedFrames > 0 {
                if let Some(tex) = res.as_ref().and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                    ctx.CopyResource(&self.latest.tex, &tex);
                    out.frame = true;
                    let mut need = 0u32;
                    let cap = (self.rects.len() * std::mem::size_of::<RECT>()) as u32;
                    if self.dupl.GetFrameDirtyRects(cap, self.rects.as_mut_ptr(), &mut need).is_ok() {
                        let n = need as usize / std::mem::size_of::<RECT>();
                        out.dirty_px = self.rects[..n].iter().map(|r| ((r.right - r.left).max(0) as u64) * ((r.bottom - r.top).max(0) as u64)).sum();
                    } else {
                        // more rectangles than our buffer: grow for next time, count it as a full frame
                        self.rects.resize((need as usize / std::mem::size_of::<RECT>()).max(64), RECT::default());
                        out.dirty_px = self.latest.w as u64 * self.latest.h as u64;
                    }
                }
            }
            if info.LastMouseUpdateTime != 0 {
                let p = info.PointerPosition;
                out.pointer = Some((p.Position.x, p.Position.y, p.Visible.as_bool()));
            }
            if info.PointerShapeBufferSize > 0 {
                let mut buf = vec![0u8; info.PointerShapeBufferSize as usize];
                let (mut need, mut si) = (0u32, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
                if self.dupl.GetFramePointerShape(buf.len() as u32, buf.as_mut_ptr() as _, &mut need, &mut si).is_ok() {
                    out.shape = shape_rgba(&buf, &si);
                }
            }
            let _ = self.dupl.ReleaseFrame();
        }
        Ok(out)
    }
}

/// Desktop Duplication cursor formats -> straight RGBA.
fn shape_rgba(buf: &[u8], si: &DXGI_OUTDUPL_POINTER_SHAPE_INFO) -> Option<Shape> {
    let (w, pitch) = (si.Width as usize, si.Pitch as usize);
    let mut h = si.Height as usize;
    let mut rgba = Vec::new();
    match si.Type {
        1 => {
            // monochrome: AND mask rows, then XOR mask rows, 1 bit per pixel
            h /= 2;
            rgba.reserve(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    let bit = |row: usize| (buf.get(row * pitch + x / 8).copied().unwrap_or(0) >> (7 - (x % 8))) & 1;
                    let (and, xor) = (bit(y), bit(y + h));
                    rgba.extend_from_slice(match (and, xor) {
                        (0, 0) => &[0, 0, 0, 255],
                        (0, 1) => &[255, 255, 255, 255],
                        (1, 0) => &[0, 0, 0, 0],
                        _ => &[0, 0, 0, 200], // "invert screen": a dark pixel reads on any background
                    });
                }
            }
        }
        2 | 4 => {
            let masked = si.Type == 4;
            rgba.reserve(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    let i = y * pitch + x * 4;
                    let &[b, g, r, a] = buf.get(i..i + 4)? else { return None };
                    if masked {
                        // alpha 0: opaque colour; alpha 0xFF: XOR with the screen (shown when non-black)
                        let opaque = a == 0 || (r | g | b) != 0;
                        rgba.extend_from_slice(&[r, g, b, if opaque { 255 } else { 0 }]);
                    } else {
                        rgba.extend_from_slice(&[r, g, b, a]);
                    }
                }
            }
        }
        _ => return None,
    }
    Some(Shape { w: w as u32, h: h as u32, hx: si.HotSpot.x, hy: si.HotSpot.y, rgba })
}

// ------------------------------------------------------------------ one window (Windows.Graphics.Capture)

pub struct WinCap {
    hwnd: isize,
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    d3d: IDirect3DDevice,
    device: ID3D11Device,
    size: SizeInt32,
    pub latest: Latest,
    signal: Arc<(Mutex<bool>, Condvar)>,
}

impl WinCap {
    pub fn new(device: &ID3D11Device, hwnd: isize) -> Result<WinCap, String> {
        let e = |r: windows::core::Error| format!("Window capture: {}", r.message());
        unsafe {
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(e)?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(HWND(hwnd as _)).map_err(e)?;
            let dxgi: IDXGIDevice = device.cast().map_err(e)?;
            let d3d: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi).map_err(e)?.cast().map_err(e)?;
            let size = item.Size().map_err(e)?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&d3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size).map_err(e)?;
            let signal = Arc::new((Mutex::new(false), Condvar::new()));
            let s2 = signal.clone();
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                *s2.0.lock().unwrap() = true;
                s2.1.notify_one();
                Ok(())
            })).map_err(e)?;
            let session = pool.CreateCaptureSession(&item).map_err(e)?;
            // the yellow border can only be hidden with the user's capture consent (Windows 11); keep it otherwise
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetIsCursorCaptureEnabled(true);
            session.StartCapture().map_err(e)?;
            let latest = Latest::new(device, size.Width as u32, size.Height as u32).map_err(e)?;
            Ok(WinCap { hwnd, _item: item, pool, session, d3d, device: device.clone(), size, latest, signal })
        }
    }

    pub fn next(&mut self, ctx: &ID3D11DeviceContext, timeout_ms: u32) -> Result<Captured, CapErr> {
        let mut out = Captured::default();
        {
            let (m, cv) = &*self.signal;
            let mut g = m.lock().unwrap();
            if !*g { g = cv.wait_timeout(g, Duration::from_millis(timeout_ms as u64)).unwrap().0; }
            if !*g {
                let alive = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(HWND(self.hwnd as _))).as_bool() };
                return if alive { Ok(out) } else { Err(CapErr::Gone("The window was closed".into())) };
            }
            *g = false;
        }
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() { newest = Some(f); }
        let Some(f) = newest else { return Ok(out) };
        let e = |r: windows::core::Error| CapErr::Retry(r.message().to_string());
        let cs = f.ContentSize().map_err(e)?;
        if cs.Width != self.size.Width || cs.Height != self.size.Height {
            self.size = cs;
            self.pool.Recreate(&self.d3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, cs).map_err(e)?;
            self.latest = Latest::new(&self.device, cs.Width.max(2) as u32, cs.Height.max(2) as u32).map_err(e)?;
            out.resized = Some((cs.Width as u32, cs.Height as u32));
            return Ok(out);
        }
        unsafe {
            let access: IDirect3DDxgiInterfaceAccess = f.Surface().map_err(e)?.cast().map_err(e)?;
            let tex: ID3D11Texture2D = access.GetInterface().map_err(e)?;
            let b = D3D11_BOX { left: 0, top: 0, front: 0, right: self.latest.w, bottom: self.latest.h, back: 1 };
            ctx.CopySubresourceRegion(&self.latest.tex, 0, 0, 0, 0, &tex, 0, Some(&b));
        }
        out.frame = true;
        out.dirty_px = self.latest.w as u64 * self.latest.h as u64;
        Ok(out)
    }
}

impl Drop for WinCap {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_cursor_data_is_refused() {
        let si = DXGI_OUTDUPL_POINTER_SHAPE_INFO { Type: 2, Width: 2, Height: 2, Pitch: 8, ..Default::default() };
        assert!(shape_rgba(&[0; 12], &si).is_none());
        assert_eq!(shape_rgba(&[1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4], &si).unwrap().rgba[..4], [3, 2, 1, 4]);
    }
}
