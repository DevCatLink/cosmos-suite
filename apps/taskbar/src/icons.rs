//! App icons, loaded off the UI thread (EcoQoS) and kept as GPU textures.
//! Sources, best first: the Start-menu entry of the AUMID (`shell:AppsFolder\<AUMID>`, gives UWP
//! logos), the exe's own icon at the exact pixel size (IShellItemImageFactory), the window's icon
//! (WM_GETICON / GCLP_HICON). The loader also reports a friendly app name.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

use crate::gfx::{Device, texture_from_rgba};
use std::time::{Duration, Instant};

pub struct Request { pub key: String, pub aumid: Option<String>, pub exe: Option<String>, pub hwnd: isize, pub px: u32, pub thumb: Option<String> }

/// `weak`: only a generic stand-in was found (an exe without icon resources whose window has
/// no icon yet, e.g. a winit app that sets it after creating the window): asked again later.
struct Done { key: String, px: u32, img: Option<(u32, u32, Vec<u8>)>, name: Option<String>, weak: bool }

pub struct Icons {
    tx: Sender<Request>,
    done: Arc<Mutex<Vec<Done>>>,
    /// key → (texture id, pixel size it was loaded at)
    by_key: HashMap<String, (u64, u32)>,
    pending: HashMap<String, u32>,
    /// texture id → GPU texture, shared with every window's painter.
    pub textures: HashMap<u64, ID3D11ShaderResourceView>,
    sizes: HashMap<u64, (u32, u32)>,
    next_id: u64,
    /// Keys with a stand-in icon, and when to ask again (1 s, then 3 s after the first load).
    /// Nothing found for these, and when.
    missing: HashMap<String, Instant>,
    retry: HashMap<String, (Instant, u8)>,
    /// exe → (modified time, size) when its icon was loaded: an updated exe gets a fresh icon.
    stamps: HashMap<String, (std::time::SystemTime, u64)>,
}

impl Icons {
    /// `notify` is posted `msg` when icons are ready.
    pub fn new(notify: HWND, msg: u32) -> Self {
        let (tx, rx) = channel::<Request>();
        let done = Arc::new(Mutex::new(Vec::new()));
        let d2 = done.clone();
        let target = notify.0 as isize;
        std::thread::Builder::new().name("icons".into()).spawn(move || worker(rx, d2, target, msg)).ok();
        Icons { tx, done, by_key: HashMap::new(), pending: HashMap::new(), textures: HashMap::new(), sizes: HashMap::new(), next_id: 1, missing: HashMap::new(), retry: HashMap::new(), stamps: HashMap::new() }
    }

    /// Texture for a group, asking the loader if it is missing or was loaded for another DPI.
    pub fn get(&mut self, key: &str, aumid: Option<&str>, exe: Option<&str>, hwnd: isize, px: u32) -> Option<egui::TextureId> {
        let have = self.by_key.get(key).copied();
        let again = self.retry.get(key).is_some_and(|r| Instant::now() >= r.0);
        if again && let Some(r) = self.retry.get_mut(key) { r.0 = Instant::now() + Duration::from_secs(3600); }
        // (a bigger one is fine: two places that show the same app in different sizes would otherwise
        // replace each other's icon for ever)
        if (again || have.is_none_or(|(_, p)| p < px)) && self.pending.get(key) != Some(&px) && !self.is_missing(key) {
            self.pending.insert(key.to_string(), px);
            let _ = self.tx.send(Request { key: key.into(), aumid: aumid.map(Into::into), exe: exe.map(Into::into), hwnd, px, thumb: None });
        }
        have.map(|(id, _)| egui::TextureId::User(id))
    }

    /// There was no icon a moment ago. Asking again on every frame would keep the bar drawing.
    fn is_missing(&self, key: &str) -> bool { self.missing.get(key).is_some_and(|t| t.elapsed() < Duration::from_secs(20)) }

    /// Picture thumbnail of a file (Cosmos Index photo results), same cache.
    pub fn get_thumb(&mut self, path: &str, px: u32) -> Option<egui::TextureId> {
        let key = format!("thumb:{path}");
        let have = self.by_key.get(&key).copied();
        if have.is_none() && !self.pending.contains_key(&key) && !self.is_missing(&key) {
            self.pending.insert(key.clone(), px);
            let _ = self.tx.send(Request { key: key.clone(), aumid: None, exe: None, hwnd: 0, px, thumb: Some(path.into()) });
        }
        have.map(|(id, _)| egui::TextureId::User(id))
    }

