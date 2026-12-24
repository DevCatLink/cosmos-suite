//! Footage: imported images and videos. A single EcoQoS worker thread probes files, decodes
//! stills (WIC, EXIF-rotated) and makes thumbnails; the UI thread only uploads finished pixels.

pub mod decoder;
#[path = "../../../common/media/mp4.rs"]
#[allow(dead_code)] // Motion needs only a part of it
mod mp4;
pub mod probe;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel, sync_channel};

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Image, Video }

pub struct GpuImage { pub _tex: ID3D11Texture2D, pub srv: ID3D11ShaderResourceView }

pub struct Footage {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub ready: bool,
    pub error: Option<String>,
    /// Display size (rotation applied).
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub duration: f64,
    /// Video only: quarter turns clockwise the decoded frames need.
    pub rotation: u32,
    /// Video only: time on the film's own time line minus the reader's time (see mp4.rs).
    pub shift: f64,
    /// Video only: the file gives a wrong frame rate, `fps` is the real one.
    pub wrong_rate: bool,
    pub image: Option<GpuImage>,
    pub thumb: Option<egui::TextureHandle>,
}

/// Everything the picker offers can be imported (Windows may still lack the codec for a format).
pub fn kind_of(path: &Path) -> Option<Kind> {
    use galaxy_picker::index;
    match index::kind_of(path) {
        Some(index::Kind::Video) => Some(Kind::Video),
        Some(index::Kind::Image | index::Kind::Raw) => Some(Kind::Image),
        None => path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ico")).then_some(Kind::Image),
    }
}

struct Job { gen_: u64, id: u64, path: PathBuf, kind: Kind }

enum Event {
    Image { id: u64, px: Vec<u8>, w: u32, h: u32, thumb: (Vec<u8>, u32, u32) },
    Video { id: u64, probe: probe::Probe, thumb: Option<(Vec<u8>, u32, u32)> },
    Failed { id: u64, msg: String },
}

pub struct Media {
    pub items: Vec<Footage>,
    tx: Sender<Job>,
    rx: Receiver<(u64, Event)>,
    /// Project counter: results for files of a project that was closed meanwhile are dropped
    /// (footage ids repeat between projects), and files still waiting aren't read at all.
    gen_: Arc<AtomicU64>,
}

/// Largest still we upload (Direct3D 11 feature level 11 allows 16384; 8192 keeps VRAM sane).
const MAX_IMAGE: u32 = 8192;

impl Media {
    pub fn new(repaint: egui::Context) -> Self {
        let (tx, jobs) = channel::<Job>();
        // only a few finished pictures wait for the window: they can be 256 MB each
        let (done, rx) = sync_channel::<(u64, Event)>(2);
        let gen_ = Arc::new(AtomicU64::new(0));
        let current = gen_.clone();
        let _ = std::thread::Builder::new().name("footage".into()).spawn(move || {
            crate::power::background_thread();
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            for j in jobs {
                if j.gen_ != current.load(Ordering::Relaxed) { continue; }
                let ev = match j.kind {
                    Kind::Image => match probe::load_image(&j.path, MAX_IMAGE) {
                        Ok((px, w, h, rot)) => {
                            let (px, w, h) = rotate_bgra(px, w, h, rot);
                            let thumb = probe::bgra_thumb(&px, w, h, 192);
                            Event::Image { id: j.id, px, w, h, thumb }
                        }
                        Err(e) => Event::Failed { id: j.id, msg: e.message().to_string() },
                    },
                    Kind::Video => match probe::probe(&j.path) {
                        Ok(p) if p.has_video && p.w > 0 && p.h > 0 => {
                            let thumb = probe::thumbnail(&j.path, &p, 192);
                            Event::Video { id: j.id, probe: p, thumb }
                        }
                        Ok(_) => Event::Failed { id: j.id, msg: "no video stream".into() },
                        Err(e) => Event::Failed { id: j.id, msg: e.message().to_string() },
                    },
                };
                // wake the window first: the channel may be full until it has taken a result
                repaint.request_repaint();
                if done.send((j.gen_, ev)).is_err() { break; }
                repaint.request_repaint();
            }
        });
        Media { items: Vec::new(), tx, rx, gen_ }
    }

    /// Queue a file for import under footage id `id`. Returns false for unsupported files.
    pub fn import(&mut self, id: u64, path: PathBuf) -> bool {
        let Some(kind) = kind_of(&path) else { return false };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.items.push(Footage { id, path: path.clone(), name, kind, ready: false, error: None, w: 0, h: 0, fps: 30.0, duration: 0.0, rotation: 0, shift: 0.0, wrong_rate: false, image: None, thumb: None });
        let _ = self.tx.send(Job { gen_: self.gen_.load(Ordering::Relaxed), id, path, kind });
        true
    }

