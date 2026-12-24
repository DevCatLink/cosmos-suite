//! Media library: imported files, a single low-priority import worker, and memory-mapped audio.

pub mod decoder;
#[path = "../../../common/media/mp4.rs"]
pub mod mp4;
mod mp3;
pub mod probe;
pub mod proxy;

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind { Video, Audio, Image }

/// Decoded audio: 48 kHz stereo i16, memory-mapped from the cache file so Windows can page it.
pub struct AudioData { map: memmap2::Mmap }

impl AudioData {
    pub fn samples(&self) -> &[i16] {
        let b = &self.map[..];
        unsafe { std::slice::from_raw_parts(b.as_ptr() as *const i16, b.len() / 2) }
    }
    pub fn frames(&self) -> usize { self.map.len() / 4 }
}

pub struct GpuImage { pub _tex: ID3D11Texture2D, pub srv: ID3D11ShaderResourceView }

/// A decoded still picture (premultiplied BGRA).
pub struct Picture { px: Vec<u8>, w: u32, h: u32, see_through: bool }

pub struct Media {
    pub path: PathBuf,
    pub name: String,
    pub kind: MediaKind,
    pub ready: bool,
    pub error: Option<String>,
    pub duration: f64,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub rotation: u32,
    pub has_audio: bool,
    pub thumb: Option<egui::TextureHandle>,
    pub image: Option<GpuImage>,
    /// A still picture with see-through parts: what lies below it has to be drawn.
    pub see_through: bool,
    pub audio: Option<Arc<AudioData>>,
    pub peaks: Arc<Vec<u8>>,
    pub audio_pending: bool,
    /// Filmstrip for the timeline: (source time, thumbnail), sorted by time.
    pub strip: Vec<(f64, egui::TextureHandle)>,
    /// Optimized media (proxy) for the viewer, once built.
    pub proxy: Option<PathBuf>,
    /// Film time minus the time the reader gives pictures: of the file itself, of its proxy.
    pub shift: f64,
    pub proxy_shift: f64,
    /// Some(0..1) while the proxy is being built.
    pub proxy_progress: Option<f32>,
}

impl Media {
    pub fn disp_size(&self) -> (u32, u32) { if self.rotation % 2 == 1 { (self.h, self.w) } else { (self.w, self.h) } }
    /// Its picture or sound isn't there yet, but will be.
    pub fn importing(&self) -> bool { (!self.ready && self.error.is_none()) || self.audio_pending }
    pub fn is_visual(&self) -> bool { self.kind != MediaKind::Audio }
}

enum Job { Import { idx: usize, path: PathBuf } }

pub enum Event {
    Probed { idx: usize, kind: MediaKind, probe: probe::Probe, thumb: Option<(Vec<u8>, u32, u32)>, image: Option<Picture> },
    Audio { idx: usize, cache: PathBuf, peaks: Vec<u8> },
    Strip { idx: usize, frames: Vec<(f64, Vec<u8>, u32, u32)> },
    ProxyProgress { idx: usize, f: f32 },
    Proxy { idx: usize, path: Option<PathBuf>, shift: f64 },
    /// The sound couldn't be decoded: the clip stays usable, silent.
    NoAudio { idx: usize },
    Failed { idx: usize, msg: String },
}

/// Results for the UI thread. Each one wakes the window, which otherwise sleeps while idle
/// (filmstrips arrive last, when nothing else is being waited for).
#[derive(Clone)]
struct Results(Sender<Event>, Arc<AtomicBool>);
impl Results {
    /// The library these results are for is still open. Background work stops when another project is opened.
    fn wanted(&self) -> bool { self.1.load(Ordering::Relaxed) }
    fn send(&self, e: Event) { let _ = self.0.send(e); crate::wake(); }
}

pub struct Library {
    pub items: Vec<Media>,
    tx: Sender<Job>,
    rx: Receiver<Event>,
    open: Arc<AtomicBool>,
}