    /// UV rect that crops a texture to its centred square (photo thumbnails in a grid).
    pub fn square_uv(&self, t: egui::TextureId) -> egui::Rect {
        let full = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let egui::TextureId::User(id) = t else { return full };
        let Some(&(w, h)) = self.sizes.get(&id) else { return full };
        let (w, h) = (w as f32, h as f32);
        if w > h { let m = (1.0 - h / w) / 2.0; egui::Rect::from_min_max(egui::pos2(m, 0.0), egui::pos2(1.0 - m, 1.0)) }
        else { let m = (1.0 - w / h) / 2.0; egui::Rect::from_min_max(egui::pos2(0.0, m), egui::pos2(1.0, 1.0 - m)) }
    }

    /// Texture straight from an icon handle we own (tray icons), cached under `key`.
    pub fn from_hicon(&mut self, dev: &Device, key: &str, hicon: isize) -> Option<egui::TextureId> {
        if let Some((id, _)) = self.by_key.get(key) { return Some(egui::TextureId::User(*id)); }
        let (w, h, rgba) = icon_rgba(HICON(hicon as _))?;
        let srv = texture_from_rgba(dev, w, h, &rgba)?;
        self.next_id += 1;
        let id = self.next_id;
        self.textures.insert(id, srv);
        self.sizes.insert(id, (w, h));
        self.by_key.insert(key.to_string(), (id, w));
        Some(egui::TextureId::User(id))
    }

    /// Texture for a key if it is already loaded (no request).
    pub fn peek(&self, key: &str) -> Option<egui::TextureId> { self.by_key.get(key).map(|(id, _)| egui::TextureId::User(*id)) }

    /// Forget icons of exes that changed on disk since they were loaded (an app update brings a
    /// new icon). Called when the window list is rebuilt, not per frame.
    pub fn refresh_changed(&mut self, exes: &[(&str, &str)]) {
        for (key, exe) in exes {
            let Some(m) = std::fs::metadata(exe).ok() else { continue };
            let stamp = (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len());
            match self.stamps.get(*exe) {
                Some(s) if *s == stamp => {}
                Some(_) => { self.forget(key); self.retry.remove(*key); self.stamps.insert(exe.to_string(), stamp); }
                None => { self.stamps.insert(exe.to_string(), stamp); }
            }
        }
    }

    /// Move finished icons onto the GPU. Returns friendly names learned on the way.
    /// A valid icon is never replaced by an empty one, and a stand-in never replaces a real icon.
    pub fn collect(&mut self, dev: &Device) -> Vec<(String, String)> {
        let done = std::mem::take(&mut *self.done.lock().unwrap());
        let mut names = Vec::new();
        for d in done {
            if self.pending.get(&d.key) == Some(&d.px) { self.pending.remove(&d.key); }
            if let Some(n) = d.name { names.push((d.key.clone(), n)); }
            if d.weak {
                // ask again 1 s and 3 s later (the window may set its icon after it appeared)
                let n = self.retry.get(&d.key).map_or(0, |r| r.1);
                if n < 2 { self.retry.insert(d.key.clone(), (Instant::now() + Duration::from_secs(if n == 0 { 1 } else { 3 }), n + 1)); }
                if self.by_key.contains_key(&d.key) { continue; } // keep the better one we have
            } else { self.retry.remove(&d.key); }
            let Some((w, h, rgba)) = d.img else { if !d.weak { self.missing.insert(d.key, Instant::now()); } continue };
            self.missing.remove(&d.key);
            let Some(srv) = texture_from_rgba(dev, w, h, &rgba) else { continue };
            let id = match self.by_key.get(&d.key) { Some((id, _)) => *id, None => { self.next_id += 1; self.next_id } };
            self.textures.insert(id, srv);
            self.sizes.insert(id, (w, h));
            self.by_key.insert(d.key, (id, d.px));
        }
        names
    }

    /// Bounded cache: forget icons of apps no longer on the bar once it grows past 96.
    pub fn trim(&mut self, live: &[&str]) {
        if self.by_key.len() <= 96 { return; }
        let dead: Vec<String> = self.by_key.keys().filter(|k| !live.contains(&k.as_str())).cloned().collect();
        for k in dead { self.forget(&k); }
    }

    fn forget(&mut self, key: &str) { if let Some((id, _)) = self.by_key.remove(key) { self.textures.remove(&id); self.sizes.remove(&id); } }

