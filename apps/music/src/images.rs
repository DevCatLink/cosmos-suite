//! Covers: loaded on three background threads, decoded by Windows (WIC), kept as textures up to a fixed
//! amount of memory and as files for two weeks.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const TEXTURE_BYTES: usize = 48 << 20;
const DISK_BYTES: u64 = 64 << 20;
const DISK_AGE: Duration = Duration::from_secs(14 * 86_400);
/// Results put on the graphics card per frame; the rest waits for the next one, so scrolling stays smooth.
const PER_FRAME: usize = 12;

struct Done { url: String, result: Option<(usize, usize, Vec<u8>)> }
struct Entry { tex: egui::TextureHandle, color: egui::Color32, bytes: usize, used: u64 }

pub struct Images {
    jobs: Arc<(Mutex<Vec<String>>, std::sync::Condvar)>,
    rx: Receiver<Done>,
    map: HashMap<String, Entry>,
    waiting: HashSet<String>,
    /// Not tried again until the app starts anew, or the network is back.
    failed: HashSet<String>,
    bytes: usize,
    frame: u64,
}

fn dir() -> PathBuf { crate::sys::data_dir().join("covers") }

/// File name for an address (FNV-1a, 64 bit).
pub fn file(url: &str) -> PathBuf {
    dir().join(format!("{:016x}", url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))))
}

impl Images {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Images {
        let jobs: Arc<(Mutex<Vec<String>>, std::sync::Condvar)> = Default::default();
        let (tx, rx) = channel();
        for _ in 0..3 {
            let (jobs, tx, wake) = (jobs.clone(), tx.clone(), wake.clone());
            let _ = std::thread::Builder::new().name("covers".into()).spawn(move || work(&jobs, &tx, &*wake));
        }
        let _ = std::thread::Builder::new().name("covers tidy".into()).spawn(|| { crate::power::background_thread(); std::thread::sleep(Duration::from_secs(20)); tidy(); });
        Images { jobs, rx, map: HashMap::new(), waiting: HashSet::new(), failed: HashSet::new(), bytes: 0, frame: 0 }
    }

    /// Once per frame, before drawing. True = more results are waiting.
    pub fn frame(&mut self, ctx: &egui::Context) -> bool {
        self.frame += 1;
        for i in 0..=PER_FRAME {
            if i == PER_FRAME { return true; }
            let Ok(d) = self.rx.try_recv() else { break };
            self.waiting.remove(&d.url);
            let Some((w, h, px)) = d.result else { self.failed.insert(d.url); continue };
            let img = egui::ColorImage::from_rgba_premultiplied([w, h], &px);
            let color = tint(&px);
            let e = Entry { tex: ctx.load_texture(&d.url, img, egui::TextureOptions::LINEAR), color, bytes: px.len(), used: self.frame };
            self.bytes += e.bytes;
            if let Some(old) = self.map.insert(d.url, e) { self.bytes -= old.bytes; }
        }
        if self.bytes > TEXTURE_BYTES {
            let mut old: Vec<(u64, String)> = self.map.iter().filter(|(_, e)| e.used + 2 < self.frame).map(|(k, e)| (e.used, k.clone())).collect();
            old.sort();
            for (_, k) in old {
                if self.bytes <= TEXTURE_BYTES * 3 / 4 { break; }
                if let Some(e) = self.map.remove(&k) { self.bytes -= e.bytes; }
            }
        }
        false
    }

    /// The cover's texture, or None while it loads (the caller draws a placeholder).
    pub fn get(&mut self, url: &str) -> Option<(egui::TextureId, egui::Color32)> {
        if let Some(e) = self.map.get_mut(url) { e.used = self.frame; return Some((e.tex.id(), e.color)); }
        if !self.failed.contains(url) && self.waiting.insert(url.to_string()) {
            let mut q = self.jobs.0.lock().unwrap();
            q.push(url.to_string());
            // fast scrolling: what was asked for long ago isn't on the screen any more
            if q.len() > 80 { for u in q.drain(..20) { self.waiting.remove(&u); } }
            self.jobs.1.notify_one();
        }
        None
    }

    /// Load the cover into its file, even while no frames are drawn.
    pub fn fetch(&mut self, url: &str) {
        self.jobs.0.lock().unwrap().push(url.to_string());
        self.jobs.1.notify_one();
    }

    pub fn retry(&mut self) { self.failed.clear(); }
    /// The window is hidden: give the memory back. The files stay.
    pub fn drop_textures(&mut self) { self.map.clear(); self.bytes = 0; }
}

fn work(jobs: &(Mutex<Vec<String>>, std::sync::Condvar), tx: &Sender<Done>, wake: &(dyn Fn() + Send + Sync)) {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    loop {
        let url = {
            let mut q = jobs.0.lock().unwrap();
            loop { match q.pop() { Some(u) => break u, None => q = jobs.1.wait(q).unwrap() } } // newest first
        };
        let result = load(&url);
        if tx.send(Done { url, result }).is_err() { return; }
        wake();
    }
}

fn load(url: &str) -> Option<(usize, usize, Vec<u8>)> {
    let f = file(url);
    if let Some(d) = std::fs::read(&f).ok().and_then(|b| decode(&b)) { return Some(d); }
    let b = crate::http::get(url, 8 << 20).ok()?;
    let d = decode(&b)?;
    let _ = std::fs::create_dir_all(dir());
    let tmp = f.with_extension(format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_ascii_alphanumeric(), ""));
    if std::fs::write(&tmp, &b).is_ok() { let _ = std::fs::rename(&tmp, &f); }
    Some(d)
}

fn decode(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let d = galaxy_picker::wic::open_memory(bytes).ok()?;
    let frame = unsafe { d.GetFrame(0) }.ok()?;
    let b = galaxy_picker::wic::decode(&frame, 640, 960, 1).ok()?;
    Some((b.w as usize, b.h as usize, b.to_rgba()))
}

/// The cover's colour for page backgrounds: strong colours count more, and the result is dark enough for white text.
fn tint(px: &[u8]) -> egui::Color32 {
    let step = (px.len() / 4 / 1024).max(1) * 4;
    let (mut sum, mut total) = ([0f32; 3], 0f32);
    for p in px.chunks_exact(4).step_by(step / 4) {
        let c = [p[0] as f32, p[1] as f32, p[2] as f32];
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let w = 0.05 + (hi - lo) / 255.0;
        for i in 0..3 { sum[i] += c[i] * w; }
        total += w;
    }
    let c = sum.map(|s| s / total.max(0.001));
    let k = 110.0 / c[0].max(c[1]).max(c[2]).max(1.0);
    let k = k.min(1.0);
    egui::Color32::from_rgb((c[0] * k) as u8, (c[1] * k) as u8, (c[2] * k) as u8)
}

fn tidy() {
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(dir()).into_iter().flatten().flatten()
        .filter_map(|e| { let m = e.metadata().ok()?; m.is_file().then(|| (m.modified().unwrap_or(now), m.len(), e.path())) }).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut sum = 0;
    for (t, n, p) in files {
        sum += n;
        if sum > DISK_BYTES || now.duration_since(t).is_ok_and(|a| a > DISK_AGE) { let _ = std::fs::remove_file(p); }
    }
}

pub fn clear_files() { let _ = std::fs::remove_dir_all(dir()); }

#[cfg(test)]
mod tests {
    #[test] fn tint_is_dark_and_keeps_the_hue() {
        let c = super::tint(&[250, 20, 20, 255].repeat(64));
        assert!(c.r() <= 110 && c.r() > c.g() * 3);
    }
}
