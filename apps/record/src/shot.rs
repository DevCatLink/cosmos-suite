//! Freezing the screen for screenshots and the picker: the monitor under the pointer is copied
//! with DXGI Desktop Duplication (a GPU copy of what DWM last composed; no capture border), with a
//! GDI BitBlt fallback for rotated displays, remote sessions or a failing driver. Our own toolbar
//! and cards are excluded from capture, so they never end up in the picture. Also lists the
//! windows on that monitor for "pick a window". The process is per-monitor DPI aware (manifest),
//! so everything is in physical pixels.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;
use windows::core::{Interface, Result};

use galaxy_gfx::Device;
use crate::imaging::Bgra;

pub struct Shot { pub img: Bgra }

/// The monitor the pointer is on (where the user is looking).
pub fn monitor_at_cursor() -> (HMONITOR, RECT) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        (mon, mi.rcMonitor)
    }
}

pub fn capture(dev: Option<&Device>, mon: HMONITOR, rect: RECT) -> Option<Shot> {
    if let Some(img) = dev.and_then(|d| unsafe { duplicate(d, mon) }.ok()) { return Some(Shot { img }); }
    Some(Shot { img: unsafe { gdi(rect) }? })
}

unsafe fn duplicate(dev: &Device, mon: HMONITOR) -> Result<Bgra> {
    unsafe {
        let adapter = dev.dxgi.GetAdapter()?;
        let mut found = None;
        for i in 0.. {
            let Ok(out) = adapter.EnumOutputs(i) else { break };
            let d = out.GetDesc()?;
            if d.Monitor == mon { found = Some((out, d)); break; }
        }
        let Some((out, desc)) = found else { return Err(windows::core::Error::empty()) };
        // Duplication hands over the unrotated scan-out surface; GDI handles portrait displays.
        if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
            return Err(windows::core::Error::empty());
        }
        let dup = match out.cast::<IDXGIOutput5>() {
            Ok(o5) => o5.DuplicateOutput1(&dev.device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])?,
            Err(_) => out.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev.device)?,
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res = None;
        dup.AcquireNextFrame(200, &mut info, &mut res)?;
        // never panic here: hosted, a panic would take Cosmos Taskbar down with it
        let Some(res) = res else { let _ = dup.ReleaseFrame(); return Err(windows::core::Error::empty()) };
        let tex: ID3D11Texture2D = res.cast()?;
        let mut td = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut td);
        if td.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            let _ = dup.ReleaseFrame();
            return Err(windows::core::Error::empty());
        }
        let sd = D3D11_TEXTURE2D_DESC {
            Width: td.Width, Height: td.Height, MipLevels: 1, ArraySize: 1, Format: td.Format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0,
        };
        let mut staging = None;
        dev.device.CreateTexture2D(&sd, None, Some(&mut staging))?;
        let Some(staging) = staging else { let _ = dup.ReleaseFrame(); return Err(windows::core::Error::empty()) };
        dev.ctx.CopyResource(&staging, &tex);
        let _ = dup.ReleaseFrame();
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        dev.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let (w, h) = (td.Width, td.Height);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            let src = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w as usize * 4);
            px[y * w as usize * 4..(y + 1) * w as usize * 4].copy_from_slice(src);
        }
        dev.ctx.Unmap(&staging, 0);
        let img = opaque(Bgra { w, h, px });
        // Some drivers hand out an empty first frame; GDI is the safe answer then.
        if looks_black(&img) { return Err(windows::core::Error::empty()); }
        Ok(img)
    }
}

unsafe fn gdi(r: RECT) -> Option<Bgra> {
    unsafe {
        let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let mut out = None;
        if let Some(bmp) = bmp {
            let old = SelectObject(mem, bmp.into());
            if BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT).is_ok() {
                let px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                out = Some(opaque(Bgra { w: w as u32, h: h as u32, px }));
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

fn opaque(mut img: Bgra) -> Bgra {
    for p in img.px.chunks_exact_mut(4) { p[3] = 255; }
    img
}

fn looks_black(img: &Bgra) -> bool {
    let n = img.px.len() / 4;
    (0..256).all(|i| {
        let o = (i * 7919 % n.max(1)) * 4;
        img.px[o] == 0 && img.px[o + 1] == 0 && img.px[o + 2] == 0
    })
}

/// Visible top-level windows overlapping `mon` (front to back), monitor-relative, excluding our
/// own process and the desktop/taskbar.
pub fn windows_on(mon: RECT) -> Vec<crate::ui::picker::WinInfo> {
    struct Ctx { mon: RECT, out: Vec<crate::ui::picker::WinInfo>, me: u32 }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let c = unsafe { &mut *(l.0 as *mut Ctx) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() { return BOOL(1); }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 { return BOOL(1); }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if cloaked != 0 { return BOOL(1); }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == c.me { return BOOL(1); }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, &mut cls);
            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") { return BOOL(1); }
            let mut r = RECT::default();
            if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, std::mem::size_of::<RECT>() as u32).is_err() { return BOOL(1); }
            let (x0, y0) = (r.left.max(c.mon.left), r.top.max(c.mon.top));
            let (x1, y1) = (r.right.min(c.mon.right), r.bottom.min(c.mon.bottom));
            if x1 - x0 < 40 || y1 - y0 < 40 { return BOOL(1); }
            let mut title = [0u16; 256];
            let tn = GetWindowTextW(h, &mut title);
            let title = String::from_utf16_lossy(&title[..tn.max(0) as usize]);
            c.out.push(crate::ui::picker::WinInfo { hwnd: h.0 as isize, px: [x0 - c.mon.left, y0 - c.mon.top, x1 - x0, y1 - y0], title });
        }
        BOOL(1)
    }
    let mut c = Ctx { mon, out: Vec::new(), me: std::process::id() };
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut c as *mut Ctx as isize)); }
    c.out
}