    /// The graphics device was replaced: every picture is loaded again.
    pub fn renew(&mut self) {
        self.textures.clear();
        self.sizes.clear();
        self.by_key.clear();
        self.retry.clear();
        self.missing.clear();
    }
}

fn worker(rx: Receiver<Request>, done: Arc<Mutex<Vec<Done>>>, notify: isize, msg: u32) {
    crate::power::eco_thread();
    unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
    disk::prune();
    while let Ok(r) = rx.recv() {
        let px = r.px.clamp(16, 256);
        // an app's icon from an earlier run (the shell calls below cost 10–80 ms each at start)
        let cached = if r.thumb.is_none() { disk::path(r.exe.as_deref(), r.aumid.as_deref(), px) } else { None };
        if let Some((img, name)) = cached.as_ref().and_then(disk::load) {
            done.lock().unwrap().push(Done { key: r.key, px: r.px, img: Some(img), name, weak: false });
            unsafe { let _ = PostMessageW(Some(HWND(notify as _)), msg, WPARAM(0), LPARAM(0)); }
            continue;
        }
        let mut name = None;
        let mut img = None;
        let mut weak = false;
        // only icons from the exe or the Start menu entry are kept on disk (window icons change)
        let mut keep = false;
        // (without an extension the shell doesn't know a picture: Cosmos Music's covers)
        if let Some(t) = r.thumb.as_ref().filter(|t| std::path::Path::new(t).extension().is_none()) { img = decode_file(t, px); }
        else if let Some(t) = &r.thumb { img = shell_image_flags(t, px, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK).or_else(|| shell_image(t, px)); }
        // A desktop app's own exe icon first (sharp at any size; an app's AUMID without a Start
        // menu entry, e.g. "GalaxyStudio.Video", gives the shell's generic window icon instead).
        // Packaged apps (WindowsApps, ApplicationFrameHost) and exes without icon resources go
        // through their Start-menu entry, then the window's own icon.
        let desktop_exe = r.exe.as_deref().filter(|e| { let l = e.to_lowercase(); !l.contains("\\windowsapps\\") && !l.ends_with("applicationframehost.exe") });
        if r.thumb.is_none() {
            if let Some(e) = desktop_exe.filter(|e| has_icon_resource(e)) { img = shell_image(e, px).filter(visible); keep = img.is_some(); }
            if img.is_none() && let Some(a) = &r.aumid {
                let path = format!(r"shell:AppsFolder\{a}");
                // A Store app's logo from its package, without Windows 10's coloured tile
                img = crate::pkgicon::icon(a, px).filter(visible).or_else(|| shell_image(&path, px).filter(visible));
                if img.is_some() { name = display_name(&path); keep = true; }
            }
            if img.is_none() && r.hwnd != 0 { img = window_icon(HWND(r.hwnd as _)).filter(visible); }
            if img.is_none() {
                // last resort: the shell's icon for the exe (generic for exes without one)
                img = r.exe.as_deref().and_then(|e| shell_image(e, px));
                weak = r.hwnd != 0;
            }
        }
        if name.is_none() { name = r.exe.as_deref().and_then(file_description); }
        if keep && let (Some(p), Some(i)) = (&cached, &img) { disk::store(p, i, name.as_deref()); }
        done.lock().unwrap().push(Done { key: r.key, px: r.px, img, name, weak });
        unsafe { let _ = PostMessageW(Some(HWND(notify as _)), msg, WPARAM(0), LPARAM(0)); }
    }
}

/// The exe has icon resources of its own (else the shell shows a generic one).
fn has_icon_resource(exe: &str) -> bool {
    let w = HSTRING::from(exe);
    unsafe { ExtractIconExW(PCWSTR(w.as_ptr()), -1, None, None, 0) > 0 }
}

/// Not an empty / fully transparent / tiny image (some windows report a 1×1 or blank HICON).
fn visible(i: &(u32, u32, Vec<u8>)) -> bool { i.0 >= 8 && i.1 >= 8 && i.2.chunks(4).any(|p| p[3] > 16) }

fn shell_image(path: &str, px: u32) -> Option<(u32, u32, Vec<u8>)> { shell_image_flags(path, px, SIIGBF_ICONONLY) }

fn shell_image_flags(path: &str, px: u32, flags: SIIGBF) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let bmp = f.GetImage(SIZE { cx: px as i32, cy: px as i32 }, flags).ok()?;
        let r = bitmap_rgba(bmp, Alpha::Shell);
        let _ = DeleteObject(bmp.into());
        r
    }
}

