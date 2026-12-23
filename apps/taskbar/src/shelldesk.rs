//! Cosmos Shell: the window behind everything, with your wallpaper. Without Explorer nobody
//! draws it (Cosmos Desktop's widgets and icons sit right above this window).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

const CLASS: windows::core::PCWSTR = w!("GalaxyStudio.Shell.Desktop");
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// This window is the cover of the sign-in (see `cover_sign_in`), not the desktop.
static COVER: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The decoded wallpaper: bitmap, width, height.
    static PICTURE: std::cell::RefCell<Option<(HBITMAP, i32, i32)>> = const { std::cell::RefCell::new(None) };
}

fn screen() -> (i32, i32, i32, i32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}

/// The hidden window (made before we know whether we become the shell).
pub fn create() -> HWND {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&c);
        CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).unwrap_or_default()
    }
}

/// We are the shell: show the wallpaper.
pub fn show(h: HWND) {
    if h.is_invalid() { return; }
    WINDOW.store(h.0 as isize, Ordering::Relaxed);
    load();
    fit(h);
    // at once: the messages of this thread wait until the whole taskbar is loaded, seconds later
    unsafe { let _ = UpdateWindow(h); }
    crate::modules::log(&format!("shell: wallpaper {}", if PICTURE.with(|p| p.borrow().is_some()) { "shown" } else { "not found, plain colour instead" }));
}

/// The very first step after the sign-in, in the watchdog process: until the shell has loaded,
/// Windows shows its plain background colour (a bright blue on the laptop). Covers the screens in
/// black at once, then with the wallpaper, and goes away when the shell's own desktop is up.
pub fn cover_sign_in(started: std::time::Instant) {
    let _ = std::thread::Builder::new().name("sign-in-cover".into()).spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let h = create();
        if h.is_invalid() { return; }
        COVER.store(true, Ordering::Relaxed);
        WINDOW.store(h.0 as isize, Ordering::Relaxed);
        fit(h);
        let _ = UpdateWindow(h);
        let black = started.elapsed().as_millis();
        load();
        let _ = InvalidateRect(Some(h), None, false);
        let _ = UpdateWindow(h);
        crate::modules::log(&format!("shell: sign-in covered after {black} ms, with the wallpaper after {} ms", started.elapsed().as_millis()));
        let shown = std::time::Instant::now();
        // never for long: whatever goes wrong, the screen must not stay covered
        while shown.elapsed().as_secs() < 20 && !desktop_up() && !crate::shellmode::explorer_is_shell() {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&msg); }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        WINDOW.store(0, Ordering::Relaxed);
        let _ = DestroyWindow(h);
        PICTURE.with(|p| { if let Some((b, ..)) = p.borrow_mut().take() { let _ = DeleteObject(b.into()); } });
        crate::modules::log(&format!("shell: sign-in cover gone after {} ms", started.elapsed().as_millis()));
    });
}

/// Is the desktop window of the shell process on the screen?
fn desktop_up() -> bool {
    let mut prev = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, CLASS, None) } {
        if h.is_invalid() { return false; }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
        if pid != std::process::id() && unsafe { IsWindowVisible(h) }.as_bool() { return true; }
        prev = Some(h);
    }
    false
}

/// Has the user a picture as wallpaper (not a plain colour)?
pub fn has_picture() -> bool { file().is_some() }

fn fit(h: HWND) {
    let (x, y, w, hh) = screen();
    unsafe {
        let _ = SetWindowPos(h, Some(if COVER.load(Ordering::Relaxed) { HWND_TOPMOST } else { HWND_BOTTOM }), x, y, w, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(h), None, false);
    }
}

/// Stay behind Cosmos Desktop's windows: they put themselves at the very bottom too. Cheap; called
/// when windows came or went.
pub fn keep_last() {
    let h = HWND(WINDOW.load(Ordering::Relaxed) as _);
    if h.is_invalid() { return; }
    let mut below = unsafe { GetWindow(h, GW_HWNDNEXT) }.ok().filter(|b| !b.is_invalid());
    for _ in 0..64 {
        let Some(b) = below else { return };
        if crate::shell::class_of(b).starts_with("GalaxyStudio.Desktop") {
            unsafe { let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
            return;
        }
        below = unsafe { GetWindow(b, GW_HWNDNEXT) }.ok().filter(|b| !b.is_invalid());
    }
}

/// The wallpaper's file: the user's own, else the copy Windows keeps of it.
fn file() -> Option<std::path::PathBuf> {
    let mut b = [0u16; 260];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr() as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok();
    let own = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]);
    // no wallpaper chosen (a plain colour)
    if ok && own.is_empty() { return None; }
    let copy = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"));
    [Some(std::path::PathBuf::from(own)), copy].into_iter().flatten().find(|p| p.is_file())
}

