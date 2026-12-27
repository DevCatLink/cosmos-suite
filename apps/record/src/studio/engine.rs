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
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::Interface;

use super::find;
use super::model::*;
use super::pictures::{Done, Loader, Pic, Show};
use super::player::Player;
use super::programs::Running;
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
    /// Instant replay: keep the last seconds in memory, or stop that.
    Keep(bool),
    SaveReplay,
    /// The program as a picture file.
    Shot,
    /// Go live with this stream key, or end the stream.
    Live(Option<String>),
    /// Play this source's video from the start.
    Again(u64),
    /// The PC was locked: pause the recording, as the small recorder does.
    Locked(bool),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RecPhase { #[default] Off, On, Paused, Saving }

#[derive(Clone, Debug)]
pub enum News {
    Saved { path: PathBuf, secs: f64, bytes: u64, note: Option<String> },
    Picture(PathBuf),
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
    /// Shared texture handle and size. In studio mode the first is the prepared scene, the second
    /// what is on air; else only the first.
    pub preview: [Option<(isize, u32, u32)>; 2],
    /// Instant replay: seconds and bytes in memory.
    pub keep: Option<(f64, usize)>,
    /// Real size of every running source.
    pub sizes: HashMap<u64, (u32, u32)>,
    pub errors: HashMap<u64, String>,
    /// Why a program can't be heard, by its place in the mix.
    pub silent: HashMap<usize, &'static str>,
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

/// Loudest sample since the last look, linear, as f32 bits: sound left/right, microphone, single programs.
#[derive(Default)]
pub struct Levels { v: [AtomicU32; LEVELS] }
pub const LEVELS: usize = 3 + APPS;
impl Levels {
    fn put(&self, i: usize, x: f32) { self.v[i].fetch_max(x.max(0.0).to_bits(), Ordering::Relaxed); }
    pub fn take(&self) -> [f32; LEVELS] { std::array::from_fn(|i| f32::from_bits(self.v[i].swap(0, Ordering::Relaxed))) }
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

#[derive(Clone)]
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

/// Instant replay: the last seconds, encoded, in memory.
struct Keep {
    enc: replay::VideoEncoder,
    aac: Option<replay::AacEncoder>,
    comp: gpu::Compositor,
    ring: replay::Ring,
    t0: i64,
    tick: i64,
    dur: i64,
    seen: u64,
    last_slot: Option<usize>,
}

/// The stream's clock starts a little above zero, so a picture that has to be decoded before it is
/// shown (B-frames) never gets a time before the start.
const LIVE_START_MS: i64 = 200;

/// A captured picture, the used part of its texture, and its size in pixels.
type Shot = (capture::Frame, ID3D11ShaderResourceView, [f32; 2], (u32, u32));
struct Cap { cap: capture::Capture, last: Option<Shot>, used: Instant }
struct Cam { cam: camera::Camera, tex: Option<CamTex>, seq: u64, used: Instant, born: Instant, trouble: Option<String> }
/// A video file that plays. `air`: it is heard and seen by the recording, not only while preparing.
struct Vid { player: Player, tex: Option<CamTex>, seq: u64, air: bool, born: Instant, trouble: Option<String> }
/// A running slideshow: its folder, order, and which state of the folder it knows.
struct Slides { show: Show, folder: PathBuf, shuffle: bool, state: u64 }
/// A camera or file that failed is tried again after this time: it may be plugged in, or be back.
const RETRY: Duration = Duration::from_secs(3);
/// Longest side of a picture source, which can be cut and enlarged, and of a slide.
const BIG: u32 = 4096;
const SLIDE: u32 = 2560;
/// Microphone, its device, and gate, noise suppression and levelling.
type Mic = (audio::Source, Option<String>, (bool, bool, bool));
const NOT_ALONE: &str = "Can't be recorded";
const TRACKS: usize = 3 + APPS;
/// A program that is recorded on its own, while it runs.
struct App { exe: String, heard: Option<(Running, audio::Source)>, tried: Instant, silent: Option<&'static str> }
type Still = Result<(ID3D11ShaderResourceView, (u32, u32)), String>;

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
/// A new scene waits at most this long for its sources to show something.
const PATIENCE: Duration = Duration::from_millis(700);
/// Captures and cameras of a scene that was left stay warm this long.
const KEEP: Duration = Duration::from_secs(4);

enum Out { Quit, DeviceLost }

/// A moment (0..1) of the change from the picture `old` to the scene `new`.
fn change(how: Transition, at: f32, mut new: Vec<Layer>, old: Layer) -> Vec<Layer> {
    let at = at.clamp(0.0, 1.0);
    // starts and ends gently
    let k = at * at * (3.0 - 2.0 * at);
    match how {
        Transition::Cut => {}
        Transition::Fade => new.push(Layer { opacity: 1.0 - at, ..old }),
        // the old one is drawn last, so parts of new sources that reach over the edge stay hidden
        Transition::Slide => {
            for l in new.iter_mut() { l.rect[0] += 1.0 - k; }
            new.push(Layer { rect: [-k, 0.0, 1.0, 1.0], ..old });
        }
        Transition::Swipe => new.push(Layer { rect: [k, 0.0, 1.0 - k, 1.0], uv: [k, 0.0, 1.0, 1.0], ..old }),
        Transition::Black => {
            if at < 0.5 { new = vec![old]; }
            new.push(Layer { opacity: 1.0 - (at * 2.0 - 1.0).abs(), ..Layer::whole(Fill::Color([0.0; 3])) });
        }
    }
    new
}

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
    // instant replay was on when the driver restarted
    let mut replay = false;
    let mut fails = 0;
    loop {
        let began = Instant::now();
        match Core::new(setup.clone(), &link, size) {
            Ok(mut c) => {
                if replay { c.start_keep(); }
                let out = c.run(&rx);
                setup = c.set.clone();
                replay = c.keep.is_some();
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
    preview: [Option<Canvas>; 2],
    view: (u32, u32),
    preview_seen: u64,
    preview_at: i64,
    /// Counts every change of the picture; whoever shows it remembers the last one it saw.
    change: u64,
    drawn: u64,
    caps: HashMap<Key, Cap>,
    /// Which capture shows a source of this kind.
    keys: Vec<(Kind, Key)>,
    cams: HashMap<Option<String>, Cam>,
    vids: HashMap<(u64, PathBuf), Vid>,
    /// Texts by what they were made of.
    stills: HashMap<String, Still>,
    loader: Loader,
    pics: HashMap<Pic, Still>,
    folders: HashMap<PathBuf, Vec<PathBuf>>,
    /// Counts what changed in the folders.
    listed: u64,
    shows: HashMap<u64, Slides>,
    /// The slideshows that run now, and their seconds per picture.
    slides: Vec<(u64, u32)>,
    moment: Moment,
    errors: HashMap<u64, String>,
    frame_ev: HANDLE,
    timer: HANDLE,
    clock: Arc<audio::Clock>,
    mixer: Arc<audio::Mixer>,
    sound: Option<audio::Source>,
    mic: Option<Mic>,
    apps: HashMap<usize, App>,
    talk: audio::Ramp,
    duck: audio::Ramp,
    limit: audio::Limiter,
    /// The PC, the microphone, video files, single programs.
    pcm: [Vec<f32>; TRACKS],
    both: Vec<f32>,
    pcm16: Vec<i16>,
    rec: Option<Rec>,
    live: Option<Live>,
    keep: Option<Keep>,
    /// Files being written on their own threads.
    saving: Vec<JoinHandle<()>>,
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
            s.preview = [None; 2];
        }
        let (w, h) = set.size.px();
        let canvas = r.canvas(w, h, false)?;
        let ev = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| e.message().to_string())?;
        let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0x1F0003) };
        let timer = timer.or_else(|_| unsafe { CreateWaitableTimerExW(None, None, 0, 0x1F0003) }).unwrap_or_default();
        let clock = Arc::new(audio::Clock::new());
        clock.start(qpc_100ns());
        let mut c = Core {
            link, dev, r, tier, scene: set.program().clone(), set, next: None, fade: None, canvas, before: None, preview: [None, None], view, preview_seen: 0, preview_at: 0,
            change: 1, drawn: 0, caps: HashMap::new(), keys: Vec::new(), cams: HashMap::new(), vids: HashMap::new(), stills: HashMap::new(), loader: Loader::new(ev), pics: HashMap::new(), folders: HashMap::new(), listed: 0, shows: HashMap::new(), slides: Vec::new(), moment: Moment::default(), errors: HashMap::new(),
            frame_ev: ev, timer, mixer: Arc::new(audio::Mixer::new(clock.clone(), TRACKS)), clock, sound: None, mic: None, apps: HashMap::new(), talk: audio::Ramp::new(0.0), duck: audio::Ramp::new(1.0), limit: audio::Limiter::new(0.97), pcm: Default::default(), both: Vec::new(), pcm16: Vec::new(),
            rec: None, live: None, keep: None, saving: Vec::new(), locked: false, frames: 0, second: Instant::now(), usage: crate::perf::Usage::new(), disk: None,
        };
        c.sync_sound();
        c.tick(0);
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
        let new = self.set.program().clone();
        if old.takes != self.set.takes {
            self.next = Some((new, Instant::now()));
        } else if let Some((s, _)) = self.next.as_mut().filter(|n| n.0.id == new.id) {
            *s = new;
        } else if new.id == self.scene.id {
            if new != self.scene { self.scene = new; self.touch(); }
            self.next = None;
        } else {
            self.next = Some((new, Instant::now()));
        }
        if self.set.prepare != old.prepare || self.set.prepare && self.set.scene() != old.scene() { self.touch(); }
        // on the running captures: starting them again would put black pictures into a recording
        let fps = self.capture_fps();
        for c in self.caps.values() {
            if old.cursor != self.set.cursor { c.cap.set_cursor(self.set.cursor); }
            if was != fps { c.cap.set_fps(fps); }
        }
        if old.size != self.set.size && self.rec.is_none() && self.live.is_none() { self.resize(); }
        // another size starts it again too, in `resize`
        if self.keep.is_some() && (old.fps, old.quality) != (self.set.fps, self.set.quality) { self.start_keep(); }
        if let Some(k) = &mut self.keep { k.ring.set_secs(self.set.replay_secs); }
        self.sync_sound();
        self.sync_sources();
    }

    fn resize(&mut self) {
        let (w, h) = self.set.size.px();
        if (self.canvas.w, self.canvas.h) == (w, h) { return; }
        match self.r.canvas(w, h, false) {
            Ok(c) => { self.canvas = c; self.before = None; self.fade = None; self.drawn = 0; self.stills.clear(); self.stop_videos(); self.touch(); if self.keep.is_some() { self.start_keep(); } }
            Err(e) => self.link.trouble(e),
        }
    }

    fn sync_sound(&mut self) {
        if self.sound.is_none() { self.sound = Some(audio::spawn(audio::Endpoint::Loopback, self.mixer.clone(), 0, audio::Voice::default())); }
        // the microphone only runs while it is on (Windows shows when an app listens)
        let want = !self.set.mic.muted;
        let fits = self.mic.as_ref().is_some_and(|m| m.1 == self.set.mic_device && m.2 == (self.set.gate, self.set.denoise, self.set.level));
        if !want || !fits { self.mic = None; }
        if want && self.mic.is_none() {
            let voice = audio::Voice { denoise: self.set.denoise, gate_db: self.set.gate.then_some(-48.0), gain: self.set.mic_boost, level: self.set.level };
            let s = audio::spawn(audio::Endpoint::Mic(self.set.mic_device.clone()), self.mixer.clone(), 1, voice);
            self.mic = Some((s, self.set.mic_device.clone(), (self.set.gate, self.set.denoise, self.set.level)));
        }
        if let Some(s) = &self.sound { s.dials.set_delay(self.set.sound_delay); }
        if let Some((s, ..)) = &self.mic { s.dials.set_gain(self.set.mic_boost); s.dials.set_delay(self.set.mic_delay); }
        self.sync_apps();
    }

    /// Listen to the chosen programs, as soon as they run and again when they were started anew.
    fn sync_apps(&mut self) {
        let set = &self.set;
        self.apps.retain(|slot, a| set.apps.iter().any(|x| x.slot == *slot && x.exe == a.exe));
        let long_ago = Instant::now().checked_sub(RETRY * 2);
        for x in &set.apps {
            let a = self.apps.entry(x.slot).or_insert_with(|| App { exe: x.exe.clone(), heard: None, tried: long_ago.unwrap_or_else(Instant::now), silent: None });
            if let Some((p, s)) = &a.heard {
                let broken = s.error.lock().unwrap().take();
                if let Some(e) = &broken {
                    // tried again every few seconds, written down once
                    if a.silent != Some(NOT_ALONE) { crate::sys::log(&format!("big window, sound of one program: {e}")); }
                    a.silent = Some(NOT_ALONE);
                }
                if broken.is_some() || !p.alive() { a.heard = None; }
                if broken.is_none() && a.heard.is_none() { a.silent = Some("Not running"); }
            }
            if a.heard.is_none() && a.tried.elapsed() >= RETRY {
                a.tried = Instant::now();
                match Running::find(&a.exe) {
                    Some(p) => {
                        let s = audio::spawn(audio::Endpoint::Process(p.pid), self.mixer.clone(), 3 + x.slot, audio::Voice::default());
                        a.heard = Some((p, s));
                        if a.silent == Some("Not running") { a.silent = None; }
                    }
                    None => a.silent = Some("Not running"),
                }
            } else if a.tried.elapsed() >= RETRY { a.silent = None; }
            if let Some((_, s)) = &a.heard { s.dials.set_delay(set.sound_delay); }
        }
        let silent: HashMap<usize, &'static str> = self.apps.iter().filter_map(|(k, a)| Some((*k, a.silent?))).collect();
        let mut st = self.link.status.lock().unwrap();
        if st.silent != silent { st.silent = silent; drop(st); self.link.tell(); }
    }

    /// Start what the scene needs, let go of what it no longer does.
    fn sync_sources(&mut self) {
        let t = Instant::now();
        let fps = self.capture_fps();
        let mut errors = HashMap::new();
        let (mut pics, mut folders) = (Vec::<Pic>::new(), Vec::new());
        let program: Vec<Source> = self.next.iter().map(|n| &n.0).chain([&self.scene]).flat_map(|s| &s.sources).filter(|s| s.visible).cloned().collect();
        let all = self.wanted();
        self.keys.clear();
        self.slides.clear();
        let mut videos = HashSet::new();
        for (i, s) in all.iter().enumerate() {
            // in studio mode the same source can be there twice, as it is on air and as it is prepared
            if all[..i].iter().any(|x| x.id == s.id && x.kind == s.kind) { continue; }
            errors.remove(&s.id);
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
                    self.keys.push((s.kind.clone(), key));
                }
                Kind::Camera { link, .. } => {
                    let start = || camera::start_exactly(link.clone(), 1280, self.frame_ev);
                    let c = self.cams.entry(link.clone()).or_insert_with(|| Cam { cam: start(), tex: None, seq: 0, used: t, born: t, trouble: None });
                    c.used = t;
                    let e = c.cam.error.lock().unwrap().clone();
                    if let Some(e) = e {
                        // not the last picture for ever
                        if c.tex.take().is_some() { self.change += 1; }
                        c.trouble = Some(e);
                        if c.born.elapsed() >= RETRY { (c.cam, c.seq, c.born) = (start(), 0, t); }
                    }
                    if let Some(e) = &c.trouble { errors.insert(s.id, e.clone()); }
                }
                Kind::Video { path, looped, volume } => {
                    let key = (s.id, path.clone());
                    // as it is on air counts, that one comes first
                    if !videos.insert(key.clone()) { continue; }
                    let air = program.iter().any(|x| x.id == s.id && matches!(&x.kind, Kind::Video { path: p, .. } if p == path));
                    let start = || Player::start(path.clone(), (self.canvas.w, self.canvas.h), self.mixer.clone(), 2, self.frame_ev);
                    let v = self.vids.entry(key).or_insert_with(|| Vid { player: start(), tex: None, seq: 0, air, born: t, trouble: None });
                    let e = v.player.error.lock().unwrap().clone();
                    if let Some(e) = e {
                        if v.tex.take().is_some() { self.change += 1; }
                        v.trouble = Some(e);
                        if v.born.elapsed() >= RETRY {
                            self.saving.extend(std::mem::replace(&mut v.player, start()).stop());
                            (v.seq, v.born) = (0, t);
                        }
                    } else if air && !v.air {
                        // it played while it was prepared: on air it begins at the start
                        v.player.again();
                        v.tex = None;
                    }
                    v.air = air;
                    v.player.set(*looped, if air { volume.clamp(0.0, 1.0).powi(3) } else { 0.0 });
                    if let Some(e) = &v.trouble { errors.insert(s.id, e.clone()); }
                }
                Kind::Slides { folder, secs, shuffle } => {
                    if self.slides.iter().any(|x| x.0 == s.id) { continue; }
                    self.slides.push((s.id, *secs));
                    folders.push(folder.clone());
                    let files = self.folders.get(folder);
                    let x = self.shows.entry(s.id).or_insert_with(|| Slides { show: Show::default(), folder: folder.clone(), shuffle: *shuffle, state: 0 });
                    if let Some(files) = files.filter(|_| (x.state, x.shuffle, &x.folder) != (self.listed, *shuffle, folder)) {
                        let good = files.iter().filter(|p| !matches!(self.pics.get(&((*p).clone(), SLIDE)), Some(Err(_)))).cloned().collect();
                        x.show.files(good, *shuffle);
                        (x.state, x.shuffle, x.folder) = (self.listed, *shuffle, folder.clone());
                    }
                    if files.is_some() && x.show.next().is_none() { errors.insert(s.id, "There are no pictures in this folder.".into()); }
                    pics.extend([x.show.now.as_ref(), x.show.old.as_ref(), x.show.next()].into_iter().flatten().map(|p| (p.clone(), SLIDE)));
                }
                Kind::Image { path } => {
                    let p = (path.clone(), BIG);
                    if let Some(Err(e)) = self.pics.get(&p) { errors.insert(s.id, e.clone()); }
                    pics.push(p);
                }
                Kind::Text { .. } | Kind::Color { .. } => {}
            }
        }
        self.caps.retain(|_, c| c.used.elapsed() < KEEP);
        self.cams.retain(|_, c| c.used.elapsed() < KEEP);
        let ended: Vec<_> = self.vids.keys().filter(|k| !videos.contains(k)).cloned().collect();
        for k in ended { self.stop_video(&k); }
        // pictures of the other scenes stay loaded
        let others = self.set.scenes.iter().flat_map(|s| &s.sources).filter_map(|s| if let Kind::Image { path } = &s.kind { Some((path.clone(), BIG)) } else { None }).filter(|p| self.pics.contains_key(p));
        pics.extend(others);
        let mut once = HashSet::new();
        pics.retain(|p| once.insert(p.clone()));
        // a broken slide is remembered, so it isn't tried again and again
        self.pics.retain(|p, v| once.contains(p) || p.1 == SLIDE && v.is_err());
        self.folders.retain(|f, _| folders.contains(f));
        self.loader.ask(pics, folders);
        self.sync_stills(&all);
        for s in &all { if let Some(Err(e)) = self.still_key(s).and_then(|k| self.stills.get(&k)) { errors.insert(s.id, e.clone()); } }
        self.errors = errors;
        self.publish();
    }

    fn stop_video(&mut self, key: &(u64, PathBuf)) {
        // it ends on its own thread, which is waited for only when everything ends
        if let Some(v) = self.vids.remove(key) { self.saving.retain(|t| !t.is_finished()); self.saving.extend(v.player.stop()); }
    }

    fn stop_videos(&mut self) { for k in self.vids.keys().cloned().collect::<Vec<_>>() { self.stop_video(&k); } }

    /// Pictures and folders that were read, and changes in the slideshows.
    fn pictures(&mut self, now: i64) {
        let done = self.loader.take();
        let news = !done.is_empty();
        for d in done {
            match d {
                Done::Folder(f, files) => { self.pics.retain(|p, v| v.is_ok() || p.1 != SLIDE || !p.0.starts_with(&f)); self.folders.insert(f, files); self.listed += 1; }
                Done::Picture(p, img) => {
                    let made = img.and_then(|i| self.r.upload(&i).map(|v| (v, (i.w, i.h))).ok_or_else(|| "The graphics chip can't show this picture.".into()));
                    if p.1 == SLIDE && made.is_err() { self.listed += 1; }
                    self.pics.insert(p, made);
                }
            }
            self.touch();
        }
        if news { self.sync_sources(); }
        for (id, secs) in self.slides.clone() {
            let Some(x) = self.shows.get_mut(&id) else { continue };
            let pics = &self.pics;
            let moved = x.show.old.is_some();
            let new = x.show.step(now, secs, |p| matches!(pics.get(&(p.to_path_buf(), SLIDE)), Some(Ok(_))));
            if new || moved { self.change += 1; }
            // the next one is loaded in good time, and the window learns the new size
            if new { self.sync_sources(); }
        }
    }

    fn sliding(&self) -> bool { self.slides.iter().any(|s| self.shows.get(&s.0).is_some_and(|x| x.show.old.is_some())) }

    /// The visible sources of every scene that is shown somewhere.
    fn wanted(&self) -> Vec<Source> {
        let edited = self.set.prepare.then(|| self.set.scene());
        self.next.iter().map(|n| &n.0).chain([&self.scene]).chain(edited).flat_map(|s| &s.sources).filter(|s| s.visible).cloned().collect()
    }

    /// What a text is made of.
    fn still_key(&self, s: &Source) -> Option<String> {
        match &s.kind {
            Kind::Text { text, size, color, bold, plate, tick } => Some(format!("{} {color:?} {bold} {plate} {}", (size * self.canvas.h as f32) as u32, tick.text(text, &self.moment))),
            _ => None,
        }
    }

    /// Draw the texts that are missing. True when there was something to do.
    fn sync_stills(&mut self, all: &[Source]) -> bool {
        let mut new = false;
        for s in all {
            let Some(key) = self.still_key(s) else { continue };
            if self.stills.contains_key(&key) { continue; }
            let img = match &s.kind {
                Kind::Text { text, size, color, bold, plate, tick } => super::still::text(&tick.text(text, &self.moment), (size * self.canvas.h as f32) as u32, *color, *bold, *plate).ok_or_else(|| "This text could not be drawn.".into()),
                _ => continue,
            };
            let made = img.and_then(|i| self.r.upload(&i).map(|v| (v, (i.w, i.h))).ok_or_else(|| "The graphics chip can't show this picture.".into()));
            self.stills.insert(key, made);
            new = true;
        }
        if new {
            let keep: HashSet<String> = all.iter().filter_map(|s| self.still_key(s)).collect();
            self.stills.retain(|k, _| keep.contains(k));
            self.touch();
        }
        new
    }

    /// Clocks, countdowns and running times: draw them again when they show something else.
    fn tick(&mut self, now: i64) {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let running = match (&self.live, &self.rec) { (Some(l), _) => now - l.t0, (_, Some(r)) => r.segs.total(now), _ => 0 } / 10_000_000;
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let m = Moment { clock: (t.wHour, t.wMinute, t.wSecond), unix, running };
        if m == std::mem::replace(&mut self.moment, m) { return; }
        let all = self.wanted();
        if all.iter().any(|s| matches!(s.kind, Kind::Text { tick, .. } if tick != Tick::None)) && self.sync_stills(&all) { self.publish(); }
    }

    /// Sizes and problems for the window.
    fn publish(&self) {
        let mut sizes = HashMap::new();
        // the scene that is being worked on last, so its sizes count
        for s in &self.wanted() {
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
                let key = &self.keys.iter().find(|k| k.0 == s.kind)?.1;
                let (_, v, part, px) = self.caps.get(key)?.last.as_ref()?;
                Some((if matches!(key, Key::Monitor(_)) { Fill::Opaque(v.clone()) } else { Fill::Picture(v.clone()) }, *px, *part))
            }
            Kind::Camera { link, .. } => { let t = self.cams.get(link)?.tex.as_ref()?; Some((t.fill(), (t.w, t.h), ALL)) }
            Kind::Video { path, .. } => { let t = self.vids.get(&(s.id, path.clone()))?.tex.as_ref()?; Some((t.fill(), (t.w, t.h), ALL)) }
            Kind::Image { path } => self.pic(path, BIG),
            Kind::Slides { .. } => self.pic(self.shows.get(&s.id)?.show.now.as_ref()?, SLIDE),
            Kind::Text { .. } => { let (v, px) = self.stills.get(&self.still_key(s)?)?.as_ref().ok()?; Some((Fill::Picture(v.clone()), *px, ALL)) }
            Kind::Color { color } => Some((Fill::Color(color.map(|c| c as f32 / 255.0)), (1, 1), ALL)),
        }
    }

    fn pic(&self, path: &std::path::Path, side: u32) -> Option<(Fill, (u32, u32), [f32; 2])> {
        let (v, px) = self.pics.get(&(path.to_path_buf(), side))?.as_ref().ok()?;
        Some((Fill::Picture(v.clone()), *px, [1.0, 1.0]))
    }

    fn layers(&self, scene: &Scene) -> Vec<Layer> {
        let aspect = self.canvas.w as f32 / self.canvas.h as f32;
        let now = self.now();
        let make = |s: &Source, (fill, px, part): (Fill, (u32, u32), [f32; 2])| {
            let mut uv = content_uv(s, px);
            for (i, v) in uv.iter_mut().enumerate() { *v *= part[i % 2]; }
            Layer {
                rect: content_rect(s, Some(px), aspect), uv, fill, opacity: s.opacity.clamp(0.0, 1.0),
                radius: match s.shape { Shape::Full => 0.0, Shape::Rounded => 0.08, Shape::Circle => 0.5 },
                flip: flipped(s), key: s.key, tune: s.adjust.colours(),
                px: ((px.0 as f32 / part[0]) as u32, (px.1 as f32 / part[1]) as u32),
            }
        };
        scene.sources.iter().rev().filter(|s| s.visible).flat_map(|s| {
            let mut new = self.fill(s).map(|f| make(s, f));
            // the slide before, while the new one fades in over it
            let slides = self.shows.get(&s.id).filter(|_| matches!(s.kind, Kind::Slides { .. }));
            let old = slides.and_then(|x| self.pic(x.show.old.as_ref()?, SLIDE)).map(|f| make(s, f));
            let k = slides.map_or(1.0, |x| x.show.fade(now));
            let old = old.zip(new.as_mut()).map(|(mut o, n)| {
                // where the new one doesn't cover it, it has to go by itself
                if o.rect != n.rect || n.opacity < 1.0 { o.opacity *= 1.0 - k; }
                n.opacity *= k;
                o
            });
            [old, new].into_iter().flatten()
        }).collect()
    }

    /// The program now, while a new scene takes over from the old one.
    fn picture(&self, now: i64) -> Vec<Layer> {
        let v = self.layers(&self.scene);
        let (Some(t0), Some(b)) = (self.fade, &self.before) else { return v };
        change(self.set.transition, (now - t0) as f32 / self.fade_time() as f32, v, Layer::whole(Fill::Opaque(b.srv.clone())))
    }

    fn fade_time(&self) -> i64 { self.set.transition_ms.max(1) as i64 * 10_000 }

    /// What the encoders read: texture, part of it, and where that lands in the output.
    fn program(&mut self, now: i64) -> (ID3D11ShaderResourceView, [f32; 4], [f32; 4]) {
        let layers = self.picture(now);
        // one screen or window: straight from the capture, no canvas in between
        if let [Layer { rect: [x, y, w, h], uv, fill: Fill::Opaque(v), radius: 0.0, opacity, flip: (false, false), key: None, tune: None, .. }] = &layers[..]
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
            c.trouble = None;
            c.seq = f.seq;
            if c.tex.as_ref().is_none_or(|t| (t.w, t.h) != (f.w, f.h)) { c.tex = CamTex::new(&self.r, f.w, f.h); sized = true; }
            if let Some(t) = &c.tex { t.upload(&self.r, &f.nv12); }
            new = true;
        }
        for c in self.vids.values_mut() {
            let f = c.player.frame.lock().unwrap();
            if f.seq == c.seq { continue; }
            c.seq = f.seq;
            new = true;
            // over, or about to start again
            if f.w < 2 || f.h < 2 { c.tex = None; continue; }
            c.trouble = None;
            if c.tex.as_ref().is_none_or(|t| (t.w, t.h) != (f.w, f.h)) { c.tex = CamTex::new(&self.r, f.w, f.h); sized = true; }
            if let Some(t) = &mut c.tex { t.hd = f.hd; t.upload(&self.r, &f.nv12); }
        }
        if new || gone { self.touch(); }
        // the window places a new source by its real size
        if sized { self.publish(); }
    }

    fn switch(&mut self, now: i64) {
        let Some((s, since)) = &self.next else { return };
        let ready = s.sources.iter().filter(|x| x.visible).all(|x| self.errors.contains_key(&x.id) || self.fill(x).is_some());
        if !ready && since.elapsed() < PATIENCE { return; }
        if self.set.transition != Transition::Cut {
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
        let prepare = self.set.prepare;
        for (i, on) in [true, prepare].into_iter().enumerate() {
            if !on { if self.preview[i].take().is_some() { self.link.status.lock().unwrap().preview[i] = None; } continue; }
            if self.preview[i].as_ref().is_none_or(|p| (p.w, p.h) != (w, h)) {
                match self.r.canvas(w, h, true) {
                    Ok(c) => { self.link.status.lock().unwrap().preview[i] = Some((c.shared, w, h)); self.preview[i] = Some(c); }
                    Err(_) => return,
                }
            }
            let layers = if prepare && i == 0 { self.layers(self.set.scene()) }
                // already drawn for the encoder: only scale it
                else if self.drawn == self.change { vec![Layer::whole(Fill::Opaque(self.canvas.srv.clone()))] }
                else { self.picture(now) };
            if let Some(p) = &self.preview[i] { self.r.draw(p, layers.into_iter()); }
        }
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

    // ---------- instant replay and pictures ----------

    /// Start (or start again) to keep the last seconds in memory.
    fn start_keep(&mut self) {
        self.keep = None;
        let (w, h) = (self.canvas.w, self.canvas.h);
        let fps = self.set.fps.max(1);
        let enc = self.set.replay(self.defaults());
        let go = || -> Result<Keep, String> {
            let m = self.dev.manager.as_ref().ok_or("The hardware encoder isn't available.")?;
            let comp = gpu::Compositor::new(&self.dev.device, &self.dev.ctx, w, h, true)?;
            let mut v = Err(String::new());
            for e in enc.attempts() {
                v = replay::VideoEncoder::new(m, &e, w, h, fps);
                match &v { Ok(_) => break, Err(x) => crate::sys::log(&format!("replay encoder {:?}: {x}", e.tuned)) }
            }
            Ok(Keep { enc: v?, aac: Some(replay::AacEncoder::new(enc.audio_kbps)?), comp, ring: replay::Ring::new(self.set.replay_secs), t0: self.now(), tick: 0, dur: 10_000_000 / fps as i64, seen: 0, last_slot: None })
        };
        match go() {
            Ok(k) => self.keep = Some(k),
            Err(e) => { crate::sys::log(&format!("big window, replay: {e}")); self.link.trouble("Instant replay can't run: this PC's hardware encoder isn't available."); }
        }
    }

    /// One picture per tick, as for a stream.
    fn keep(&mut self, now: i64) -> Result<(), String> {
        let Some(k) = &mut self.keep else { return Ok(()) };
        let due = (now - k.t0) / k.dur;
        if due > k.tick {
            k.tick = due;
            // nothing of the lock screen, and no still picture of the time before
            if !self.locked {
                if k.seen != self.change || k.last_slot.is_none() {
                    let (view, src, dst) = self.program(now);
                    let k = self.keep.as_mut().unwrap();
                    (k.comp.params.src, k.comp.params.dst) = (src, dst);
                    k.last_slot = Some(k.comp.convert(&view));
                    k.seen = self.change;
                }
                let k = self.keep.as_mut().unwrap();
                if let Some(s) = k.last_slot { k.enc.submit(k.comp.slot_texture(s), k.tick * k.dur, k.dur)?; }
            }
        }
        let Keep { enc, ring, .. } = self.keep.as_mut().unwrap();
        enc.pump(&mut |p| ring.push_video(p))
    }

    /// Forget what was before: the PC was locked or asleep.
    fn forget(&mut self) {
        if let Some(k) = &mut self.keep { k.ring = replay::Ring::new(self.set.replay_secs); k.enc.want_key(); }
    }

    fn save_replay(&mut self) {
        let Some(k) = &self.keep else { return };
        let (v, a) = k.ring.snapshot();
        let Some(vt) = replay::type_blob(&k.enc.out_type).filter(|_| !v.is_empty()) else { self.link.trouble("There is nothing to save yet."); return };
        let at = k.aac.as_ref().and_then(|a| replay::type_blob(&a.out_type));
        let (link, secs) = (self.link.clone(), k.ring.seconds());
        self.background(move || {
            let path = crate::sys::new_file(&crate::sys::videos_dir(), "Cosmos Replay", "mp4");
            match replay::save(&path, &vt, at.as_deref(), &v, &a) {
                Ok(path) => { let bytes = std::fs::metadata(&path).map_or(0, |m| m.len()); link.news(News::Saved { path, secs, bytes, note: None }); }
                Err(e) => { let _ = std::fs::remove_file(&path); link.trouble(format!("The replay could not be saved. {e}")); }
            }
        });
    }

    fn shot(&mut self, now: i64) {
        if self.drawn != self.change {
            let layers = self.picture(now);
            self.r.draw(&self.canvas, layers.into_iter());
            self.drawn = self.change;
        }
        let Some(img) = self.r.read(&self.canvas) else { self.link.trouble("The picture could not be made."); return };
        let link = self.link.clone();
        self.background(move || {
            let path = crate::sys::new_file(&crate::sys::shots_dir(), "Cosmos Record", "png");
            match crate::imaging::save_png(&img, &path) { Ok(()) => link.news(News::Picture(path)), Err(e) => link.trouble(format!("The picture could not be saved. {}", e.message())) }
        });
    }

    fn background(&mut self, f: impl FnOnce() + Send + 'static) {
        self.saving.retain(|t| !t.is_finished());
        self.saving.push(std::thread::spawn(move || { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } f() }));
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

    fn listen(&mut self, now: i64) {
        let until = audio::frames_for(now) - LAG;
        if until - self.mixer.emitted() < 960 { return; }
        let Some(from) = self.mixer.pull(until, &mut self.pcm) else { return };
        for (t, g) in [(0, self.set.sound.gain()), (1, self.set.mic.gain())] {
            if g != 1.0 { for s in self.pcm[t].iter_mut() { *s *= g; } }
        }
        if self.set.push_to_talk {
            // only this one key is looked at. The sound is a little behind, so a word's start isn't lost
            let held = self.set.keys.talk.is_some_and(|k| unsafe { GetAsyncKeyState(k as i32) } < 0);
            self.talk.talk(held, &mut self.pcm[1]);
        }
        // videos and single programs have their own loudness and count as sound of the PC from here on
        for a in &self.set.apps {
            let g = a.fader.gain();
            let t = &mut self.pcm[3 + a.slot];
            let mut top = 0f32;
            for s in t.iter_mut() { *s *= g; top = top.max(s.abs()); }
            self.link.levels.put(3 + a.slot, top);
        }
        let [pc, voice, more @ ..] = &mut self.pcm;
        for t in more.iter() { for (a, b) in pc.iter_mut().zip(t) { *a += b; } }
        if self.set.duck { self.duck.duck(voice, pc); }
        let peak = |b: &[f32], c: usize| b.iter().skip(c).step_by(2).fold(0f32, |m, s| m.max(s.abs()));
        self.link.levels.put(0, peak(&self.pcm[0], 0));
        self.link.levels.put(1, peak(&self.pcm[0], 1));
        self.link.levels.put(2, peak(&self.pcm[1], 0).max(peak(&self.pcm[1], 1)));
        self.both.clear();
        self.both.extend(self.pcm[0].iter().zip(&self.pcm[1]).map(|(a, b)| a + b));
        self.limit.process(&mut self.both);
        // each on its own: when one of them fails, the others go on
        if let Err(e) = self.sound_to_rec(from, until) { self.close_rec(Some(e)); self.phases(); }
        if let Err(e) = self.sound_to_keep(from) { self.keep = None; self.link.trouble(format!("Instant replay stopped. {e}")); self.phases(); }
        if let Err(e) = self.sound_to_live(from) { self.stop_live(false); self.link.trouble(format!("The stream ended. {e}")); }
    }

    fn sound_to_rec(&mut self, from: i64, until: i64) -> Result<(), String> {
        let Some(r) = &mut self.rec else { return Ok(()) };
        for (a, b, at) in r.segs.sound(from, until) {
            let part = ((a - from) as usize * 2)..((b - from) as usize * 2);
            let tracks: &[&Vec<f32>] = if r.two_tracks { &[&self.pcm[0], &self.pcm[1]] } else { &[&self.both] };
            for (i, t) in tracks.iter().enumerate() {
                audio::to_i16(&t[part.clone()], &mut self.pcm16);
                r.sink.audio(i, &self.pcm16, audio::frames_to_100ns(at)).map_err(|e| format!("Sound: {}", e.message()))?;
            }
        }
        Ok(())
    }

    fn sound_to_keep(&mut self, from: i64) -> Result<(), String> {
        let Some(k) = self.keep.as_mut().filter(|_| !self.locked) else { return Ok(()) };
        let t = audio::frames_to_100ns(from) - k.t0;
        audio::to_i16(&self.both, &mut self.pcm16);
        let ring = &mut k.ring;
        if t >= 0 && let Some(a) = &mut k.aac { a.encode(&self.pcm16, t, &mut |p| ring.push_audio(p))?; }
        Ok(())
    }

    fn sound_to_live(&mut self, from: i64) -> Result<(), String> {
        let Some(l) = &mut self.live else { return Ok(()) };
        let t = audio::frames_to_100ns(from) - l.t0;
        if t >= 0 && l.net.phase() == rtmp::Phase::Live {
            audio::to_i16(&self.both, &mut self.pcm16);
            let net = &l.net;
            if let Some(a) = &mut l.aac { a.encode(&self.pcm16, t, &mut |p| net.audio(p.data, p.t / 10_000 + LIVE_START_MS))?; }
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
                        if v != self.view { self.view = v; self.preview_seen = 0; if w == 0 { self.preview = [None, None]; self.link.status.lock().unwrap().preview = [None; 2]; } }
                    }
                    Cmd::Record(true) => self.start_rec(),
                    Cmd::Record(false) => self.stop_rec(),
                    Cmd::Pause(p) => self.pause(Some(p)),
                    Cmd::Locked(l) => { self.locked = l; self.pause(None); self.forget(); }
                    Cmd::Keep(true) => if self.keep.is_none() { self.start_keep(); },
                    Cmd::Keep(false) => self.keep = None,
                    Cmd::Again(id) => for v in self.vids.iter().filter(|v| v.0.0 == id) { v.1.player.again(); },
                    Cmd::SaveReplay => self.save_replay(),
                    Cmd::Shot => { let now = self.now(); self.shot(now); }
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
            self.tick(now);
            self.pictures(now);
            self.switch(now);
            if let Some(t0) = self.fade {
                self.touch();
                if now - t0 >= self.fade_time() { self.fade = None; }
            }
            if let Err(e) = self.record(now) { self.close_rec(Some(e)); }
            if let Err(e) = self.stream(now) { self.stop_live(false); self.link.trouble(format!("The stream ended. {e}")); }
            if let Err(e) = self.keep(now) { self.keep = None; self.link.trouble(format!("Instant replay stopped. {e}")); self.phases(); }
            if self.view.0 != 0 && self.preview_seen != self.change && now - self.preview_at >= self.preview_interval() - 10_000 { self.show(now); }
            self.listen(now);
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
        if let Some(k) = &mut self.keep { k.tick = (to - k.t0) / k.dur; }
        self.forget();
    }

    fn preview_interval(&self) -> i64 { if self.tier != Tier::Light { 10_000_000 / 60 } else { 10_000_000 / 30 } }

    /// Sleep until a source has something new, a command arrives, or the next thing is due.
    fn wait(&self, events: &[HANDLE]) {
        let now = self.now();
        let busy = self.rec.is_some() || self.live.is_some() || self.keep.is_some();
        let mut at = now + if busy { 200_000 } else if self.view.0 != 0 { 400_000 } else { 2_000_000 };
        if let Some(l) = &self.live { at = at.min(l.t0 + (l.tick + 1) * l.dur); }
        if let Some(k) = &self.keep { at = at.min(k.t0 + (k.tick + 1) * k.dur); }
        if let Some((r, t)) = self.rec.as_ref().filter(|r| r.segs.running()).and_then(|r| Some((r, r.segs.at(now)?))) { at = at.min(now + tick_time(r.tick + 1, r.fps) - t); }
        if self.view.0 != 0 && self.preview_seen != self.change { at = at.min(self.preview_at + self.preview_interval()); }
        if self.fade.is_some() || self.next.is_some() || self.sliding() { at = at.min(now + 10_000_000 / self.set.fps.max(1) as i64); }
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
        s.keep = self.keep.as_ref().map(|k| (k.ring.seconds(), k.ring.bytes));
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
        self.sync_apps();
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
        for c in [self.rec.as_mut().map(|r| &mut r.comp), self.live.as_mut().map(|l| &mut l.comp), self.keep.as_mut().map(|k| &mut k.comp)].into_iter().flatten() { ms.append(&mut c.gpu_ms); }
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
        self.keep = None;
        self.stop_videos();
        self.loader.end();
        for t in std::mem::take(&mut self.saving) { let _ = t.join(); }
        // before the window is told: the shared picture is gone in a moment
        self.link.status.lock().unwrap().preview = [None; 2];
        self.phases();
        self.caps.clear();
        self.cams.clear();
        self.sound = None;
        self.mic = None;
        self.apps.clear();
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
    fn transitions_begin_and_end_right() {
        let red = || Layer::whole(Fill::Color([1.0, 0.0, 0.0]));
        let new = || vec![Layer::new([0.5, 0.0, 0.7, 1.0], [0.0, 0.0, 1.0, 1.0], Fill::Color([0.0, 1.0, 0.0]))];
        for (how, _) in Transition::ALL {
            // at first only the old picture is seen, at the end only the new scene
            let v = change(how, 0.0, new(), red());
            let last = v.last().unwrap();
            if !matches!(how, Transition::Cut | Transition::Black) { assert_eq!((last.rect, last.opacity), ([0.0, 0.0, 1.0, 1.0], 1.0), "{how:?}"); }
            if how == Transition::Black { assert!(v.len() == 2 && last.opacity == 0.0 && matches!(v[0].fill, Fill::Color([1.0, ..]))); }
            let v = change(how, 1.0, new(), red());
            assert_eq!(v[0].rect, new()[0].rect);
            for l in &v[1..] { assert!(l.opacity == 0.0 || l.rect[2] <= 0.0 || l.rect[0] + l.rect[2] <= 0.0, "{how:?}"); }
        }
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
        assert_eq!(l.take()[..3], [0.7, 0.0, 0.0]);
        assert_eq!(l.take()[0], 0.0);
    }
}