impl Drop for Library {
    fn drop(&mut self) { self.open.store(false, Ordering::Relaxed); }
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GalaxyStudio").join("Video").join("cache")
}

fn cache_key(path: &Path) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    if let Ok(m) = std::fs::metadata(path) {
        m.len().hash(&mut h);
        if let Ok(t) = m.modified() { t.hash(&mut h); }
    }
    format!("{:016x}", h.finish())
}

/// Settings → "Build optimized media automatically".
pub static AUTO_OPTIMIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// (optimized media bytes, audio cache bytes, filmstrip/other bytes)
pub fn cache_usage() -> (u64, u64, u64) {
    let (mut p, mut a, mut o) = (0, 0, 0);
    if let Ok(rd) = std::fs::read_dir(cache_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            if n.ends_with(".proxy.mp4") { p += len } else if n.ends_with(".pcm") || n.ends_with(".peaks") { a += len } else { o += len }
        }
    }
    (p, a, o)
}

/// Delete cached files whose name ends with one of `suffixes` (files in use are skipped).
/// Returns (deleted, skipped).
pub fn clear_cache(suffixes: &[&str]) -> (usize, usize) {
    let (mut d, mut s) = (0, 0);
    if let Ok(rd) = std::fs::read_dir(cache_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if suffixes.iter().any(|x| n.ends_with(x)) {
                if std::fs::remove_file(e.path()).is_ok() { d += 1 } else { s += 1 }
            }
        }
    }
    (d, s)
}

pub fn is_image(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("jpg" | "jpeg" | "png" | "bmp" | "gif" | "tif" | "tiff" | "heic" | "webp"))
}

/// Part of the name of unfinished cache files: two jobs (or two windows) that read the same file
/// must not write into the same one.
fn part_tag() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// A finished cache file takes its place. If that is in use, somebody else finished it first.
fn keep_part(part: &Path, done: &Path) -> std::io::Result<()> {
    std::fs::rename(part, done).or_else(|e| { let _ = std::fs::remove_file(part); if done.exists() { Ok(()) } else { Err(e) } })
}

fn worker(rx: Receiver<Job>, tx: Results) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        crate::power::background_thread(); // imports never take time from playback
    }
    // second low-priority thread: optimized media + filmstrips, so a long proxy build
    // never holds up probing the next imported file
    let (otx, orx) = channel::<(usize, PathBuf, probe::Probe)>();
    let otx_ev = tx.clone();
    std::thread::Builder::new().name("optimize".into()).spawn(move || optimizer(orx, otx_ev)).ok();
    while let Ok(job) = rx.recv() {
        if !tx.wanted() { break; }
        let Job::Import { idx, path } = job;
        crate::power::background_thread(); // plugged in or not may have changed
        if is_image(&path) {
            match probe::load_image(&path, 3840) {
                Ok((px, w, h, rot)) => {
                    let thumb = probe::bgra_thumb(&px, w, h, rot, 192);
                    let p = probe::Probe { duration: 5.0, has_video: true, has_audio: false, w, h, fps: 30.0, rotation: rot, ..Default::default() };
                    tx.send(Event::Probed { idx, kind: MediaKind::Image, probe: p, thumb: Some(thumb), image: Some(Picture { see_through: px.chunks_exact(4).any(|p| p[3] < 255), px, w, h }) });
                }
                Err(e) => { tx.send(Event::Failed { idx, msg: e.message().to_string() }); }
            }
            continue;
        }
        let p = match probe::probe(&path) {
            Ok(p) => p,
            Err(e) => { tx.send(Event::Failed { idx, msg: format!("Can't open this file ({})", e.message()) }); continue; }
        };
        let kind = if p.has_video { MediaKind::Video } else { MediaKind::Audio };
        let thumb = if p.has_video { probe::thumbnail(&path, &p, 192) } else { None };
        let has_audio = p.has_audio;
        let pr = p.clone();
        tx.send(Event::Probed { idx, kind, probe: p, thumb, image: None });
        if has_audio {
            let cache = cache_dir().join(format!("{}.{}.pcm", cache_key(&path), if mp3::start(&path).is_some() { 3 } else { 2 }));
            let peaks_file = cache.with_extension("peaks");
            if let (true, Ok(peaks)) = (cache.exists(), std::fs::read(&peaks_file)) {
                tx.send(Event::Audio { idx, cache, peaks });
            } else {
                match probe::decode_audio(&path, &cache, || tx.wanted()) {
                    Ok(peaks) => {
                        // up to 1.5.3: kept without its place in the film
                        for old in ["pcm", "peaks"] { let _ = std::fs::remove_file(cache_dir().join(format!("{}.{old}", cache_key(&path)))); }
                        tx.send(Event::Audio { idx, cache, peaks });
                    }
                    Err(_) if !tx.wanted() => break,
                    Err(e) => {
                        log(&format!("audio failed for {}: {}", path.display(), e.message()));
                        tx.send(Event::NoAudio { idx });
                    }
                }
            }
        }
        // proxy + filmstrip last: the clip is already usable meanwhile
        if pr.has_video { let _ = otx.send((idx, path, pr)); }
    }
}