fn load() {
    let new = file().and_then(|p| decode(&p).ok());
    PICTURE.with(|p| {
        if let Some((old, ..)) = std::mem::replace(&mut *p.borrow_mut(), new) { unsafe { let _ = DeleteObject(old.into()); } }
    });
}

fn decode(p: &std::path::Path) -> windows::core::Result<(HBITMAP, i32, i32)> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let d = f.CreateDecoderFromFilename(&HSTRING::from(p.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = d.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        // no bigger than the largest screen needs: a 50 MP photo would take 200 MB
        let (_, _, sw, sh) = screen();
        let k = ((sw.max(1) as f32 / w.max(1) as f32).max(sh.max(1) as f32 / h.max(1) as f32)).min(1.0);
        let (w, h) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let s = f.CreateBitmapScaler()?;
        s.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&s, &GUID_WICPixelFormat32bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        if let Err(e) = c.CopyPixels(std::ptr::null(), w * 4, px) { let _ = DeleteObject(bmp.into()); return Err(e); }
        Ok((bmp, w as i32, h as i32))
    }
}

/// The part of a `w` x `h` picture that fills a `sw` x `sh` screen without distortion.
fn cover(w: i32, h: i32, sw: i32, sh: i32) -> (i32, i32, i32, i32) {
    let k = (w as f32 / sw.max(1) as f32).min(h as f32 / sh.max(1) as f32);
    let (cw, ch) = (((sw as f32 * k).round() as i32).clamp(1, w), ((sh as f32 * k).round() as i32).clamp(1, h));
    ((w - cw) / 2, (h - ch) / 2, cw, ch)
}

fn paint(h: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        let (ox, oy, ..) = screen();
        for (_, r, ..) in crate::appbar::monitors() {
            let at = RECT { left: r.left - ox, top: r.top - oy, right: r.right - ox, bottom: r.bottom - oy };
            let drawn = PICTURE.with(|p| {
                let Some((bmp, w, hh)) = *p.borrow() else { return false };
                let (x, y, cw, ch) = cover(w, hh, at.right - at.left, at.bottom - at.top);
                let mem = CreateCompatibleDC(Some(dc));
                let old = SelectObject(mem, bmp.into());
                SetStretchBltMode(dc, HALFTONE);
                let ok = StretchBlt(dc, at.left, at.top, at.right - at.left, at.bottom - at.top, Some(mem), x, y, cw, ch, SRCCOPY).as_bool();
                SelectObject(mem, old);
                let _ = DeleteDC(mem);
                ok
            });
            if !drawn {
                // (the cover's first moment, before the picture is read: black)
                if COVER.load(Ordering::Relaxed) && has_picture() { FillRect(dc, &at, HBRUSH(GetStockObject(BLACK_BRUSH).0)); }
                else { FillRect(dc, &at, GetSysColorBrush(COLOR_DESKTOP)); }
            }
        }
        let _ = EndPaint(h, &ps);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ours = WINDOW.load(Ordering::Relaxed) == h.0 as isize;
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_PAINT if ours => { paint(h); return LRESULT(0); }
        // (read again: it was made for the size of the screens before)
        WM_DISPLAYCHANGE if ours => { load(); fit(h); }
        WM_SETTINGCHANGE if ours && w.0 as u32 == SPI_SETDESKWALLPAPER.0 => { load(); unsafe { let _ = InvalidateRect(Some(h), None, false); } }
        _ => {}
    }
    unsafe { DefWindowProcW(h, msg, w, l) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cover_keeps_the_shape() {
        assert_eq!(super::cover(3840, 2160, 1920, 1080), (0, 0, 3840, 2160));
        assert_eq!(super::cover(1000, 1000, 1920, 1080), (0, 218, 1000, 563));
        assert_eq!(super::cover(4000, 1000, 1000, 1000), (1500, 0, 1000, 1000));
    }
}
