//! Shell images that sit on top of our own vector glyphs (ui/glyphs.rs), plus type names.
//!
//! Folders and ordinary files are NOT drawn from the shell any more. Until 0.2.3 every tile asked
//! the shell's system image list (SHGetFileInfo + SHGetImageList + IImageList::GetIcon) on one
//! serial STA worker, and the view drew nothing until a texture arrived. Any failure on the way
//! (no image list / GetIcon error on this Insider build — the process has no comctl32 v6
//! manifest —, a 256 px picture rejected as "too small", or a worker stuck in a shell call on
//! an STA without a message loop) was cached for good as "index known, no picture" or
//! "missing", and folders/extensions had no fallback, so most tiles stayed blank while .exe files
//! (a different worker, IShellItemImageFactory) worked. Now:
//! - A file that carries its own icon (.exe/.lnk/.ico/.url/.msc/.cpl…) asks the shell item's
//!   IShellItemImageFactory (SIIGBF_ICONONLY) for it on a worker, cached by path + mtime; while
//!   it loads, or if it has none, the caller draws the type glyph — never a blank tile.
//! - Type names ("Text Document") still come from SHGetFileInfo(SHGFI_TYPENAME), registry only,
//!   on their own worker; until they arrive "BAT file" is shown.
//!
//! Workers run under EcoQoS.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::UI::Shell::*;
use windows::core::HSTRING;

/// 48 px (lists, details, small tiles) or 256 px (big tiles).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Size { Small, Large }

impl Size { fn px(self) -> i32 { match self { Size::Small => 48, Size::Large => 256 } } }

type Rgba = (u32, u32, Vec<u8>);
/// A file's own icon: path + modification time (FILETIME), so a rebuilt .exe gets its new icon.
type FileKey = (PathBuf, u64);

enum Res { Type(Box<str>, Option<String>), Own(FileKey, Size, Option<Rgba>) }

enum Own { Pending, Ready(egui::TextureHandle), Missing }

/// Per-file textures kept at most (each up to 256×256); beyond that they are dropped and asked
/// for again when they come back on screen.
const FILE_TEX_CAP: usize = 600;

pub struct Icons {
    tx_type: Sender<Box<str>>,
    tx_file: Sender<(FileKey, Size)>,
    rx: Receiver<Res>,
    own: HashMap<(FileKey, Size), Own>,
    asked: HashSet<Box<str>>,
    pub type_names: HashMap<Box<str>, String>,
}

/// Extensions whose icon is stored in the file itself.
pub fn per_file(ext: &str) -> bool { matches!(ext, "exe" | "lnk" | "ico" | "url" | "msc" | "cpl" | "appref-ms" | "scr") }

impl Icons {
    pub fn new() -> Icons {
        let (tx, rx) = channel();
        let (tx_type, rx_type) = channel::<Box<str>>();
        let (tx_file, rx_file) = channel::<(FileKey, Size)>();
        let t = tx.clone();
        let _ = std::thread::Builder::new().name("type-names".into()).stack_size(256 * 1024).spawn(move || type_worker(rx_type, t));
        let _ = std::thread::Builder::new().name("icons-file".into()).stack_size(512 * 1024).spawn(move || file_worker(rx_file, tx));
        Icons { tx_type, tx_file, rx, own: HashMap::new(), asked: HashSet::new(), type_names: HashMap::new() }
    }