fn display_name(path: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let n = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = n.to_string().ok();
        CoTaskMemFree(Some(n.0 as _));
        s
    }
}

/// "FileDescription" from the exe's version resource (e.g. "Microsoft Edge").
pub fn file_description(exe: &str) -> Option<String> {
    use crate::ffi::*;
    unsafe {
        let p = HSTRING::from(exe);
        let n = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), std::ptr::null_mut());
        if n == 0 { return None; }
        let mut buf = vec![0u8; n as usize];
        if !GetFileVersionInfoW(PCWSTR(p.as_ptr()), 0, n, buf.as_mut_ptr() as _).as_bool() { return None; }
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(buf.as_ptr() as _, windows::core::w!(r"\VarFileInfo\Translation"), &mut ptr, &mut len).as_bool() || len < 4 { return None; }
        let tr = *(ptr as *const [u16; 2]);
        let q = HSTRING::from(format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", tr[0], tr[1]));
        if !VerQueryValueW(buf.as_ptr() as _, PCWSTR(q.as_ptr()), &mut ptr, &mut len).as_bool() || len == 0 { return None; }
        let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
        let s = String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn window_icon(h: HWND) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut icon = 0usize;
        for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            // never hang on an app that stopped responding
            let ok = SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, Some(&mut icon));
            if ok.0 != 0 && icon != 0 { break; }
            icon = 0;
        }
        if icon == 0 { icon = GetClassLongPtrW(h, GCLP_HICON); }
        if icon == 0 { icon = GetClassLongPtrW(h, GCLP_HICONSM); }
        if icon == 0 { return None; }
        icon_rgba(HICON(icon as _))
    }
}

fn icon_rgba(icon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(icon, &mut ii).ok()?;
        let r = if !ii.hbmColor.is_invalid() { bitmap_rgba(ii.hbmColor, Alpha::Raw) } else { None };
        let r = r.map(|(w, h, mut px)| {
            // icons without an alpha channel: take transparency from the AND mask
            if px.chunks(4).all(|p| p[3] == 0) {
                let mask = bitmap_rgba(ii.hbmMask, Alpha::Raw).map(|m| m.2).unwrap_or_default();
                for (i, p) in px.chunks_mut(4).enumerate() { p[3] = if mask.get(i * 4).is_none_or(|&m| m == 0) { 255 } else { 0 }; }
            }
            premultiply(&mut px);
            (w, h, px)
        });
        if !ii.hbmColor.is_invalid() { let _ = DeleteObject(ii.hbmColor.into()); }
        if !ii.hbmMask.is_invalid() { let _ = DeleteObject(ii.hbmMask.into()); }
        r
    }
}

fn premultiply(px: &mut [u8]) {
    for p in px.chunks_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] { *c = ((*c as u32 * a + 127) / 255) as u8; }
    }
}

enum Alpha { Raw, Shell }

/// HBITMAP → RGBA. `Shell` images come back premultiplied: they usually are already, and a
/// colour above its alpha proves straight alpha. `Raw` leaves the pixels as they are.
fn bitmap_rgba(bmp: HBITMAP, mode: Alpha) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 { return None; }
        let (w, h) = (bm.bmWidth.max(1) as u32, bm.bmHeight.unsigned_abs().max(1));
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32),
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let n = GetDIBits(dc, bmp, 0, h, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if n == 0 { return None; }
        for p in px.chunks_mut(4) { p.swap(0, 2); } // BGRA → RGBA
        if matches!(mode, Alpha::Shell) && px.chunks(4).all(|p| p[3] == 0) {
            for p in px.chunks_mut(4) { p[3] = 255; } // 24-bit image: opaque
        }
        if matches!(mode, Alpha::Shell) && px.chunks(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) { premultiply(&mut px); }
        Some((w, h, px))
    }
}

/// Decode an image file's bytes (PNG/JPEG…) with WIC into premultiplied RGBA, scaled to fit
/// `max` px. Needs COM on the calling thread.
pub fn decode_image(bytes: &[u8], max: u32) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 { return None; }
        let k = (max as f32 / w.max(h) as f32).min(1.0);
        let (tw, th) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let scaler = f.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some((tw, th, px))
    }
}

