//! Preview pane content, prepared on a worker (the newest request wins, older ones are dropped):
//! images through WIC (scaled decode, EXIF orientation), text/code (first 256 KB, UTF-8/UTF-16),
//! PDFs through Windows.Data.Pdf (first page; falls back to the shell thumbnail), videos as a poster
//! frame + duration (Windows' thumbnail + property store), folders as item counts.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use crate::fs::Kind;
use crate::wic;

pub enum Content {
    Image { bmp: wic::Bitmap, w: u32, h: u32 },
    Video { bmp: Option<wic::Bitmap>, secs: f64 },
    Pdf { bmp: wic::Bitmap, pages: u32 },
    Text { text: String, truncated: bool },
    Folder { files: u32, folders: u32, more: bool },
    Nothing,
}

pub struct Ready { pub path: PathBuf, pub content: Content }

struct Shared { req: Option<(PathBuf, Kind, bool)>, done: Option<Ready> }

pub struct Previewer { s: Arc<(Mutex<Shared>, Condvar)> }

const TEXT_MAX: usize = 256 * 1024;

impl Previewer {
    pub fn new() -> Previewer {
        let s = Arc::new((Mutex::new(Shared { req: None, done: None }), Condvar::new()));
        let s2 = s.clone();
        let _ = std::thread::Builder::new().name("preview".into()).stack_size(8 << 20).spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            loop {
                let (path, kind, cloud) = {
                    let (m, cv) = &*s2;
                    let mut g = m.lock().unwrap();
                    loop {
                        if let Some(r) = g.req.take() { break r; }
                        g = cv.wait(g).unwrap();
                    }
                };
                let content = if cloud { cached(&path) } else { load(&path, kind) };
                let (m, _) = &*s2;
                let mut g = m.lock().unwrap();
                if g.req.is_none() { g.done = Some(Ready { path, content }); }
                drop(g);
                crate::wake();
            }
        });
        Previewer { s }
    }

    /// `cloud`: the file is only online, and looking into it would download it.
    pub fn request(&self, path: PathBuf, kind: Kind, cloud: bool) {
        let (m, cv) = &*self.s;
        m.lock().unwrap().req = Some((path, kind, cloud));
        cv.notify_one();
    }

    pub fn take(&self) -> Option<Ready> { self.s.0.lock().unwrap().done.take() }
}

fn load(path: &Path, kind: Kind) -> Content {
    use crate::fs::archive;
    // a file inside an archive: unpack it (if it is small) and look at the copy
    if archive::guess(path).is_some() {
        if let Some((a, inner)) = archive::split(path).filter(|x| !x.1.as_os_str().is_empty()) {
            if kind == Kind::Folder {
                let v = archive::read_dir(&a, &inner, 0, &Default::default()).unwrap_or_default();
                let folders = v.iter().filter(|e| e.is_dir()).count() as u32;
                return Content::Folder { files: v.len() as u32 - folders, folders, more: false };
            }
            if kind == Kind::Archive { return Content::Nothing; }
            let Some((dir, file)) = archive::peek(&a, &inner) else { return Content::Nothing };
            let c = load_file(&file, kind);
            archive::wipe(&dir);
            return c;
        }
    }
    load_file(path, kind)
}

fn load_file(path: &Path, kind: Kind) -> Content {
    match kind {
        Kind::Image | Kind::Raw => image(path).unwrap_or_else(|| shell(path)),
        Kind::Video => {
            let bmp = wic::shell_thumbnail(path, 640, false).ok();
            Content::Video { bmp, secs: duration(path).unwrap_or(0.0) }
        }
        Kind::Pdf => pdf(path).unwrap_or_else(|| shell(path)),
        Kind::Text | Kind::Project => text(path).unwrap_or(Content::Nothing),
        Kind::Folder => folder(path),
        _ => {
            // unknown extension: show it as text if it looks like text
            if std::fs::metadata(path).map(|m| m.len() < 4 << 20).unwrap_or(false) {
                if let Some(t) = text(path) { return t; }
            }
            shell(path)
        }
    }
}