    /// Move finished icons onto the GPU (call once per frame).
    pub fn poll(&mut self, ctx: &egui::Context) {
        for r in self.rx.try_iter() {
            match r {
                Res::Type(e, Some(t)) => { self.type_names.insert(e, t); }
                Res::Type(_, None) => {}
                Res::Own(k, size, img) => {
                    let slot = match img {
                        Some((w, h, px)) => {
                            let img = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px);
                            Own::Ready(ctx.load_texture("own-icon", img, egui::TextureOptions::LINEAR))
                        }
                        None => Own::Missing,
                    };
                    self.own.insert((k, size), slot);
                }
            }
        }
    }

    /// The file's own icon (programs, shortcuts, icon files) when it has one and it is loaded;
    /// None = draw the type glyph. `path` is only built for such files.
    pub fn own_icon(&mut self, e: &crate::fs::Entry, size: Size, path: impl FnOnce() -> PathBuf) -> Option<egui::TextureId> {
        // cloud-only placeholders: reading the icon out of the file would download it
        if e.is_dir() || !per_file(e.ext()) || e.extra.is_some() || e.is_cloud() { return None; }
        self.own_icon_of((path(), e.mtime), size)
    }

    pub fn own_icon_of(&mut self, key: FileKey, size: Size) -> Option<egui::TextureId> {
        match self.own.get(&(key.clone(), size)) {
            Some(Own::Ready(t)) => Some(t.id()),
            // no real 256 px picture (old 32/48 px icon): the small one, scaled
            Some(Own::Missing) if size == Size::Large => self.own_icon_of(key, Size::Small),
            Some(Own::Missing) => None,
            Some(Own::Pending) => if size == Size::Large && matches!(self.own.get(&(key.clone(), Size::Small)), Some(Own::Ready(_))) { self.own_icon_of(key, Size::Small) } else { None },
            None => {
                self.own.insert((key.clone(), size), Own::Pending);
                let _ = self.tx_file.send((key, size));
                None
            }
        }
    }

    /// "JPEG image", "Text Document"… (falls back to "EXT file" until Windows answered).
    pub fn type_name(&mut self, e: &crate::fs::Entry) -> String {
        if e.is_dir() { return "File folder".into(); }
        if crate::fs::archive::shown_ext(&e.key).is_some() { return "Part of a split archive".into(); }
        let x = e.ext();
        if let Some(t) = self.type_names.get(x) { return t.clone(); }
        if !self.asked.contains(x) { self.asked.insert(x.into()); let _ = self.tx_type.send(x.into()); }
        if x.is_empty() { "File".into() } else { format!("{} file", x.to_uppercase()) }
    }

    /// The pictures are gone with the graphics device.
    pub fn forget(&mut self) { self.own.retain(|_, o| !matches!(o, Own::Ready(_))); }

    /// Bounded cache: drop per-file icons when there are many (each holds a path and maybe a texture).
    pub fn trim(&mut self) {
        if self.own.len() > FILE_TEX_CAP { self.own.clear(); }
    }
}

fn type_worker(rx: Receiver<Box<str>>, tx: Sender<Res>) {
    crate::power::background_thread();
    // SHGetFileInfo wants COM; with SHGFI_USEFILEATTRIBUTES it only reads the registry
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    while let Ok(ext) = rx.recv() {
        let mut info = SHFILEINFOW::default();
        let path = HSTRING::from(format!("x.{ext}"));
        let ok = unsafe { SHGetFileInfoW(&path, FILE_ATTRIBUTE_NORMAL, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES) } != 0;
        let name = ok.then(|| {
            let n = info.szTypeName.iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf16_lossy(&info.szTypeName[..n])
        }).filter(|s| !s.is_empty());
        if tx.send(Res::Type(ext, name)).is_err() { return; }
        crate::wake();
    }
}

fn file_worker(rx: Receiver<(FileKey, Size)>, tx: Sender<Res>) {
    crate::power::background_thread();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    while let Ok((key, size)) = rx.recv() {
        let img = own_icon(&key.0, size);
        if tx.send(Res::Own(key, size, img)).is_err() { return; }
        crate::wake();
    }
}

/// Size (longer side) of the box around the non-transparent pixels: how big the picture really is
/// (an old 48 px icon in a 256 px canvas, wherever it sits).
fn content_size(w: u32, h: u32, px: &[u8]) -> u32 {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..h { for x in 0..w { if px[((y * w + x) * 4 + 3) as usize] > 8 { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x + 1); y1 = y1.max(y + 1); } } }
    if x1 == 0 { 0 } else { (x1 - x0).max(y1 - y0) }
}

/// A file's own icon (program/shortcut/icon file) from the shell at the size we draw it.
/// None = no usable picture (the caller shows the type icon instead).
fn own_icon(path: &std::path::Path, size: Size) -> Option<Rgba> {
    use windows::Win32::Foundation::SIZE;
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&crate::fs::long_path(path), None).ok()?;
        let px = size.px();
        let hbmp = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = bitmap_rgba(hbmp);
        let _ = DeleteObject(hbmp.into());
        let (w, h, mut px_) = img?;
        // the shell hands out premultiplied BGRA (bitmap_rgba swapped it to RGBA); some icons have no alpha
        if px_.chunks(4).all(|p| p[3] == 0) { for p in px_.chunks_mut(4) { p[3] = 255; } }
        let real = content_size(w, h, &px_);
        // nothing visible, or an upscaled 32/48 px icon in a 256 canvas: let the caller fall back
        if real == 0 || (size == Size::Large && real <= 64) { return None; }
        Some((w, h, px_))
    }
}

/// HBITMAP → straight RGBA.
fn bitmap_rgba(bmp: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 { return None; }
        let (w, h) = (bm.bmWidth.max(1) as u32, bm.bmHeight.unsigned_abs().max(1));
        let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32),
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
        }, ..Default::default() };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let n = GetDIBits(dc, bmp, 0, h, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if n == 0 { return None; }
        for p in px.chunks_mut(4) { p.swap(0, 2); }
        Some((w, h, px))
    }
}
