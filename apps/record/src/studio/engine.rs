//! The big window's engine: one thread that owns everything between the sources and the encoder.
//! Captured screens, windows and cameras come in on the graphics chip, are drawn into one picture
//! there, turned into the encoder's format there and handed to the hardware encoder; no picture
//! passes through main memory.
//!
//! Work is only done when somebody needs it: nothing is drawn while nothing changes, the canvas is
//! skipped when a scene is a single screen or window (its picture goes straight to the encoder),
//! and without a recording or stream only the small preview is drawn. That matters most on the
//! laptop's Adreno, which shares memory and power with the processor.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::Interface;

use super::find;
use super::model::*;
use super::render::{CamTex, Canvas, Fill, Layer, Renderer};
use super::rtmp::{self, Publisher};
use crate::config::Codec;
use crate::rec::{Target, audio, camera, capture, device::RecDevice, file_sink::FileSink, gpu, replay};
use crate::sys::qpc_100ns;

// ---------- what the window sees ----------

pub enum Cmd {
    Setup(Box<Studio>),
    /// Preview size in pixels; 0 = not visible.
    Preview(u32, u32),
    Record(bool),
    Pause(bool),
    /// Go live with this stream key, or end the stream.
    Live(Option<String>),
    /// The PC was locked: pause the recording, as the small recorder does.
    Locked(bool),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RecPhase { #[default] Off, On, Paused, Saving }

#[derive(Clone, Debug)]
pub enum News {
    Saved { path: PathBuf, secs: f64, bytes: u64, note: Option<String> },
    Trouble(String),
}

#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub gpu: String,
    pub tier: Tier,
    /// Hardware encoders: codec, name, takes B-frames. Empty until looked up.
    pub codecs: Vec<(Codec, String, bool)>,
    /// `codecs` is complete.
    pub looked: bool,
}

#[derive(Clone, Default)]
pub struct Status {
    /// Shared texture handle and size.
    pub preview: Option<(isize, u32, u32)>,
    /// Real size of every running source.
    pub sizes: HashMap<u64, (u32, u32)>,
    pub errors: HashMap<u64, String>,
    pub rec: RecPhase,
    pub rec_secs: f64,
    pub rec_bytes: u64,
    pub rec_encoder: String,
    pub live: Option<rtmp::Phase>,
    pub live_secs: f64,
    pub live_kbps: u32,
    pub live_encoder: String,
    /// Pictures the connection was too slow for, and pictures this PC was too slow for.
    pub net_dropped: u64,
    pub late: u64,
    pub fps: f32,
    pub gpu_ms: f32,
    pub cpu: f32,
    pub free: Option<u64>,
    pub caps: Caps,
    pub news: Vec<News>,
}

/// Loudest sample since the last look, linear, as f32 bits: sound left/right, microphone.
#[derive(Default)]
pub struct Levels { v: [AtomicU32; 3] }
impl Levels {
    fn put(&self, i: usize, x: f32) { self.v[i].fetch_max(x.max(0.0).to_bits(), Ordering::Relaxed); }
    pub fn take(&self) -> [f32; 3] { std::array::from_fn(|i| f32::from_bits(self.v[i].swap(0, Ordering::Relaxed))) }
}

pub struct Engine {
    tx: Sender<Cmd>,
    wake: isize,
    pub status: Arc<Mutex<Status>>,
    pub levels: Arc<Levels>,
    /// A message is on its way to the window already.
    pub told: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// `notify`: this window gets this message when there is a new preview picture or status.
    pub fn start(setup: Studio, notify: Option<(HWND, u32)>) -> Engine {
        let (tx, rx) = channel();
        let wake = unsafe { CreateEventW(None, false, false, None) }.map(|h| h.0 as isize).unwrap_or(0);
        let (status, levels, told) = (Arc::new(Mutex::new(Status::default())), Arc::new(Levels::default()), Arc::new(AtomicBool::new(false)));
        let link = Link { status: status.clone(), levels: levels.clone(), told: told.clone(), notify: notify.map(|(h, m)| (h.0 as isize, m)), wake };
        let thread = std::thread::Builder::new().name("studio-engine".into()).spawn(move || run(setup, rx, link)).ok();
        Engine { tx, wake, status, levels, told, thread }
    }
    pub fn send(&self, c: Cmd) { let _ = self.tx.send(c); unsafe { let _ = SetEvent(HANDLE(self.wake as _)); } }
    pub fn status(&self) -> Status { self.status.lock().unwrap().clone() }
    /// Finish the file and the stream, then end.
    pub fn quit(&mut self) {
        self.send(Cmd::Quit);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

impl Drop for Engine { fn drop(&mut self) { self.quit(); unsafe { let _ = CloseHandle(HANDLE(self.wake as _)); } } }

struct Link { status: Arc<Mutex<Status>>, levels: Arc<Levels>, told: Arc<AtomicBool>, notify: Option<(isize, u32)>, wake: isize }

impl Link {
    fn tell(&self) {
        let Some((h, m)) = self.notify else { return };
        if self.told.swap(true, Ordering::SeqCst) { return; }
        // the window's message queue can be full: then the next change tries again
        if unsafe { PostMessageW(Some(HWND(h as _)), m, WPARAM(0), LPARAM(0)) }.is_err() { self.told.store(false, Ordering::SeqCst); }
    }
    fn news(&self, n: News) { self.status.lock().unwrap().news.push(n); self.tell(); }
    fn trouble(&self, m: impl Into<String>) { self.news(News::Trouble(m.into())); }
}

/// The graphics chip a device runs on, and what to expect of it.
pub fn chip(d: &IDXGIDevice) -> (String, Tier) {
    const QUALCOMM: [u32; 2] = [0x4D4F_4351, 0x5143];
    let Ok(desc) = (unsafe { d.GetAdapter().and_then(|a| a.GetDesc()) }) else { return ("Unknown".into(), Tier::Light) };
    let n = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
    let strong = !QUALCOMM.contains(&desc.VendorId) && desc.DedicatedVideoMemory >= 4 << 30;
    let name = String::from_utf16_lossy(&desc.Description[..n]);
    let tier = if strong { Tier::Strong } else if QUALCOMM.contains(&desc.VendorId) && snapdragon_x(&name) { Tier::Middle } else { Tier::Light };
    (name, tier)
}

/// "Qualcomm(R) Adreno(TM) X1-85 GPU", unlike "Qualcomm(R) Adreno(TM) 680 GPU".
fn snapdragon_x(name: &str) -> bool {
    name.split_whitespace().skip_while(|w| !w.starts_with("Adreno")).any(|w| w.strip_prefix('X').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
}

/// Ask Windows which hardware encoders there are, instead of guessing from the chip's name.
pub fn encoders() -> Vec<(Codec, String, bool)> {
    let mut out = Vec::new();
    for c in [Codec::H264, Codec::Hevc, Codec::Av1] {
        let Some(t) = replay::find_mft(MFT_CATEGORY_VIDEO_ENCODER, MFMediaType_Video, MFVideoFormat_NV12, crate::rec::file_sink::subtype(c), true) else { continue };
        unsafe {
            if let Ok(a) = t.GetAttributes() { let _ = a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1); }
            let b = t.cast::<ICodecAPI>().is_ok_and(|a| a.IsSupported(&CODECAPI_AVEncMPVDefaultBPictureCount).is_ok());
            out.push((c, crate::rec::file_sink::mft_name(&t).0, b));
            if let Ok(s) = t.cast::<IMFShutdown>() { let _ = s.Shutdown(); }
        }
    }
    out
}

// ---------- recorded time ----------

/// Which stretches of time are in the file. Pausing closes the current one.
pub struct Segments { v: Vec<(i64, i64, i64)> }

impl Segments {
    pub fn new(start: i64) -> Self { Segments { v: vec![(start, i64::MAX, 0)] } }
    fn last(&self) -> (i64, i64, i64) { self.v[self.v.len() - 1] }
    pub fn running(&self) -> bool { self.last().1 == i64::MAX }
    pub fn pause(&mut self, t: i64) { if self.running() { let l = self.v.last_mut().unwrap(); l.1 = t.max(l.0); } }
    pub fn resume(&mut self, t: i64) { if !self.running() { let l = self.last(); self.v.push((t.max(l.1), i64::MAX, l.2 + l.1 - l.0)); } }
    pub fn total(&self, now: i64) -> i64 { let l = self.last(); l.2 + (now.min(l.1) - l.0).max(0) }
    /// Time in the file of a moment, None when it isn't in it.
    pub fn at(&self, t: i64) -> Option<i64> { self.v.iter().rev().find(|s| t >= s.0 && t < s.1).map(|s| s.2 + t - s.0) }
    /// The parts of the audio frames [a, b) that are in the file: (from, to, position in the file).
    pub fn sound(&self, a: i64, b: i64) -> Vec<(i64, i64, i64)> {
        let f = audio::frames_for;
        self.v.iter().filter_map(|&(s, e, o)| {
            let (s, e, o) = (f(s), if e == i64::MAX { i64::MAX } else { f(e) }, f(o));
            let (x, y) = (a.max(s), b.min(e));
            (x < y).then_some((x, y, o + x - s))
        }).collect()
    }
}

// ---------- outputs ----------

struct Rec {
    sink: FileSink,
    comp: gpu::Compositor,
    rgb: Vec<u8>,
    path: PathBuf,
    segs: Segments,
    two_tracks: bool,
    fps: i64,
    dur: i64,
    tick: i64,
    late: u64,
    seen: u64,
    last_slot: Option<usize>,
    last_rel: i64,
    /// Stopped at this moment; closed once its sound has arrived.
    end: Option<i64>,
    note: Option<String>,
    kbps: u32,
    /// Number of the running file.
    part: u32,
    /// May go on in another file.
    split: bool,
    user_pause: bool,
}

struct Live {
    enc: replay::VideoEncoder,
    aac: Option<replay::AacEncoder>,
    header: Option<Vec<u8>>,
    comp: gpu::Compositor,
    net: Publisher,
    t0: i64,
    tick: i64,
    dur: i64,
    seen: u64,
    last_slot: Option<usize>,
    late: u64,
    sent: (Instant, u64),
}

/// The stream's clock starts a little above zero, so a picture that has to be decoded before it is
/// shown (B-frames) never gets a time before the start.
const LIVE_START_MS: i64 = 200;

/// A captured picture, the used part of its texture, and its size in pixels.
type Shot = (capture::Frame, ID3D11ShaderResourceView, [f32; 2], (u32, u32));
struct Cap { cap: capture::Capture, last: Option<Shot>, used: Instant }
struct Cam { cam: camera::Camera, tex: Option<CamTex>, seq: u64, used: Instant }
struct Still { made_of: String, made: Option<(ID3D11ShaderResourceView, (u32, u32))> }

/// Which running capture shows a source.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key { Monitor(isize), Window(isize) }

/// "… part 2.mp4" next to the first file.
fn part_name(first: &std::path::Path, part: u32) -> PathBuf {
    let stem = first.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut p = first.with_file_name(format!("{stem} part {part}.mp4"));
    let mut i = 2;
    while p.exists() { p = first.with_file_name(format!("{stem} part {part} ({i}).mp4")); i += 1; }
    p
}

/// Sound is mixed this far behind real time, so late packets still land in place (48 kHz frames).
const LAG: i64 = 4_800;
/// Which picture of a steady `fps` belongs to the moment `t`, and when that picture starts.
fn tick_at(t: i64, fps: i64) -> i64 { (t * fps + fps - 1) / 10_000_000 }
fn tick_time(tick: i64, fps: i64) -> i64 { tick * 10_000_000 / fps }
const FADE: i64 = 3_000_000;
/// A new scene waits at most this long for its sources to show something.
const PATIENCE: Duration = Duration::from_millis(700);
/// Captures and cameras of a scene that was left stay warm this long.
const KEEP: Duration = Duration::from_secs(4);

enum Out { Quit, DeviceLost }

fn run(mut setup: Studio, rx: Receiver<Cmd>, link: Link) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
    crate::sys::high_qos_current_thread();
    {
        let st = link.status.clone();
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let e = encoders();
            let mut st = st.lock().unwrap();
            // the defaults of a strong graphics chip count on its HEVC encoder
            if !e.iter().any(|c| c.0 == Codec::Hevc) { st.caps.tier = Tier::Light; }
            (st.caps.codecs, st.caps.looked) = (e, true);
        });
    }
    let mut size = (0, 0);
    let mut fails = 0;
    loop {
        let began = Instant::now();
        match Core::new(setup.clone(), &link, size) {
            Ok(mut c) => {
                let out = c.run(&rx);
                setup = c.set.clone();
                size = c.view;
                c.shut_down();
                match out {
                    Out::Quit => break,
                    Out::DeviceLost => link.trouble("The graphics driver restarted. The preview is starting again."),
                }
            }
            Err(e) => link.trouble(e),
        }
        fails = if began.elapsed() > Duration::from_secs(30) { 0 } else { fails + 1 };
        if fails >= 3 {
            link.trouble("The graphics chip can't be used right now. Close this window and open it again.");
            while !matches!(rx.recv(), Ok(Cmd::Quit) | Err(_)) {}
            break;
        }
        std::thread::sleep(Duration::from_millis(800));
    }
    unsafe { let _ = MFShutdown(); }
}