    /// Read every file again: the pictures were lost with the graphics device.
    pub fn reload(&mut self) {
        let files: Vec<(u64, PathBuf)> = self.items.iter().map(|f| (f.id, f.path.clone())).collect();
        self.clear();
        for (id, path) in files { self.import(id, path); }
    }

    pub fn get(&self, id: u64) -> Option<&Footage> { self.items.iter().find(|f| f.id == id) }
    pub fn busy(&self) -> bool { self.items.iter().any(|f| !f.ready && f.error.is_none()) }
    pub fn clear(&mut self) { self.items.clear(); self.gen_.fetch_add(1, Ordering::Relaxed); }

    /// Apply finished imports (uploads stills to the GPU). Returns the ids that became ready.
    pub fn poll(&mut self, egui: &egui::Context, device: &ID3D11Device) -> Vec<u64> {
        let mut ready = Vec::new();
        while let Ok((g, ev)) = self.rx.try_recv() {
            if g != self.gen_.load(Ordering::Relaxed) { continue; }
            match ev {
                Event::Image { id, px, w, h, thumb } => {
                    let Some(f) = self.items.iter_mut().find(|f| f.id == id) else { continue };
                    f.image = upload(device, &px, w, h);
                    if f.image.is_none() { f.error = Some("couldn't upload the image to the GPU".into()); continue; }
                    f.w = w;
                    f.h = h;
                    f.duration = 0.0;
                    f.thumb = Some(tex(egui, &f.name, thumb));
                    f.ready = true;
                    ready.push(id);
                }
                Event::Video { id, probe, thumb } => {
                    let Some(f) = self.items.iter_mut().find(|f| f.id == id) else { continue };
                    let (w, h) = if probe.rotation % 2 == 1 { (probe.h, probe.w) } else { (probe.w, probe.h) };
                    f.w = w;
                    f.h = h;
                    f.fps = probe.fps;
                    f.duration = probe.duration;
                    f.rotation = probe.rotation;
                    f.shift = probe.shift;
                    f.wrong_rate = probe.wrong_rate;
                    f.thumb = thumb.map(|t| tex(egui, &f.name, t));
                    f.ready = true;
                    ready.push(id);
                }
                Event::Failed { id, msg } => {
                    if let Some(f) = self.items.iter_mut().find(|f| f.id == id) { f.error = Some(msg); }
                }
            }
        }
        ready
    }
}

fn tex(egui: &egui::Context, name: &str, (px, w, h): (Vec<u8>, u32, u32)) -> egui::TextureHandle {
    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
    egui.load_texture(format!("thumb:{name}"), img, egui::TextureOptions::LINEAR)
}

fn upload(device: &ID3D11Device, px: &[u8], w: u32, h: u32) -> Option<GpuImage> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
    unsafe {
        let mut t = None;
        device.CreateTexture2D(&desc, Some(&init), Some(&mut t)).ok()?;
        let t: ID3D11Texture2D = t?;
        let mut srv = None;
        device.CreateShaderResourceView(&t, None, Some(&mut srv)).ok()?;
        Some(GpuImage { _tex: t, srv: srv? })
    }
}

/// Apply EXIF orientation (quarter turns clockwise) to a BGRA image on the worker thread,
/// so layers can treat every still as upright.
fn rotate_bgra(px: Vec<u8>, w: u32, h: u32, rot: u32) -> (Vec<u8>, u32, u32) {
    if rot.is_multiple_of(4) { return (px, w, h); }
    let (nw, nh) = if rot % 2 == 1 { (h, w) } else { (w, h) };
    let src: &[u32] = unsafe { std::slice::from_raw_parts(px.as_ptr() as *const u32, (w * h) as usize) };
    let mut out = vec![0u32; (w * h) as usize];
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match rot % 4 { 1 => (y, h - 1 - x), 2 => (w - 1 - x, h - 1 - y), _ => (w - 1 - y, x) };
            out[(y * nw + x) as usize] = src[(sy * w + sx) as usize];
        }
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.as_ptr() as *const u8, out.len() * 4).to_vec() };
    (bytes, nw, nh)
}

pub fn log(msg: &str) {
    use std::io::Write;
    let p = crate::app::data_dir().join("motion.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{msg}");
    }
}
