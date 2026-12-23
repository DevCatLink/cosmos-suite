//! App icons for the process lists, read on a worker thread and cached by the app (see App::icon).
//! Store/MSIX apps (Samsung Browser, Claude…) get their package logo through their
//! AppUserModelID in the shell's Apps folder; plain exes get the shell's icon for the exe path.
//! Both go through IShellItemImageFactory, with SHGetFileInfo's icon as the last fallback.

use windows::Win32::Foundation::{CloseHandle, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};
use windows::core::{HSTRING, PWSTR};

/// An icon's RGBA pixels; `premultiplied` says how its alpha is stored.
pub struct Icon { pub premultiplied: bool, pub w: usize, pub h: usize, pub rgba: Vec<u8> }

/// AppUserModelID of a packaged (Store/MSIX) process.
fn aumid(pid: u32) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let r = GetApplicationUserModelId(h, &mut n, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(h);
        if r.0 != 0 || n == 0 { return None; }
        Some(String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]))
    }
}

/// 32 px icon for the app whose root process is `pid` with exe `path`.
pub fn app_icon(pid: u32, path: &str) -> Option<Icon> {
    unsafe {
        let item: Option<IShellItemImageFactory> = match aumid(pid) {
            Some(id) => SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &HSTRING::from(id)).ok(),
            None => None,
        };
        let item = item.or_else(|| SHCreateItemFromParsingName(&HSTRING::from(path), None).ok());
        if let Some(f) = item
            && let Ok(bmp) = f.GetImage(SIZE { cx: 32, cy: 32 }, SIIGBF_ICONONLY) {
                let px = read_bitmap(bmp);
                let _ = DeleteObject(bmp.into());
                if let Some((w, h, rgba)) = px { return Some(Icon { premultiplied: true, w, h, rgba }); }
            }
        file_info_icon(path)
    }
}

/// BGRA bitmap → (w, h, RGBA), top-down.
unsafe fn read_bitmap(bmp: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        if bmp.is_invalid() { return None; }
        let mut bm = BITMAP::default();
        if GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 { return None; }
        let (w, h) = (bm.bmWidth.max(0) as usize, bm.bmHeight.unsigned_abs() as usize);
        if w == 0 || h == 0 { return None; }
        let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32),
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut buf = vec![0u8; w * h * 4];
        let dc = GetDC(None);
        let ok = GetDIBits(dc, bmp, 0, h as u32, Some(buf.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS) != 0;
        ReleaseDC(None, dc);
        if !ok { return None; }
        for c in buf.chunks_exact_mut(4) { c.swap(0, 2); }
        Some((w, h, buf))
    }
}

/// Classic path: the exe's shell icon (SHGetFileInfo), alpha from the mask for old icons.
fn file_info_icon(path: &str) -> Option<Icon> {
    let p = HSTRING::from(path);
    let mut fi = SHFILEINFOW::default();
    unsafe {
        let r = SHGetFileInfoW(&p, FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut fi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if r == 0 || fi.hIcon.is_invalid() { return None; }
        let mut ii = ICONINFO::default();
        let got = GetIconInfo(fi.hIcon, &mut ii).is_ok();
        let _ = DestroyIcon(fi.hIcon);
        if !got { return None; }
        let color = read_bitmap(ii.hbmColor);
        let mask = read_bitmap(ii.hbmMask);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
        let (w, h, mut px) = color?;
        if !px.chunks_exact(4).any(|c| c[3] != 0) {
            // old-style icon: transparency comes from the AND mask (white = transparent)
            for (i, c) in px.chunks_exact_mut(4).enumerate() {
                let transparent = mask.as_ref().is_some_and(|m| m.2.get(i * 4).is_some_and(|&v| v != 0));
                c[3] = if transparent { 0 } else { 255 };
            }
        }
        Some(Icon { premultiplied: false, w, h, rgba: px })
    }
}