/// Premultiplied RGBA → PNG file bytes. Needs COM on the calling thread.
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STATFLAG_NONAME, STREAM_SEEK_SET};
    if w == 0 || h == 0 || rgba.len() != (w * h * 4) as usize { return None; }
    // PNG wants straight alpha
    let mut px = rgba.to_vec();
    for p in px.chunks_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] { *c = if a == 0 { 0 } else { ((*c as u32 * 255 + a / 2) / a).min(255) as u8 }; }
        p.swap(0, 2);
    }
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(None)?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(w, h).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        if fmt != GUID_WICPixelFormat32bppBGRA { return None; }
        frame.WritePixels(h, w * 4, &px).ok()?;
        frame.Commit().ok()?;
        enc.Commit().ok()?;
        let mut st = Default::default();
        stream.Stat(&mut st, STATFLAG_NONAME).ok()?;
        let mut out = vec![0u8; st.cbSize as usize];
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut n = 0u32;
        stream.Read(out.as_mut_ptr() as _, out.len() as u32, Some(&mut n)).ok().ok()?;
        out.truncate(n as usize);
        Some(out)
    }
}

/// `decode_image` for a file (at most 16 MB).
pub fn decode_file(path: &str, max: u32) -> Option<(u32, u32, Vec<u8>)> {
    if std::fs::metadata(path).ok()?.len() > 16 << 20 { return None; }
    decode_image(&std::fs::read(path).ok()?, max)
}

/// The on-disk icon cache: `%LOCALAPPDATA%\GalaxyStudio\Taskbar\icon-cache\<hash>.bin`, one file
/// per app and pixel size (raw premultiplied RGBA + the app's friendly name). A desktop app's
/// entry is keyed by its exe's path, size and modified time, so an update brings a new icon;
/// Store apps' entries are used for a week. At most ~16 MB (the oldest go first).
mod disk {
    use std::hash::{Hash, Hasher};
    use std::path::PathBuf;

    fn dir() -> PathBuf { crate::config::suite_dir().join("Taskbar").join("icon-cache") }

    /// Where the icon of this exe / AUMID at `px` is kept (None: nothing to key it by).
    pub fn path(exe: Option<&str>, aumid: Option<&str>, px: u32) -> Option<PathBuf> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        px.hash(&mut h);
        match (exe, aumid) {
            (Some(e), a) if !e.to_lowercase().contains("\\windowsapps\\") => {
                let m = std::fs::metadata(e).ok()?;
                e.to_lowercase().hash(&mut h);
                a.hash(&mut h);
                m.len().hash(&mut h);
                m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs().hash(&mut h);
            }
            // "v2": Store logos come from the package now (the old entries are tiles)
            (_, Some(a)) => { "aumid-v2".hash(&mut h); a.to_lowercase().hash(&mut h); }
            _ => return None,
        }
        Some(dir().join(format!("{:016x}.bin", h.finish())))
    }

    pub fn load(p: &PathBuf) -> Option<((u32, u32, Vec<u8>), Option<String>)> {
        let meta = std::fs::metadata(p).ok()?;
        // Store app entries (no exe stamp in the key) expire after a week
        if meta.modified().ok()?.elapsed().map_or(true, |d| d.as_secs() > 7 * 86_400) { return None; }
        let b = std::fs::read(p).ok()?;
        let u = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        let (w, h, n) = (u(0)?, u(4)?, u(8)? as usize);
        let name = String::from_utf8(b.get(12..12 + n)?.to_vec()).ok().filter(|s| !s.is_empty());
        let px = b.get(12 + n..)?;
        (w > 0 && h > 0 && w <= 512 && h <= 512 && px.len() == (w * h * 4) as usize).then(|| ((w, h, px.to_vec()), name))
    }

    pub fn store(p: &PathBuf, img: &(u32, u32, Vec<u8>), name: Option<&str>) {
        let _ = std::fs::create_dir_all(dir());
        let name = name.unwrap_or("").as_bytes();
        let mut b = Vec::with_capacity(12 + name.len() + img.2.len());
        for v in [img.0, img.1, name.len() as u32] { b.extend_from_slice(&v.to_le_bytes()); }
        b.extend_from_slice(name);
        b.extend_from_slice(&img.2);
        // temp + rename: a half-written file is never read
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() { let _ = std::fs::rename(&tmp, p); }
    }

    /// Keep the cache small: past 16 MB, delete the oldest files down to 8 MB.
    pub fn prune() {
        let Ok(rd) = std::fs::read_dir(dir()) else { return };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd.flatten().filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        }).collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= 16 << 20 { return; }
        files.sort_by_key(|f| f.0);
        for (_, len, p) in files {
            if total <= 8 << 20 { break; }
            if std::fs::remove_file(&p).is_ok() { total -= len; }
        }
    }
}