fn optimizer(rx: Receiver<(usize, PathBuf, probe::Probe)>, tx: Results) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        crate::power::background_thread();
    }
    let strips = probe::StripDecoder::new();
    while let Ok((idx, path, pr)) = rx.recv() {
        // battery saver / low battery: hold off on optimizing until power is fine again (read here:
        // the window may be asleep, so nothing else refreshes it)
        while tx.wanted() && crate::power::read().constrained() { std::thread::sleep(std::time::Duration::from_secs(5)); }
        if !tx.wanted() { break; }
        crate::power::background_thread();
        let proxy_path = cache_dir().join(proxy::file_name(&cache_key(&path)));
        // the proxy keeps the original's times, but the reader may count them from another start
        let shift_of = |proxy: &Path| pr.shift + pr.first - probe::first_picture(proxy);
        let (mut strip_src, mut shift) = (path.clone(), pr.shift);
        if proxy_path.exists() {
            shift = shift_of(&proxy_path);
            tx.send(Event::Proxy { idx, path: Some(proxy_path.clone()), shift });
            strip_src = proxy_path;
        } else if AUTO_OPTIMIZE.load(Ordering::Relaxed) && proxy::needs_proxy(&path, &pr) {
            let _ = std::fs::create_dir_all(cache_dir());
            tx.send(Event::ProxyProgress { idx, f: 0.0 });
            match proxy::make(&path, &proxy_path, &pr, strips.manager(), || tx.wanted(), |f| tx.send(Event::ProxyProgress { idx, f })) {
                Ok(()) => {
                    shift = shift_of(&proxy_path);
                    tx.send(Event::Proxy { idx, path: Some(proxy_path.clone()), shift });
                    strip_src = proxy_path;
                }
                Err(_) if !tx.wanted() => break,
                Err(e) => {
                    log(&format!("proxy failed for {}: {e}", path.display()));
                    tx.send(Event::Proxy { idx, path: None, shift: 0.0 });
                }
            }
        }
        strips.run(&strip_src, &pr, shift, 72, |frames| { tx.send(Event::Strip { idx, frames }); tx.wanted() });
    }
}

/// Append a line to %LOCALAPPDATA%\GalaxyStudio\Video\splice.log (diagnostics for things that fail
/// quietly). Starts over at 1 MB, keeping the last one as splice.old.log.
pub fn log(msg: &str) {
    use std::io::Write;
    let p = cache_dir().with_file_name("splice.log");
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20) { let _ = std::fs::rename(&p, p.with_file_name("splice.old.log")); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "day {} {:02}:{:02}:{:02} UTC  {msg}", s / 86400, s / 3600 % 24, s / 60 % 60, s % 60);
    }
}

