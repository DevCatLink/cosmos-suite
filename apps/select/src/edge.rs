//! The One UI-style edge handle: a slim blue pill on the screen edge. Tap it to select; drag it
//! up or down to move it. It is a per-pixel-alpha layered window drawn once on the CPU (no GPU,
//! no timers); the area around the pill has alpha 1 so it is still easy to hit with a finger.
//! It never takes focus, and hides while a full-screen app (video, game, slideshow) is in front.

use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Side;

pub struct Edge {
    pub hwnd: HWND,
    /// Pointer y (screen) and window top when the press started.
    press: Option<(i32, i32)>,
    pub moved: bool,
    /// Hidden while a full-screen window is in front / while the overlay is open.
    pub hidden_fullscreen: bool,
    pub hidden_overlay: bool,
    size: (i32, i32),
}

/// Work area of the primary monitor.
fn work_area() -> RECT {
    let mut r = RECT::default();
    unsafe { let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    r
}

/// A window top that keeps `h` pixels inside the work area. (Not `clamp`: that panics when the area
/// is smaller than the handle, e.g. while the displays are being switched.)
fn keep_inside(y: i32, top: i32, bottom: i32, h: i32) -> i32 { y.min(bottom - h).max(top) }

impl Edge {
    pub fn new(hwnd: HWND) -> Edge {
        Edge { hwnd, press: None, moved: false, hidden_fullscreen: false, hidden_overlay: false, size: (0, 0) }
    }

    /// Position and draw for the side and height fraction.
    pub fn place(&mut self, side: Side, pos: f32) {
        let s = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
        let (w, h) = ((22.0 * s).round() as i32, (96.0 * s).round() as i32);
        let wa = work_area();
        let x = if side == Side::Right { wa.right - w } else { wa.left };
        let y = keep_inside(wa.top + ((wa.bottom - wa.top) as f32 * pos) as i32 - h / 2, wa.top, wa.bottom, h);
        self.size = (w, h);
        self.paint(side, s, x, y);
        self.update_visibility();
    }

    fn paint(&self, side: Side, s: f32, x: i32, y: i32) {
        let (w, h) = self.size;
        let mut px = vec![0u8; (w * h * 4) as usize];
        // capsule: 6 px wide, inset 3 px from the screen edge, with a soft glow
        let pill_w = 6.0 * s;
        let inset = 3.0 * s;
        let cx = if side == Side::Right { w as f32 - inset - pill_w / 2.0 } else { inset + pill_w / 2.0 };
        let r = pill_w / 2.0;
        let (top, bottom) = (8.0 * s + r, h as f32 - 8.0 * s - r);
        for yy in 0..h {
            for xx in 0..w {
                let (fx, fy) = (xx as f32 + 0.5, yy as f32 + 0.5);
                let d = ((fx - cx).powi(2) + (fy - fy.clamp(top, bottom)).powi(2)).sqrt() - r;
                let body = (0.5 - d).clamp(0.0, 1.0);
                let glow = (1.0 - d.max(0.0) / (6.0 * s)).clamp(0.0, 1.0).powi(2) * 0.35;
                let a = (body * 0.92 + glow * (1.0 - body)).max(1.0 / 255.0);
                let o = ((yy * w + xx) * 4) as usize;
                // Cosmos AI gradient, top #7C5CFF → bottom #3E91FF (BGRA, premultiplied)
                let t = ((fy - top) / (bottom - top).max(1.0)).clamp(0.0, 1.0);
                px[o] = (255.0 * a) as u8;
                px[o + 1] = ((92.0 + (145.0 - 92.0) * t) * a) as u8;
                px[o + 2] = ((124.0 + (62.0 - 124.0) * t) * a) as u8;
                px[o + 3] = (255.0 * a).round().max(1.0) as u8;
            }
        }
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            if let Ok(bmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
                let old = SelectObject(mem, bmp.into());
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                let pt = POINT { x, y };
                let sz = SIZE { cx: w, cy: h };
                let src = POINT::default();
                let _ = UpdateLayeredWindow(self.hwnd, Some(screen), Some(&pt), Some(&sz), Some(mem), Some(&src), Default::default(), Some(&blend), ULW_ALPHA);
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
            }
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
        }
    }

    pub fn update_visibility(&self) {
        let show = !self.hidden_fullscreen && !self.hidden_overlay;
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if show { let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        }
    }

    pub fn visible(&self) -> bool { unsafe { IsWindowVisible(self.hwnd).as_bool() } }

    pub fn press(&mut self, screen_y: i32) {
        let mut r = RECT::default();
        unsafe { let _ = GetWindowRect(self.hwnd, &mut r); SetCapture(self.hwnd); }
        self.press = Some((screen_y, r.top));
        self.moved = false;
    }

    /// Returns true while dragging.
    pub fn drag(&mut self, screen_y: i32) -> bool {
        let Some((y0, top0)) = self.press else { return false };
        let s = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
        if !self.moved && (screen_y - y0).abs() < (8.0 * s) as i32 { return false; }
        self.moved = true;
        let wa = work_area();
        let top = keep_inside(top0 + screen_y - y0, wa.top, wa.bottom, self.size.1);
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
            let _ = SetWindowPos(self.hwnd, None, r.left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        true
    }

    /// Release: Some(new height fraction) after a drag, None after a tap.
    pub fn release(&mut self) -> Option<f32> {
        unsafe { let _ = ReleaseCapture(); }
        self.press.take()?;
        if !self.moved { return None; }
        let mut r = RECT::default();
        unsafe { let _ = GetWindowRect(self.hwnd, &mut r); }
        let wa = work_area();
        Some((((r.top + r.bottom) / 2 - wa.top) as f32 / (wa.bottom - wa.top).max(1) as f32).clamp(0.0, 1.0))
    }
}

/// Is the foreground window covering its whole monitor (and not the desktop)?
pub fn foreground_is_fullscreen() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == GetShellWindow() || fg == GetDesktopWindow() { return false; }
        let mut class = [0u16; 32];
        let n = GetClassNameW(fg, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if class == "WorkerW" || class == "Progman" || class.starts_with("GalaxyStudio.Select") { return false; }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() { return false; }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() { return false; }
        r.left <= mi.rcMonitor.left && r.top <= mi.rcMonitor.top && r.right >= mi.rcMonitor.right && r.bottom >= mi.rcMonitor.bottom
    }
}

#[cfg(test)]
mod tests {
    use super::keep_inside;

    #[test]
    fn handle_stays_inside() {
        assert_eq!(keep_inside(-50, 0, 1000, 96), 0);
        assert_eq!(keep_inside(990, 0, 1000, 96), 904);
        assert_eq!(keep_inside(300, 0, 1000, 96), 300);
        // no work area at all (display switching): used to panic
        assert_eq!(keep_inside(-48, 0, 0, 96), 0);
    }
}