struct Core<'a> {
    link: &'a Link,
    dev: RecDevice,
    r: Renderer,
    tier: Tier,
    set: Studio,
    /// What is on screen; `next` waits for its sources.
    scene: Scene,
    next: Option<(Scene, Instant)>,
    fade: Option<i64>,
    canvas: Canvas,
    before: Option<Canvas>,
    preview: Option<Canvas>,
    view: (u32, u32),
    preview_seen: u64,
    preview_at: i64,
    /// Counts every change of the picture; whoever shows it remembers the last one it saw.
    change: u64,
    drawn: u64,
    caps: HashMap<Key, Cap>,
    keys: HashMap<u64, Key>,
    cams: HashMap<Option<String>, Cam>,
    stills: HashMap<u64, Still>,
    errors: HashMap<u64, String>,
    frame_ev: HANDLE,
    timer: HANDLE,
    clock: Arc<audio::Clock>,
    mixer: Arc<audio::Mixer>,
    sound: Option<audio::Source>,
    /// Microphone, its device, and gate and noise suppression.
    mic: Option<(audio::Source, Option<String>, (bool, bool))>,
    pcm: [Vec<f32>; 2],
    both: Vec<f32>,
    pcm16: Vec<i16>,
    rec: Option<Rec>,
    live: Option<Live>,
    locked: bool,
    frames: u32,
    second: Instant,
    usage: crate::perf::Usage,
    /// When the free space was looked at.
    disk: Option<Instant>,
}