impl Library {
    pub fn new() -> Self {
        let (jtx, jrx) = channel();
        let (etx, erx) = channel();
        let open = Arc::new(AtomicBool::new(true));
        let on = open.clone();
        std::thread::Builder::new().name("import".into()).spawn(move || worker(jrx, Results(etx, on))).ok();
        Library { items: Vec::new(), tx: jtx, rx: erx, open }
    }

    pub fn import(&mut self, path: PathBuf) -> usize {
        if let Some(i) = self.items.iter().position(|m| m.path == path) { return i; }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let idx = self.items.len();
        self.items.push(Media {
            path: path.clone(), name, kind: MediaKind::Video, ready: false, error: None, duration: 0.0,
            w: 0, h: 0, fps: 30.0, rotation: 0, has_audio: false, thumb: None, image: None, see_through: false, audio: None,
            peaks: Arc::new(Vec::new()), audio_pending: false, strip: Vec::new(), proxy: None, shift: 0.0, proxy_shift: 0.0, proxy_progress: None,
        });
        let _ = self.tx.send(Job::Import { idx, path });
        idx
    }

    /// Apply worker results; returns indices that just became ready.
    pub fn poll(&mut self, ctx: &egui::Context, device: &ID3D11Device) -> Vec<usize> {
        let mut ready = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Probed { idx, kind, probe, thumb, image } => {
                    let m = &mut self.items[idx];
                    m.kind = kind;
                    m.duration = probe.duration;
                    m.w = probe.w;
                    m.h = probe.h;
                    m.fps = probe.fps;
                    m.rotation = probe.rotation;
                    m.shift = probe.shift;
                    m.has_audio = probe.has_audio;
                    m.audio_pending = probe.has_audio;
                    if let Some((px, w, h)) = thumb {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                        m.thumb = Some(ctx.load_texture(format!("thumb{idx}"), img, egui::TextureOptions::LINEAR));
                    }
                    if let Some(p) = image { m.image = upload_bgra(device, &p.px, p.w, p.h); m.see_through = p.see_through; }
                    m.ready = true;
                    ready.push(idx);
                }
                Event::Audio { idx, cache, peaks } => {
                    let m = &mut self.items[idx];
                    if let Ok(f) = std::fs::File::open(&cache)
                        && let Ok(map) = unsafe { memmap2::Mmap::map(&f) } { m.audio = Some(Arc::new(AudioData { map })); }
                    m.peaks = Arc::new(peaks);
                    m.audio_pending = false;
                }
                Event::Strip { idx, frames } => {
                    let m = &mut self.items[idx];
                    for (t, px, w, h) in frames {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                        let tex = ctx.load_texture(format!("strip{idx}_{}", m.strip.len()), img, egui::TextureOptions::LINEAR);
                        m.strip.push((t, tex));
                    }
                    m.strip.sort_by(|a, b| a.0.total_cmp(&b.0));
                }
                Event::ProxyProgress { idx, f } => self.items[idx].proxy_progress = Some(f),
                Event::Proxy { idx, path, shift } => {
                    let m = &mut self.items[idx];
                    m.proxy_progress = None;
                    if path.is_some() { m.strip.clear(); } // the proxy gives an exact filmstrip
                    m.proxy = path;
                    m.proxy_shift = shift;
                    ready.push(idx); // viewer refresh
                }
                Event::NoAudio { idx } => self.items[idx].audio_pending = false,
                Event::Failed { idx, msg } => { self.items[idx].error = Some(msg); self.items[idx].ready = false; }
            }
        }
        ready
    }

    pub fn busy(&self) -> bool { self.items.iter().any(|m| m.importing() || m.proxy_progress.is_some()) }
}

fn upload_bgra(device: &ID3D11Device, px: &[u8], w: u32, h: u32) -> Option<GpuImage> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
    unsafe {
        let mut tex = None;
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).ok()?;
        let tex: ID3D11Texture2D = tex?;
        let mut srv = None;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv)).ok()?;
        Some(GpuImage { _tex: tex, srv: srv? })
    }
}