fn shell(path: &Path) -> Content { thumbnail(path, false) }

/// Only what Windows already has.
fn cached(path: &Path) -> Content { thumbnail(path, true) }

fn thumbnail(path: &Path, cached_only: bool) -> Content {
    match wic::shell_thumbnail(path, 640, cached_only) {
        Ok(bmp) => { let (w, h) = (bmp.w, bmp.h); Content::Image { bmp, w, h } }
        Err(_) => Content::Nothing,
    }
}

fn image(path: &Path) -> Option<Content> {
    let d = wic::open_file(path).ok()?;
    let fr = unsafe { d.GetFrame(0) }.ok()?;
    let (mut w, mut h) = (0u32, 0u32);
    unsafe { fr.GetSize(&mut w, &mut h) }.ok()?;
    let o = wic::orientation(&fr);
    let bmp = wic::decode(&fr, u32::MAX, 1280, o).ok()?;
    if wic::orient_parts(o).0 % 2 == 1 { std::mem::swap(&mut w, &mut h); }
    Some(Content::Image { bmp, w, h })
}

fn duration(path: &Path) -> Option<f64> {
    use windows::Win32::UI::Shell::*;
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&windows::core::HSTRING::from(path.as_os_str()), None).ok()?;
        let d = item.GetUInt64(&windows::Win32::Storage::EnhancedStorage::PKEY_Media_Duration).ok()?;
        Some(d as f64 / 1e7)
    }
}

fn pdf(path: &Path) -> Option<Content> {
    use windows::Data::Pdf::*;
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::InMemoryRandomAccessStream;
    use windows::Win32::System::Com::IStream;
    let file = StorageFile::GetFileFromPathAsync(&windows::core::HSTRING::from(path.as_os_str())).ok()?.join().ok()?;
    let doc = PdfDocument::LoadFromFileAsync(&file).ok()?.join().ok()?;
    let pages = doc.PageCount().ok()?;
    let page = doc.GetPage(0).ok()?;
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let opts = PdfPageRenderOptions::new().ok()?;
    opts.SetDestinationWidth(900).ok()?;
    page.RenderWithOptionsToStreamAsync(&stream, &opts).ok()?.join().ok()?;
    stream.Seek(0).ok()?;
    unsafe {
        let s: IStream = windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream(&stream).ok()?;
        let dec = wic::factory().ok()?.CreateDecoderFromStream(&s, std::ptr::null(), windows::Win32::Graphics::Imaging::WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let bmp = wic::decode(&fr, u32::MAX, 1280, 1).ok()?;
        Some(Content::Pdf { bmp, pages })
    }
}

fn text(path: &Path) -> Option<Content> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut b = vec![0u8; (len as usize).min(TEXT_MAX)];
    f.read_exact(&mut b).ok()?;
    let truncated = len as usize > TEXT_MAX;
    let s = if b.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else if b.starts_with(&[0xFE, 0xFF]) {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
        // binary? (NULs in the first 8 KB)
        if b.iter().take(8192).any(|&c| c == 0) { return None; }
        match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            // cut in the middle of a character, or Windows-1252: show what we can
            Err(e) if e.valid_up_to() + 4 >= b.len() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(),
            Err(_) => b.iter().map(|&c| c as char).collect(),
        }
    };
    Some(Content::Text { text: s.replace("\r\n", "\n").replace('\t', "    "), truncated })
}

fn folder(path: &Path) -> Content {
    let (mut files, mut folders) = (0u32, 0u32);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let mut more = false;
    let _ = crate::fs::enumerate(path, 0, 2048, &cancel, |b| {
        for e in b { if e.is_hidden() { continue; }
            if e.is_dir() { folders += 1 } else { files += 1 } }
        if t0.elapsed().as_millis() > 800 { more = true; return false; }
        true
    });
    Content::Folder { files, folders, more }
}