impl<'a> Core<'a> {
    fn new(set: Studio, link: &'a Link, view: (u32, u32)) -> Result<Core<'a>, String> {
        let dev = RecDevice::new()?;
        // ahead of a game's own drawing, so the recording doesn't stutter when the card is busy
        unsafe { let _ = dev.dxgi.SetGPUThreadPriority(5); }
        let r = Renderer::new(&dev.device, &dev.ctx)?;
        let (gpu, tier) = chip(&dev.dxgi);
        {
            let mut s = link.status.lock().unwrap();
            let hevc = !s.caps.looked || s.caps.codecs.iter().any(|c| c.0 == Codec::Hevc);
            (s.caps.gpu, s.caps.tier) = (gpu, if hevc { tier } else { Tier::Light });
            s.preview = None;
        }
        let (w, h) = set.size.px();
        let canvas = r.canvas(w, h, false)?;
        let ev = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| e.message().to_string())?;
        let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0x1F0003) };
        let timer = timer.or_else(|_| unsafe { CreateWaitableTimerExW(None, None, 0, 0x1F0003) }).unwrap_or_default();
        let clock = Arc::new(audio::Clock::new());
        clock.start(qpc_100ns());
        let mut c = Core {
            link, dev, r, tier, scene: set.scene().clone(), set, next: None, fade: None, canvas, before: None, preview: None, view, preview_seen: 0, preview_at: 0,
            change: 1, drawn: 0, caps: HashMap::new(), keys: HashMap::new(), cams: HashMap::new(), stills: HashMap::new(), errors: HashMap::new(),
            frame_ev: ev, timer, mixer: Arc::new(audio::Mixer::new(clock.clone(), 2)), clock, sound: None, mic: None, pcm: Default::default(), both: Vec::new(), pcm16: Vec::new(),
            rec: None, live: None, locked: false, frames: 0, second: Instant::now(), usage: crate::perf::Usage::new(), disk: None,
        };
        c.sync_sound();
        c.sync_sources();
        Ok(c)
    }

    /// Which defaults fit, once the encoders are known.
    fn defaults(&self) -> Tier { self.link.status.lock().unwrap().caps.tier }

    fn now(&self) -> i64 { self.clock.rel(qpc_100ns()).unwrap_or(0) }

    fn touch(&mut self) { self.change += 1; }

    /// How often the sources are looked at: as often as the faster of file and stream needs.
    fn capture_fps(&self) -> u32 { self.set.fps.max(self.set.stream().fps) }

    // ---------- settings ----------

    fn setup(&mut self, set: Studio) {
        let was = self.capture_fps();
        let old = std::mem::replace(&mut self.set, set);
        let new = self.set.scene().clone();
        if new.id == self.scene.id {
            if new != self.scene { self.scene = new; self.touch(); }
            self.next = None;
        } else if let Some((s, _)) = self.next.as_mut().filter(|n| n.0.id == new.id) {
            *s = new;
        } else {
            self.next = Some((new, Instant::now()));
        }
        // on the running captures: starting them again would put black pictures into a recording
        let fps = self.capture_fps();
        for c in self.caps.values() {
            if old.cursor != self.set.cursor { c.cap.set_cursor(self.set.cursor); }
            if was != fps { c.cap.set_fps(fps); }
        }
        if old.size != self.set.size && self.rec.is_none() && self.live.is_none() { self.resize(); }
        self.sync_sound();
        self.sync_sources();
    }

    fn resize(&mut self) {
        let (w, h) = self.set.size.px();
        if (self.canvas.w, self.canvas.h) == (w, h) { return; }
        match self.r.canvas(w, h, false) {
            Ok(c) => { self.canvas = c; self.before = None; self.fade = None; self.drawn = 0; self.stills.clear(); self.touch(); }
            Err(e) => self.link.trouble(e),
        }
    }

    fn sync_sound(&mut self) {
        if self.sound.is_none() { self.sound = Some(audio::spawn(audio::Endpoint::Loopback, self.mixer.clone(), 0, audio::Voice::default())); }
        // the microphone only runs while it is on (Windows shows when an app listens)
        let want = !self.set.mic.muted;
        let fits = self.mic.as_ref().is_some_and(|m| m.1 == self.set.mic_device && m.2 == (self.set.gate, self.set.denoise));
        if !want || !fits { self.mic = None; }
        if want && self.mic.is_none() {
            let voice = audio::Voice { denoise: self.set.denoise, gate_db: self.set.gate.then_some(-48.0), gain: self.set.mic_boost };
            let s = audio::spawn(audio::Endpoint::Mic(self.set.mic_device.clone()), self.mixer.clone(), 1, voice);
            self.mic = Some((s, self.set.mic_device.clone(), (self.set.gate, self.set.denoise)));
        }
    }

    /// Start what the scene needs, let go of what it no longer does.
    fn sync_sources(&mut self) {
        let t = Instant::now();
        let fps = self.capture_fps();
        let mut errors = HashMap::new();
        let all: Vec<Source> = self.next.iter().flat_map(|n| n.0.sources.iter()).chain(&self.scene.sources).filter(|s| s.visible).cloned().collect();
        let mut done = HashSet::new();
        self.keys.clear();
        for s in &all {
            if !done.insert(s.id) { continue; }
            match &s.kind {
                Kind::Display { .. } | Kind::Window { .. } => {
                    let Some(target) = find::target(&s.kind) else {
                        errors.insert(s.id, if matches!(s.kind, Kind::Window { .. }) { "This window isn't open.".into() } else { "No display found.".to_string() });
                        continue;
                    };
                    let key = match target { Target::Window(h) => Key::Window(h), Target::Monitor(m) | Target::Region { mon: m, .. } => Key::Monitor(m) };
                    if let Some(c) = self.caps.get_mut(&key) {
                        c.used = t;
                    } else {
                        match capture::Capture::new(&self.dev, &target, self.frame_ev, self.set.cursor, true, fps) {
                            Ok(cap) => { self.caps.insert(key.clone(), Cap { cap, last: None, used: t }); }
                            Err(e) => { errors.insert(s.id, e); continue; }
                        }
                    }
                    self.keys.insert(s.id, key);
                }
                Kind::Camera { link, .. } => {
                    let c = self.cams.entry(link.clone()).or_insert_with(|| Cam { cam: camera::start(link.clone(), 1280, self.frame_ev), tex: None, seq: 0, used: t });
                    c.used = t;
                    if let Some(e) = c.cam.error.lock().unwrap().clone() { errors.insert(s.id, e); }
                }
                Kind::Image { .. } | Kind::Text { .. } => {
                    let h = self.canvas.h;
                    let made_of = match &s.kind { Kind::Text { .. } => format!("{h} {:?}", s.kind), k => format!("{k:?}") };
                    if self.stills.get(&s.id).is_none_or(|x| x.made_of != made_of) {
                        let img = match &s.kind {
                            Kind::Image { path } => super::still::picture(path),
                            Kind::Text { text, size, color, bold, plate } => super::still::text(text, (size * h as f32) as u32, *color, *bold, *plate).ok_or_else(|| "This text could not be drawn.".into()),
                            _ => continue,
                        };
                        let made = match img { Ok(i) => match self.r.upload(&i) {
                            Some(v) => Some((v, (i.w, i.h))),
                            None => { errors.insert(s.id, "The graphics chip can't show this picture.".into()); None }
                        }, Err(e) => { errors.insert(s.id, e); None } };
                        self.stills.insert(s.id, Still { made_of, made });
                        self.change += 1;
                    } else if self.stills[&s.id].made.is_none()
                        && let Some(e) = self.errors.get(&s.id) { errors.insert(s.id, e.clone()); }
                }
                Kind::Color { .. } => {}
            }
        }
        self.caps.retain(|_, c| c.used.elapsed() < KEEP);
        self.cams.retain(|_, c| c.used.elapsed() < KEEP);
        self.stills.retain(|id, _| self.set.scenes.iter().any(|s| s.sources.iter().any(|x| x.id == *id)));
        self.errors = errors;
        self.publish();
    }

    /// Sizes and problems for the window.
    fn publish(&self) {
        let mut sizes = HashMap::new();
        for s in self.scene.sources.iter().chain(self.next.iter().flat_map(|n| n.0.sources.iter())) {
            if let Some((_, px, _)) = self.fill(s) { sizes.insert(s.id, px); }
        }
        let mut st = self.link.status.lock().unwrap();
        if st.sizes != sizes || st.errors != self.errors { st.sizes = sizes; st.errors = self.errors.clone(); drop(st); self.link.tell(); }
    }

    // ---------- pictures ----------

    /// What a source shows right now: fill, size in pixels, the used part of the texture.
    fn fill(&self, s: &Source) -> Option<(Fill, (u32, u32), [f32; 2])> {
        const ALL: [f32; 2] = [1.0, 1.0];
        match &s.kind {
            Kind::Display { .. } | Kind::Window { .. } => {
                let key = self.keys.get(&s.id)?;
                let (_, v, part, px) = self.caps.get(key)?.last.as_ref()?;
                Some((if matches!(key, Key::Monitor(_)) { Fill::Opaque(v.clone()) } else { Fill::Picture(v.clone()) }, *px, *part))
            }
            Kind::Camera { link, .. } => { let t = self.cams.get(link)?.tex.as_ref()?; Some((t.fill(), (t.w, t.h), ALL)) }
            Kind::Image { .. } | Kind::Text { .. } => { let (v, px) = self.stills.get(&s.id)?.made.as_ref()?; Some((Fill::Picture(v.clone()), *px, ALL)) }
            Kind::Color { color } => Some((Fill::Color(color.map(|c| c as f32 / 255.0)), (1, 1), ALL)),
        }
    }

    fn layers(&self, scene: &Scene) -> Vec<Layer> {
        let aspect = self.canvas.w as f32 / self.canvas.h as f32;
        scene.sources.iter().rev().filter(|s| s.visible).filter_map(|s| {
            let (fill, px, part) = self.fill(s)?;
            let mut uv = content_uv(s.shape, px);
            for (i, v) in uv.iter_mut().enumerate() { *v *= part[i % 2]; }
            Some(Layer {
                rect: content_rect(s, Some(px), aspect), uv, fill, opacity: s.opacity.clamp(0.0, 1.0),
                radius: match s.shape { Shape::Full => 0.0, Shape::Rounded => 0.08, Shape::Circle => 0.5 },
                mirror: matches!(s.kind, Kind::Camera { mirror: true, .. }),
                key: s.key.filter(|_| matches!(s.kind, Kind::Camera { .. })),
            })
        }).collect()
    }

    /// The scene now, with the old one fading out over it.
    fn picture(&self, now: i64) -> Vec<Layer> {
        let mut v = self.layers(&self.scene);
        if let (Some(t0), Some(b)) = (self.fade, &self.before) {
            let left = 1.0 - ((now - t0) as f32 / FADE as f32).clamp(0.0, 1.0);
            v.push(Layer { rect: [0.0, 0.0, 1.0, 1.0], uv: [0.0, 0.0, 1.0, 1.0], fill: Fill::Opaque(b.srv.clone()), radius: 0.0, opacity: left, mirror: false, key: None });
        }
        v
    }

    /// What the encoders read: texture, part of it, and where that lands in the output.
    fn program(&mut self, now: i64) -> (ID3D11ShaderResourceView, [f32; 4], [f32; 4]) {
        let layers = self.picture(now);
        // one screen or window: straight from the capture, no canvas in between
        if let [Layer { rect: [x, y, w, h], uv, fill: Fill::Opaque(v), radius: 0.0, opacity, mirror: false, key: None }] = &layers[..]
            && *opacity >= 1.0 { return (v.clone(), *uv, [*x, *y, x + w, y + h]); }
        if self.drawn != self.change {
            self.r.draw(&self.canvas, layers.into_iter());
            self.drawn = self.change;
        }
        (self.canvas.srv.clone(), [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0])
    }

    /// Take in new frames from captures and cameras.
    fn collect(&mut self) {
        let (mut new, mut sized, mut gone) = (false, false, false);
        let mut skipped = 0;
        for c in self.caps.values_mut() {
            if c.cap.closed.load(Ordering::SeqCst) { gone = true; continue; }
            let (f, _) = c.cap.latest(&mut skipped);
            let Some(f) = f else { continue };
            let mut d = Default::default();
            unsafe { f.tex.GetDesc(&mut d); }
            let (cw, ch) = (f.content.0.min(d.Width).max(1), f.content.1.min(d.Height).max(1));
            let Some(v) = self.r.view(&f.tex) else { continue };
            new = true;
            sized |= c.last.as_ref().is_none_or(|l| l.3 != (cw, ch));
            // hand the old frame back only after the new one is in place
            c.last = Some((f, v, [cw as f32 / d.Width.max(1) as f32, ch as f32 / d.Height.max(1) as f32], (cw, ch)));
        }
        if gone { self.caps.retain(|_, c| !c.cap.closed.load(Ordering::SeqCst)); }
        for c in self.cams.values_mut() {
            let f = c.cam.frame.lock().unwrap();
            if f.seq == c.seq || f.w < 2 || f.h < 2 { continue; }
            c.seq = f.seq;
            if c.tex.as_ref().is_none_or(|t| (t.w, t.h) != (f.w, f.h)) { c.tex = CamTex::new(&self.r, f.w, f.h); sized = true; }
            if let Some(t) = &c.tex { t.upload(&self.r, &f.nv12); }
            new = true;
        }
        if new || gone { self.touch(); }
        // the window places a new source by its real size
        if sized { self.publish(); }
    }

    fn switch(&mut self, now: i64) {
        let Some((s, since)) = &self.next else { return };
        let ready = s.sources.iter().filter(|x| x.visible).all(|x| self.errors.contains_key(&x.id) || self.fill(x).is_some());
        if !ready && since.elapsed() < PATIENCE { return; }
        if self.set.transition == Transition::Fade {
            if self.before.is_none() { self.before = self.r.canvas(self.canvas.w, self.canvas.h, false).ok(); }
            let layers = self.picture(now);
            self.r.draw(&self.canvas, layers.into_iter());
            if let Some(b) = &self.before { self.r.copy(&self.canvas, b); self.fade = Some(now); }
        }
        self.scene = self.next.take().unwrap().0;
        self.touch();
        self.publish();
    }

    fn show(&mut self, now: i64) {
        self.preview_seen = self.change;
        // on a beat too, so small delays don't add up to missing pictures
        let beat = self.preview_at + self.preview_interval();
        self.preview_at = if now - beat < self.preview_interval() { beat } else { now };
        let (w, h) = self.view;
        if w == 0 { return; }
        if self.preview.as_ref().is_none_or(|p| (p.w, p.h) != (w, h)) {
            match self.r.canvas(w, h, true) {
                Ok(c) => { self.link.status.lock().unwrap().preview = Some((c.shared, w, h)); self.preview = Some(c); }
                Err(_) => return,
            }
        }
        let layers = if self.drawn == self.change {
            // already drawn for the encoder: only scale it
            vec![Layer { rect: [0.0, 0.0, 1.0, 1.0], uv: [0.0, 0.0, 1.0, 1.0], fill: Fill::Opaque(self.canvas.srv.clone()), radius: 0.0, opacity: 1.0, mirror: false, key: None }]
        } else { self.picture(now) };
        if let Some(p) = &self.preview { self.r.draw(p, layers.into_iter()); }
        // the window reads it with its own device: the commands must have reached the chip
        self.r.flush();
        self.link.tell();
    }

    // ---------- recording ----------

    fn start_rec(&mut self) {
        if self.rec.is_some() { return; }
        self.resize();
        let dir = crate::sys::videos_dir();
        if let Some(free) = crate::sys::free_bytes(&dir).filter(|b| *b < crate::sys::GB / 2) {
            self.link.trouble(format!("Only {} free on this drive. Make some room first.", crate::ui::size(free)));
            return;
        }
        let path = crate::sys::new_file(&dir, "Cosmos Record", "mp4");
        let (w, h) = (self.canvas.w, self.canvas.h);
        let two = self.set.mic_track;
        let enc = self.set.recording(self.defaults());
        let open = FileSink::open(&self.dev, &path, w, h, self.set.fps, &enc, 1 + two as usize, self.set.split != Split::Off)
            .and_then(|(s, tell, log)| gpu::Compositor::new(&self.dev.device, &self.dev.ctx, w, h, s.gpu).map(|c| (s, tell, log, c)));
        match open {
            Ok((sink, tell, log, comp)) => {
                crate::sys::log(&format!("big window {w}x{h} {} fps: {}", self.set.fps, log.join("; ")));
                self.link.status.lock().unwrap().rec_encoder = sink.encoder.clone();
                if self.set.split != Split::Off && !sink.splits() { self.link.trouble("This recording can't be split here, so it becomes one file."); }
                let now = self.now();
                if let Some(t) = tell { self.link.trouble(t); }
                self.rec = Some(Rec {
                    sink, comp, rgb: Vec::new(), path, segs: Segments::new(now), two_tracks: two, fps: self.set.fps.max(1) as i64, dur: 10_000_000 / self.set.fps.max(1) as i64,
                    tick: -1, late: 0, kbps: enc.kbps, part: 1, split: self.set.split != Split::Off,
                    seen: 0, last_slot: None, last_rel: -1, end: None, note: None, user_pause: false,
                });
                if self.locked { self.pause(None); }
            }
            Err(e) => { let _ = std::fs::remove_file(&path); crate::sys::log(&format!("big window, no encoder: {e}")); self.link.trouble(crate::rec::NO_ENCODER); }
        }
    }

    /// `on`: the button; None: only follow the screen lock.
    fn pause(&mut self, on: Option<bool>) {
        let (now, locked) = (self.now(), self.locked);
        if let Some(r) = self.rec.as_mut().filter(|r| r.end.is_none()) {
            if let Some(p) = on { r.user_pause = p; }
            if r.user_pause || locked { r.segs.pause(now); } else if !r.segs.running() { r.segs.resume(now); r.seen = 0; }
        }
    }

    fn stop_rec(&mut self) {
        let now = self.now();
        if let Some(r) = self.rec.as_mut().filter(|r| r.end.is_none()) { r.segs.pause(now); r.end = Some(now); }
    }

    /// A recording has a steady beat like a stream: one picture per tick, the last one again when
    /// nothing changed.
    fn record(&mut self, now: i64) -> Result<(), String> {
        let Some(r) = self.rec.as_mut() else { return Ok(()) };
        let Some(rel) = r.segs.at(now).filter(|_| r.segs.running()) else { return Ok(()) };
        let tick = tick_at(rel, r.fps);
        if tick <= r.tick { return Ok(()); }
        // more than one tick late: those pictures are lost. The first second doesn't count, the encoder is still warming up
        if r.last_slot.is_some() && rel > 10_000_000 { r.late += (tick - r.tick - 1) as u64; }
        r.tick = tick;
        let t = tick_time(tick, r.fps).max(r.last_rel + 1);
        if r.seen == self.change && r.last_slot.is_some() {
            self.repeat(t)?;
        } else {
            let (view, src, dst) = self.program(now);
            let change = self.change;
            let r = self.rec.as_mut().unwrap();
            r.comp.params.src = src;
            r.comp.params.dst = dst;
            let mut slot = 0;
            if r.sink.gpu {
                slot = r.comp.convert(&view);
                r.sink.video_gpu(r.comp.slot_texture(slot), t, r.dur)
            } else {
                if !r.comp.convert_rgb(&view, &mut r.rgb) { return Ok(()); }
                r.sink.video_cpu(&r.rgb, t, r.dur)
            }.map_err(|e| format!("The encoder stopped: {} (0x{:08X})", e.message(), e.code().0))?;
            (r.seen, r.last_rel, r.last_slot) = (change, t, Some(slot));
        }
        self.frames += (self.live.is_none()) as u32;
        self.split(t);
        Ok(())
    }

    /// Go on in the next file when this one is long or big enough. `t`: the last picture's time.
    fn split(&mut self, t: i64) {
        let Some(r) = self.rec.as_mut().filter(|r| r.split && r.end.is_none()) else { return };
        let Some((start, bytes)) = r.sink.part() else { return };
        if !self.set.split_due((t - start) as f64 / 1e7, bytes, r.kbps) { return; }
        r.part += 1;
        let path = part_name(&r.path, r.part);
        if let Err(e) = r.sink.cut(path, t) {
            r.split = false;
            self.link.trouble(format!("No new file could be started, the recording goes on in this one. {e}"));
        }
    }

    /// The last picture once more, at `rel` in the file.
    fn repeat(&mut self, rel: i64) -> Result<(), String> {
        let Some(r) = self.rec.as_mut() else { return Ok(()) };
        let Some(slot) = r.last_slot.filter(|_| rel > r.last_rel) else { return Ok(()) };
        if r.sink.gpu { r.sink.video_gpu(r.comp.slot_texture(slot), rel, r.dur) } else { r.sink.video_cpu(&r.rgb, rel, r.dur) }
            .map_err(|e| format!("The encoder stopped: {} (0x{:08X})", e.message(), e.code().0))?;
        r.last_rel = rel;
        Ok(())
    }

    fn close_rec(&mut self, note: Option<String>) {
        let now = self.now();
        let total = self.rec.as_ref().map(|r| r.segs.total(now)).unwrap_or(0);
        // only when the beat stopped early (an error, a restarted driver): the last picture stays until the end
        if self.rec.as_ref().is_some_and(|r| total - r.last_rel > 2 * r.dur) { let _ = self.repeat(total); }
        let Some(r) = self.rec.take() else { return };
        let empty = r.last_slot.is_none();
        let Rec { sink, path, note: n2, .. } = r;
        let mut note = note.or(n2);
        let mut more = Vec::new();
        match sink.finish() { Ok(m) => more = m, Err(e) => note = Some(format!("The file could not be finished: {}", e.message())) }
        if !more.is_empty() && note.is_none() { note = Some(format!("In {} files", more.len() + 1)); }
        if empty {
            let _ = std::fs::remove_file(&path);
            self.link.trouble(note.unwrap_or_else(|| "Nothing was recorded.".into()));
        } else {
            let bytes = std::iter::once(&path).chain(&more).filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
            self.link.news(News::Saved { path, secs: total as f64 / 1e7, bytes, note });
        }
        if self.live.is_none() { self.resize(); }
    }

    // ---------- live ----------

    fn start_live(&mut self, key: String) {
        if self.live.is_some() { return; }
        let q = self.set.stream();
        let enc = self.set.live(self.defaults());
        let (w, h) = q.size.px();
        let go = || -> Result<Live, String> {
            let m = self.dev.manager.as_ref().ok_or("The hardware encoder isn't available.")?;
            let comp = gpu::Compositor::new(&self.dev.device, &self.dev.ctx, w, h, true)?;
            // an encoder may refuse B-frames or a rate mode: then its own settings
            let mut v = Err(String::new());
            for e in enc.attempts() {
                v = replay::VideoEncoder::new(m, &e, w, h, q.fps);
                match &v { Ok(_) => break, Err(x) => crate::sys::log(&format!("stream encoder {:?}: {x}", e.tuned)) }
            }
            let v = v?;
            let aac = replay::AacEncoder::new(enc.audio_kbps)?;
            let net = Publisher::start(&self.set.server(), key, rtmp::Meta { w, h, fps: q.fps, video_kbps: enc.kbps, audio_kbps: enc.audio_kbps })?;
            Ok(Live { enc: v, aac: Some(aac), header: None, comp, net, t0: self.now(), tick: 0, dur: 10_000_000 / q.fps.max(1) as i64, seen: 0, last_slot: None, late: 0, sent: (Instant::now(), 0) })
        };
        match go() {
            Ok(l) => {
                {
                    let mut s = self.link.status.lock().unwrap();
                    s.live_encoder = l.enc.name.clone();
                    s.live = Some(rtmp::Phase::Connecting);
                }
                self.live = Some(l);
                if self.set.record_live && self.rec.is_none() { self.start_rec(); }
            }
            Err(e) => self.link.trouble(format!("Could not go live. {e}")),
        }
        self.link.tell();
    }

    /// A stream has a steady beat: one picture per tick, the last one again when nothing changed.
    fn stream(&mut self, now: i64) -> Result<(), String> {
        let Some(l) = &mut self.live else { return Ok(()) };
        let due = (now - l.t0) / l.dur;
        if due > l.tick {
            // more than one tick late: those pictures are lost, time goes on
            let missed = if l.last_slot.is_some() { (due - l.tick - 1).max(0) as u64 } else { 0 };
            l.late += missed;
            l.tick = due;
            if l.net.phase() == rtmp::Phase::Live {
                if l.net.take_want_key() { l.enc.want_key(); }
                if l.seen != self.change || l.last_slot.is_none() {
                    let (view, src, dst) = self.program(now);
                    let l = self.live.as_mut().unwrap();
                    l.comp.params.src = src;
                    l.comp.params.dst = dst;
                    l.last_slot = Some(l.comp.convert(&view));
                    l.seen = self.change;
                }
                let l = self.live.as_mut().unwrap();
                if let Some(s) = l.last_slot { l.enc.submit(l.comp.slot_texture(s), l.tick * l.dur, l.dur)?; }
                self.frames += 1;
            }
        }
        let l = self.live.as_mut().unwrap();
        let mut done = Vec::new();
        l.enc.pump(&mut |p| done.push(p))?;
        for p in done {
            if l.header.is_none() {
                l.header = l.enc.header();
            }
            l.net.video(&p.data, l.header.as_deref(), p.t / 10_000 + LIVE_START_MS, p.dts / 10_000 + LIVE_START_MS, p.key);
        }
        Ok(())
    }

    /// `wait`: until the goodbye is sent. A running recording must not wait for a bad connection.
    fn stop_live(&mut self, wait: bool) {
        if let Some(l) = self.live.take() {
            l.net.stop();
            let net = l.net;
            if wait || self.rec.is_none() { drop(net); } else { std::thread::spawn(move || drop(net)); }
            let mut s = self.link.status.lock().unwrap();
            s.live = None;
            s.live_kbps = 0;
        }
        if self.rec.is_none() { self.resize(); }
        self.link.tell();
    }

    // ---------- sound ----------

    fn listen(&mut self, now: i64) -> Result<(), String> {
        let until = audio::frames_for(now) - LAG;
        if until - self.mixer.emitted() < 960 { return Ok(()); }
        let Some(from) = self.mixer.pull(until, &mut self.pcm) else { return Ok(()) };
        for (t, g) in [(0, self.set.sound.gain()), (1, self.set.mic.gain())] {
            if g != 1.0 { for s in self.pcm[t].iter_mut() { *s *= g; } }
        }
        let peak = |b: &[f32], c: usize| b.iter().skip(c).step_by(2).fold(0f32, |m, s| m.max(s.abs()));
        self.link.levels.put(0, peak(&self.pcm[0], 0));
        self.link.levels.put(1, peak(&self.pcm[0], 1));
        self.link.levels.put(2, peak(&self.pcm[1], 0).max(peak(&self.pcm[1], 1)));
        self.both.clear();
        self.both.extend(self.pcm[0].iter().zip(&self.pcm[1]).map(|(a, b)| a + b));
        if let Some(r) = &mut self.rec {
            for (a, b, at) in r.segs.sound(from, until) {
                let part = ((a - from) as usize * 2)..((b - from) as usize * 2);
                let tracks: &[&Vec<f32>] = if r.two_tracks { &[&self.pcm[0], &self.pcm[1]] } else { &[&self.both] };
                for (i, t) in tracks.iter().enumerate() {
                    audio::to_i16(&t[part.clone()], &mut self.pcm16);
                    r.sink.audio(i, &self.pcm16, audio::frames_to_100ns(at)).map_err(|e| format!("Sound: {}", e.message()))?;
                }
            }
        }
        if let Some(l) = &mut self.live {
            let t = audio::frames_to_100ns(from) - l.t0;
            if t >= 0 && l.net.phase() == rtmp::Phase::Live {
                audio::to_i16(&self.both, &mut self.pcm16);
                let net = &l.net;
                if let Some(a) = &mut l.aac { a.encode(&self.pcm16, t, &mut |p| net.audio(p.data, p.t / 10_000 + LIVE_START_MS))?; }
            }
        }
        Ok(())
    }

    // ---------- the loop ----------

    fn run(&mut self, rx: &Receiver<Cmd>) -> Out {
        let events = [self.frame_ev, HANDLE(self.link.wake as _), self.timer];
        let mut quit = false;
        let mut before = self.now();
        loop {
            self.wait(&events);
            while let Ok(c) = rx.try_recv() {
                match c {
                    Cmd::Setup(s) => self.setup(*s),
                    Cmd::Preview(w, h) => {
                        let v = (w.min(self.canvas.w) & !1, h.min(self.canvas.h) & !1);
                        if v != self.view { self.view = v; self.preview_seen = 0; if w == 0 { self.preview = None; self.link.status.lock().unwrap().preview = None; } }
                    }
                    Cmd::Record(true) => self.start_rec(),
                    Cmd::Record(false) => self.stop_rec(),
                    Cmd::Pause(p) => self.pause(Some(p)),
                    Cmd::Locked(l) => { self.locked = l; self.pause(None); }
                    Cmd::Live(Some(k)) => self.start_live(k),
                    Cmd::Live(None) => self.stop_live(false),
                    Cmd::Quit => { quit = true; self.stop_live(true); self.stop_rec(); }
                }
                self.phases();
            }
            self.collect();
            let now = self.now();
            if now - before > audio::SLEPT { self.slept(before, now); }
            before = now;
            self.switch(now);
            if let Some(t0) = self.fade {
                self.touch();
                if now - t0 >= FADE { self.fade = None; }
            }
            if let Err(e) = self.record(now) { self.close_rec(Some(e)); }
            if let Err(e) = self.stream(now) { self.stop_live(false); self.link.trouble(format!("The stream ended. {e}")); }
            if self.view.0 != 0 && self.preview_seen != self.change && now - self.preview_at >= self.preview_interval() - 10_000 { self.show(now); }
            if let Err(e) = self.listen(now) { self.close_rec(Some(e)); self.stop_live(false); }
            // stopped: the file closes when the sound up to that moment is in it
            if let Some(end) = self.rec.as_ref().and_then(|r| r.end)
                && self.mixer.emitted() >= audio::frames_for(end) { self.close_rec(None); self.phases(); }
            if quit && self.rec.is_none() { return Out::Quit; }
            if self.second.elapsed() >= Duration::from_secs(1) && self.each_second() { return if quit { Out::Quit } else { Out::DeviceLost }; }
        }
    }

    /// The PC was asleep from `from` to `to`: that time is not in the file, and no picture was late.
    fn slept(&mut self, from: i64, to: i64) {
        if let Some(r) = self.rec.as_mut().filter(|r| r.end.is_none() && r.segs.running()) { r.segs.pause(from); r.segs.resume(to); r.seen = 0; }
        if let Some(l) = &mut self.live { l.tick = (to - l.t0) / l.dur; }
    }

    fn preview_interval(&self) -> i64 { if self.tier != Tier::Light { 10_000_000 / 60 } else { 10_000_000 / 30 } }

    /// Sleep until a source has something new, a command arrives, or the next thing is due.
    fn wait(&self, events: &[HANDLE]) {
        let now = self.now();
        let busy = self.rec.is_some() || self.live.is_some();
        let mut at = now + if busy { 200_000 } else if self.view.0 != 0 { 400_000 } else { 2_000_000 };
        if let Some(l) = &self.live { at = at.min(l.t0 + (l.tick + 1) * l.dur); }
        if let Some((r, t)) = self.rec.as_ref().filter(|r| r.segs.running()).and_then(|r| Some((r, r.segs.at(now)?))) { at = at.min(now + tick_time(r.tick + 1, r.fps) - t); }
        if self.view.0 != 0 && self.preview_seen != self.change { at = at.min(self.preview_at + self.preview_interval()); }
        if self.fade.is_some() || self.next.is_some() { at = at.min(now + 10_000_000 / self.set.fps.max(1) as i64); }
        let left = at - now;
        if left <= 0 { return; }
        unsafe {
            let due = -left;
            if SetWaitableTimer(self.timer, &due, 0, None, None, false).is_ok() { WaitForMultipleObjects(events, false, 1000); }
            else { WaitForMultipleObjects(&events[..2], false, (left / 10_000).max(1) as u32); }
        }
    }

    fn phases(&self) {
        let now = self.now();
        let mut s = self.link.status.lock().unwrap();
        s.rec = match &self.rec { None => RecPhase::Off, Some(r) if r.end.is_some() => RecPhase::Saving, Some(r) if r.segs.running() => RecPhase::On, Some(_) => RecPhase::Paused };
        s.rec_secs = self.rec.as_ref().map(|r| r.segs.total(now) as f64 / 1e7).unwrap_or(0.0);
        drop(s);
        self.link.tell();
    }

    /// Once a second: numbers for the status line, lost windows, disk space. True = the driver is gone.
    fn each_second(&mut self) -> bool {
        let secs = self.second.elapsed().as_secs_f32();
        self.second = Instant::now();
        if unsafe { self.dev.device.GetDeviceRemovedReason() }.is_err() { return true; }
        self.sync_sources();
        for (what, e) in [self.sound.as_ref(), self.mic.as_ref().map(|m| &m.0)].into_iter().flatten().filter_map(|s| s.error.lock().unwrap().take().map(|e| (s.what.clone(), e))).collect::<Vec<_>>() {
            crate::sys::log(&format!("big window, {what}: {e}"));
            self.link.trouble(if what == "microphone" { "The microphone can't be used. Check that it is plugged in and that Windows lets apps use it." }
                else { "This PC's sound can't be picked up. Check that a speaker or headphones are connected." });
        }
        let mut full = false;
        if self.disk.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            self.disk = Some(Instant::now());
            let free = crate::sys::free_bytes(&crate::sys::videos_dir());
            full = free.is_some_and(|b| b < 300 << 20);
            self.link.status.lock().unwrap().free = free;
        }
        if full && self.rec.as_ref().is_some_and(|r| r.end.is_none()) {
            self.rec.as_mut().unwrap().note = Some("The disk is almost full, so the recording was stopped.".into());
            self.stop_rec();
        }
        let mut ms: Vec<f32> = Vec::new();
        for c in [self.rec.as_mut().map(|r| &mut r.comp), self.live.as_mut().map(|l| &mut l.comp)].into_iter().flatten() { ms.append(&mut c.gpu_ms); }
        let bytes = self.rec.as_ref().and_then(|r| std::fs::metadata(&r.path).ok()).map(|m| m.len()).unwrap_or(0);
        let now = self.now();
        let (cpu, _, _) = self.usage.sample();
        let mut failed = None;
        {
            let mut s = self.link.status.lock().unwrap();
            s.fps = self.frames as f32 / secs;
            s.gpu_ms = if ms.is_empty() { 0.0 } else { ms.iter().sum::<f32>() / ms.len() as f32 };
            s.cpu = cpu as f32;
            s.rec_bytes = bytes;
            s.late = self.rec.as_ref().map_or(0, |r| r.late);
            if let Some(l) = &mut self.live {
                let p = l.net.phase();
                let b = l.net.sent_bytes();
                s.live_kbps = ((b - l.sent.1) as f64 * 8.0 / 1000.0 / l.sent.0.elapsed().as_secs_f64().max(0.001)) as u32;
                l.sent = (Instant::now(), b);
                s.net_dropped = l.net.dropped();
                s.late += l.late + l.enc.dropped;
                s.live_secs = (now - l.t0) as f64 / 1e7;
                if let rtmp::Phase::Failed(m) = &p { failed = Some(m.clone()); }
                s.live = Some(p);
            }
        }
        if let Some(m) = failed { self.stop_live(false); self.link.trouble(format!("The stream ended. {m}")); }
        self.frames = 0;
        self.phases();
        false
    }

    fn shut_down(mut self) {
        self.stop_live(true);
        if self.rec.is_some() { self.close_rec(Some("The graphics driver restarted, so the recording was stopped.".into())); }
        // before the window is told: the shared picture is gone in a moment
        self.link.status.lock().unwrap().preview = None;
        self.phases();
        self.caps.clear();
        self.cams.clear();
        self.sound = None;
        self.mic = None;
        unsafe { let _ = CloseHandle(self.frame_ev); let _ = CloseHandle(self.timer); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_by_name() {
        assert!(snapdragon_x("Qualcomm(R) Adreno(TM) X1-85 GPU") && snapdragon_x("Snapdragon(R) X Elite - X1E80100 - Qualcomm(R) Adreno(TM) X1-45 GPU"));
        assert!(!snapdragon_x("Qualcomm(R) Adreno(TM) 680 GPU") && !snapdragon_x("AMD Radeon RX 7900 GRE") && !snapdragon_x(""));
    }

    #[test]
    fn steady_beat() {
        for fps in [30, 60] {
            for n in 0..200_000 {
                let t = tick_time(n, fps);
                // exactly on time it is this picture, just before it is still the one before
                assert_eq!(tick_at(t, fps), n);
                if n > 0 { assert_eq!(tick_at(t - 1, fps), n - 1); }
            }
        }
    }

    #[test]
    fn pauses_are_not_in_the_file() {
        const S: i64 = 10_000_000;
        let mut g = Segments::new(10 * S);
        assert_eq!((g.at(9 * S), g.at(12 * S)), (None, Some(2 * S)));
        g.pause(13 * S);
        assert_eq!((g.total(20 * S), g.at(14 * S)), (3 * S, None));
        g.resume(20 * S);
        assert_eq!((g.total(21 * S), g.at(21 * S), g.at(12 * S)), (4 * S, Some(4 * S), Some(2 * S)));
        // sound that arrives late still falls in the right stretch, and nothing is lost at the seam
        let f = 48_000;
        assert_eq!(g.sound(12 * f, 21 * f), [(12 * f, 13 * f, 2 * f), (20 * f, 21 * f, 3 * f)]);
        assert_eq!(g.sound(13 * f, 20 * f), []);
    }

    #[test]
    fn levels_keep_the_loudest() {
        let l = Levels::default();
        for v in [0.2, 0.7, 0.4] { l.put(0, v); }
        assert_eq!(l.take(), [0.7, 0.0, 0.0]);
        assert_eq!(l.take()[0], 0.0);
    }
}
