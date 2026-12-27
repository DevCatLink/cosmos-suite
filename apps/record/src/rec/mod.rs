//! Recording, split in two processes so a graphics-driver or encoder crash can never take down
//! Cosmos Taskbar (or the Cosmos Record controls):
//!
//! - the **engine** (`GalaxyRecord.exe --engine <pipe>`, this module + `Session`): capture session,
//!   GPU compositor, hardware encoder, MP4 muxer, audio and webcam threads. It is started for one
//!   recording (or while the instant-replay buffer runs) and exits when that ends.
//! - the **client** (`client::Recorder`, in the controls' process): spawns the engine and talks to
//!   it over the per-user pipe (`proto`).
//!
//! The engine loop sleeps until Windows hands over a new frame (only when the screen changed), a
//! webcam frame arrives, or 20 ms pass for audio. It never converts more than the frame-rate cap
//! allows, and while nothing changes it re-sends the last frame once a second, so a still screen
//! costs almost nothing and the file still has the right timing.

pub mod audio;
pub mod camera;
pub mod capture;
pub mod client;
pub mod device;
pub mod file_sink;
pub mod fmp4;
pub mod gpu;
mod denoise;
pub use denoise::cost_ms as denoise_ms;
mod own_size;
mod parts;
pub mod proto;
pub mod replay;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
use windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

pub use camera::list as cameras;
pub use client::Recorder;
use crate::config::Codec;
use crate::imaging::Bgra;
use crate::sys::qpc_100ns;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Target {
    Monitor(isize),
    Window(isize),
    /// A rectangle of a monitor, in that monitor's physical pixels.
    Region { mon: isize, x: i32, y: i32, w: i32, h: i32 },
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Output { File(PathBuf), Replay { secs: u32, dir: PathBuf } }

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MicSpec { pub device: Option<String>, pub gain: f32, pub gate_db: Option<f32>, #[serde(default)] pub denoise: bool }

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CamSpec { pub device: Option<String>, pub size: f32, pub mirror: bool }

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Spec {
    pub target: Target,
    pub output: Output,
    pub preset: String,
    pub fps: u32,
    pub kbps: u32,
    pub codec: Codec,
    pub cursor: bool,
    pub hide_border: bool,
    pub system_audio: bool,
    pub app_audio: bool,
    pub mic: MicSpec,
    pub mic_on: bool,
    pub mic_track: bool,
    pub taps: bool,
    pub cam: CamSpec,
    pub cam_on: bool,
    pub cam_pos: (f32, f32),
}

/// Measurements for perf.jsonl: the engine sends them once a second (and resets them).
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Stats {
    pub frames: u64,
    /// Frames Windows delivered that were never encoded (a newer one replaced them).
    pub skipped: u64,
    pub heartbeats: u64,
    /// Capture time → encoder accepted the frame, ms.
    pub latency_ms: Vec<f32>,
    /// Time WriteSample / submit blocked, ms (the encoder's back-pressure).
    pub write_ms: Vec<f32>,
    pub gpu_ms: Vec<f32>,
    pub encoder: String,
    pub out: (u32, u32),
    pub replay_bytes: usize,
    pub replay_secs: f64,
    pub border_hidden: bool,
    /// The engine process itself (it is a separate process from the controls).
    pub engine_cpu_pct: f64,
    pub engine_working_set_mb: f64,
    pub engine_private_mb: f64,
}

impl Stats {
    /// Add a newer report (counters and samples accumulate until the UI takes them).
    pub fn merge(&mut self, n: Stats) {
        self.frames += n.frames;
        self.skipped += n.skipped;
        self.heartbeats += n.heartbeats;
        self.latency_ms.extend(n.latency_ms);
        self.write_ms.extend(n.write_ms);
        self.gpu_ms.extend(n.gpu_ms);
        self.encoder = n.encoder;
        self.out = n.out;
        self.replay_bytes = n.replay_bytes;
        self.replay_secs = n.replay_secs;
        self.border_hidden = n.border_hidden;
        self.engine_cpu_pct = n.engine_cpu_pct;
        self.engine_working_set_mb = n.engine_working_set_mb;
        self.engine_private_mb = n.engine_private_mb;
    }
}

/// Controls (pipe reader thread) ↔ engine session thread, inside the engine process.
pub struct Shared {
    wake: isize,
    pub go: AtomicBool,
    pub stop: AtomicBool,
    pub user_pause: AtomicBool,
    pub lock_pause: AtomicBool,
    pub fps_cap: AtomicU32,
    pub mic_on: AtomicBool,
    pub cam_on: AtomicBool,
    pub cam_pos: Mutex<(f32, f32)>,
    pub save_replay: AtomicBool,
    /// Recorded time so far (100 ns, pauses excluded).
    pub elapsed: AtomicI64,
    pub stats: Mutex<Stats>,
}

impl Shared {
    fn new(spec: &Spec) -> Shared {
        let wake = unsafe { CreateEventW(None, false, false, None) }.map(|h| h.0 as isize).unwrap_or(0);
        Shared {
            wake, go: AtomicBool::new(false), stop: AtomicBool::new(false), user_pause: AtomicBool::new(false),
            lock_pause: AtomicBool::new(false), fps_cap: AtomicU32::new(spec.fps), mic_on: AtomicBool::new(spec.mic_on),
            cam_on: AtomicBool::new(spec.cam_on), cam_pos: Mutex::new(spec.cam_pos), save_replay: AtomicBool::new(false),
            elapsed: AtomicI64::new(0), stats: Mutex::new(Stats::default()),
        }
    }
    pub fn poke(&self) { unsafe { let _ = SetEvent(HANDLE(self.wake as _)); } }
    fn take_stats(&self) -> Stats {
        let mut s = self.stats.lock().unwrap();
        let out = s.clone();
        s.frames = 0; s.skipped = 0; s.heartbeats = 0;
        s.latency_ms.clear(); s.write_ms.clear(); s.gpu_ms.clear();
        out
    }
}

/// What the session reports (sent over the pipe by the engine, see `proto::FromEngine`).
pub enum Event {
    Armed { notes: Vec<String> },
    Failed(String),
    Finished { path: PathBuf, thumb: Option<Bgra>, secs: f64, bytes: u64, note: Option<String> },
    Cancelled,
    ReplaySaved { result: Result<PathBuf, String>, thumb: Option<Bgra> },
    /// The webcam preview texture (shared handle) for the on-screen bubble.
    Preview(isize),
    /// A new webcam frame is in the preview texture.
    PreviewFrame,
    Notice(String),
    /// Once a second: recorded time, current frame-rate cap and measurements.
    Tick { elapsed: f64, fps: u32, stats: Stats },
    /// (client only) The engine process ended without finishing: crashed or killed.
    Crashed { path: Option<PathBuf>, secs: f64 },
}

/// `GalaxyRecord.exe --engine <pipe name>`: run one recording (or replay buffer) for the controls
/// at the other end of the pipe, then exit. If the controls disappear (pipe closed), the
/// recording is stopped and the file finished, so it is never lost with them.
pub fn engine_main(pipe_name: &str) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = windows::Win32::Media::MediaFoundation::MFStartup(windows::Win32::Media::MediaFoundation::MF_VERSION, windows::Win32::Media::MediaFoundation::MFSTARTUP_FULL);
    }
    crate::sys::high_qos_current_thread();
    let Some(pipe) = crate::pipe::Pipe::client(pipe_name) else { return };
    let pipe = Arc::new(pipe);
    let Some(proto::ToEngine::Arm { spec }) = pipe.read_line().and_then(|l| serde_json::from_str(&l).ok()) else { return };
    let sh = Arc::new(Shared::new(&spec));
    {
        let (pipe, sh) = (pipe.clone(), sh.clone());
        std::thread::spawn(move || {
            while let Some(line) = pipe.read_line() {
                if let Ok(cmd) = serde_json::from_str::<proto::ToEngine>(&line) { proto::apply(&sh, cmd); }
            }
            // the controls are gone: finish the file
            sh.stop.store(true, Ordering::SeqCst);
            sh.poke();
        });
    }
    let send = |e: Event| { let _ = pipe.write_line(&proto::encode(e)); };
    if spec.taps { crate::hooks::start(true, None); }
    match Session::open(&spec, &sh) {
        Err(e) => send(Event::Failed(e)),
        Ok((s, notes)) => {
            send(Event::Armed { notes });
            s.run(&sh, &send);
        }
    }
    crate::hooks::stop();
    unsafe { let _ = CloseHandle(HANDLE(sh.wake as _)); }
}

pub const NO_ENCODER: &str = "No video encoder works on this PC right now. Restarting the PC or updating the graphics driver may help.";

/// The same limit isn't worth a message at every recording: only when it is new.
fn tell_once(tell: Option<String>) -> Option<String> {
    let f = crate::config::dir().join("encoder-note.txt");
    let Some(t) = tell else { let _ = std::fs::remove_file(&f); return None };
    if std::fs::read_to_string(&f).is_ok_and(|x| x == t) { return None; }
    let _ = std::fs::create_dir_all(crate::config::dir());
    let _ = std::fs::write(&f, &t);
    Some(t)
}

/// `GalaxyRecord.exe --encoder-check <file>`: write down which encoders this PC has and which of
/// them work. Records nothing.
pub fn encoder_check(file: &std::path::Path) {
    use std::fmt::Write;
    use windows::Win32::Media::MediaFoundation::*;
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL); }
    let mut r = format!("Cosmos Record {} encoder check\n", env!("CARGO_PKG_VERSION"));
    match device::RecDevice::new() {
        Err(e) => { let _ = writeln!(r, "no graphics device: {e}"); }
        Ok(dev) => {
            if let Ok(d) = unsafe { dev.dxgi.GetAdapter().and_then(|a| a.GetDesc()) } {
                let _ = writeln!(r, "{} (vendor {:04X}, device {:04X}), shared device: {}", String::from_utf16_lossy(&d.Description).trim_end_matches('\0'), d.VendorId, d.DeviceId, dev.manager.is_some());
            }
            for (codec, sub) in [(Codec::H264, MFVideoFormat_H264), (Codec::Hevc, MFVideoFormat_HEVC), (Codec::Av1, MFVideoFormat_AV1)] {
                for (hw, what) in [(true, "hardware"), (false, "software")] {
                    let n = replay::find_mft(MFT_CATEGORY_VIDEO_ENCODER, MFMediaType_Video, MFVideoFormat_NV12, sub, hw).map(|t| file_sink::mft_name(&t).0);
                    let _ = writeln!(r, "{} {what}: {}", codec.name(), n.unwrap_or_else(|| "none".into()));
                }
                for (c, what) in [("fragmented", "in Windows' fragmented MP4"), ("plain", "in Windows' plain MP4"), ("own", "in our own MP4")] {
                    for (w, h, fps) in [(1920, 1080, 60), (1920, 1080, 30), (2880, 1800, 60)] {
                        let t = std::time::Instant::now();
                        let res = file_sink::FileSink::check(&dev, w, h, fps, &file_sink::Encoding::basic(codec, 30_000), c);
                        let _ = writeln!(r, "{} {what} {w}x{h} {fps} fps: {} ({} ms)", codec.name(), match res { Ok(n) => format!("works, {n}"), Err(e) => format!("fails, {e}") }, t.elapsed().as_millis());
                    }
                }
                for (w, h) in [(1920, 1080), (2880, 1800), (3840, 2160)] {
                    let f = file_sink::FileSink::speed(&dev, w, h, 60, &file_sink::Encoding::basic(codec, 30_000), 0.0);
                    let _ = writeln!(r, "{} {w}x{h} as fast as it can: {}", codec.name(), match f { Ok(f) => format!("{f:.0} fps"), Err(e) => format!("fails, {e}") });
                }
            }
        }
    }
    let _ = std::fs::write(file, r);
}

// ---------- geometry ----------

pub fn monitor_rect(mon: isize) -> RECT {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(HMONITOR(mon as _), &mut mi); }
    mi.rcMonitor
}

pub fn window_rect(hwnd: isize) -> RECT {
    let mut r = RECT::default();
    unsafe { let _ = DwmGetWindowAttribute(HWND(hwnd as _), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, std::mem::size_of::<RECT>() as u32); }
    r
}

/// The target's rectangle on the virtual screen (physical pixels).
pub fn target_rect(t: &Target) -> RECT {
    match *t {
        Target::Monitor(m) => monitor_rect(m),
        Target::Window(h) => window_rect(h),
        Target::Region { mon, x, y, w, h } => {
            let r = monitor_rect(mon);
            RECT { left: r.left + x, top: r.top + y, right: r.left + x + w, bottom: r.top + y + h }
        }
    }
}

fn letterbox(cw: u32, ch: u32, ow: u32, oh: u32) -> [f32; 4] {
    let s = (ow as f32 / cw as f32).min(oh as f32 / ch as f32);
    let (dw, dh) = (cw as f32 * s / ow as f32, ch as f32 * s / oh as f32);
    [(1.0 - dw) / 2.0, (1.0 - dh) / 2.0, (1.0 + dw) / 2.0, (1.0 + dh) / 2.0]
}

// ---------- the session ----------

enum Sink {
    File { sink: file_sink::FileSink, path: PathBuf, rgb: Vec<u8> },
    Replay { enc: replay::VideoEncoder, aac: Option<replay::AacEncoder>, ring: replay::Ring, dir: PathBuf },
}

/// How long a tap ripple animates.
const RIPPLE: i64 = 6_000_000;
/// A still screen still gets one frame a second.
const HEARTBEAT: i64 = 10_000_000;
/// Audio is mixed this far behind real time, so late packets still land in place.
const AUDIO_LAG: i64 = 4_800;

/// The path of a replay once it is written, or what went wrong.
type Saving = std::sync::mpsc::Receiver<Result<PathBuf, String>>;

struct Session {
    _dev: device::RecDevice,
    cap: capture::Capture,
    comp: gpu::Compositor,
    sink: Sink,
    encoder: String,
    clock: Arc<audio::Clock>,
    mixer: Option<Arc<audio::Mixer>>,
    sources: Vec<audio::Source>,
    mic: Option<usize>,
    mic_track: usize,
    cam: Option<camera::Camera>,
    cam_seq: u64,
    preview_handle: isize,
    frame_ev: HANDLE,
    last: Option<capture::Frame>,
    /// Capture time (QPC) of a change not yet encoded (a new frame, webcam frame or ripple).
    dirty: Option<i64>,
    last_slot: Option<usize>,
    last_emit: i64,
    last_rel: i64,
    taps: Vec<crate::hooks::Tap>,
    spec: Spec,
    pcm: Vec<Vec<f32>>,
    pcm16: Vec<i16>,
    fps_applied: u32,
    /// A replay being written on its own thread, with the picture for the "saved" card.
    pending_save: Option<(Saving, Option<Bgra>)>,
}

impl Session {
    fn open(spec: &Spec, sh: &Shared) -> Result<(Session, Vec<String>), String> {
        let dev = device::RecDevice::new()?;
        let frame_ev = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| e.message().to_string())?;
        let cap = capture::Capture::new(&dev, &spec.target, frame_ev, spec.cursor, spec.hide_border, spec.fps)?;
        let (sw, shh) = match spec.target {
            Target::Region { w, h, .. } => (w.max(16) as u32, h.max(16) as u32),
            _ => cap.size,
        };
        let basic = file_sink::Encoding::basic(spec.codec, spec.kbps);
        let (ow, oh) = own_size::choose(&dev, sw, shh, spec.fps, &basic);
        let basic = file_sink::Encoding { kbps: own_size::kbps_for(spec.kbps, (ow, oh)), ..basic };
        let mut notes = Vec::new();
        // audio layout: track 0 = sound (or everything), track 1 = microphone when asked
        let replay = matches!(spec.output, Output::Replay { .. });
        let want_sound = spec.system_audio;
        let mic_track = if spec.mic_track && want_sound && !replay { 1 } else { 0 };
        let tracks = if want_sound || spec.mic_on { mic_track + 1 } else { 0 };
        let clock = Arc::new(audio::Clock::new());
        let (sink, encoder) = match &spec.output {
            Output::File(path) => {
                let opened = file_sink::FileSink::open(&dev, path, ow, oh, spec.fps, &basic, tracks, false);
                let (fs, tell, log) = match opened { Ok(o) => o, Err(e) => { crate::sys::log(&format!("no encoder: {e}")); return Err(NO_ENCODER.into()); } };
                crate::sys::log(&format!("{ow}x{oh} {} fps: {}", spec.fps, log.join("; ")));
                if let Some(t) = tell_once(tell) { notes.push(t); }
                let enc = fs.encoder.clone();
                (Sink::File { sink: fs, path: path.clone(), rgb: Vec::new() }, enc)
            }
            Output::Replay { secs, dir } => {
                let m = dev.manager.as_ref().ok_or("The hardware encoder is not available.")?;
                let enc = replay::VideoEncoder::new(m, &basic, ow, oh, spec.fps)?;
                let aac = if tracks > 0 { match replay::AacEncoder::new(160) { Ok(a) => Some(a), Err(e) => { notes.push(e); None } } } else { None };
                let name = enc.name.clone();
                (Sink::Replay { enc, aac, ring: replay::Ring::new(*secs), dir: dir.clone() }, name)
            }
        };
        let gpu_path = match &sink { Sink::File { sink, .. } => sink.gpu, Sink::Replay { .. } => true };
        let comp = gpu::Compositor::new(&dev.device, &dev.ctx, ow, oh, gpu_path)?;
        let mixer = (tracks > 0).then(|| Arc::new(audio::Mixer::new(clock.clone(), tracks)));
        let mut sources = Vec::new();
        if let (Some(mx), true) = (&mixer, want_sound) {
            let ep = match spec.target {
                Target::Window(h) if spec.app_audio => {
                    let mut pid = 0u32;
                    unsafe { GetWindowThreadProcessId(HWND(h as _), Some(&mut pid)); }
                    if pid != 0 { audio::Endpoint::Process(pid) } else { audio::Endpoint::Loopback }
                }
                _ => audio::Endpoint::Loopback,
            };
            sources.push(audio::spawn(ep, mx.clone(), 0, audio::Voice::default()));
        }
        let mut s = Session {
            _dev: dev, cap, comp, sink, encoder, clock, mixer, sources, mic: None, mic_track, cam: None, cam_seq: 0, preview_handle: 0,
            frame_ev, last: None, dirty: None, last_slot: None, last_emit: i64::MIN / 2, last_rel: -1, taps: Vec::new(),
            spec: spec.clone(), pcm: vec![Vec::new(); tracks], pcm16: Vec::new(), fps_applied: spec.fps, pending_save: None,
        };
        s.sync_mic(sh);
        {
            let mut st = sh.stats.lock().unwrap();
            st.encoder = s.encoder.clone();
            st.out = (ow, oh);
            st.border_hidden = s.cap.border_hidden;
        }
        Ok((s, notes))
    }

    /// Start the microphone the first time it is switched on; mute it when switched off.
    fn sync_mic(&mut self, sh: &Shared) {
        let on = sh.mic_on.load(Ordering::Relaxed);
        match self.mic {
            Some(i) => self.sources[i].muted.store(!on, Ordering::Relaxed),
            None if on => {
                if let Some(mx) = &self.mixer {
                    let m = &self.spec.mic;
                    self.sources.push(audio::spawn(audio::Endpoint::Mic(m.device.clone()), mx.clone(), self.mic_track, audio::Voice { denoise: m.denoise, gate_db: m.gate_db, gain: m.gain, ..Default::default() }));
                    self.mic = Some(self.sources.len() - 1);
                }
            }
            None => {}
        }
    }

    fn sync_cam(&mut self, sh: &Shared, wake: HANDLE) {
        let on = sh.cam_on.load(Ordering::Relaxed);
        if on && self.cam.is_none() {
            self.cam = Some(camera::start(self.spec.cam.device.clone(), 640, wake));
        } else if !on && self.cam.is_some() {
            self.cam = None;
            self.comp.params.cam[3] = 0.0;
            self.dirty.get_or_insert(qpc_100ns());
        }
    }

    /// Source rectangle (texture uv), destination (output uv) and the source size in pixels.
    fn geometry(&self, f: &capture::Frame) -> ([f32; 4], [f32; 4], (f32, f32)) {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { f.tex.GetDesc(&mut d); }
        let (tw, th) = (d.Width.max(1) as f32, d.Height.max(1) as f32);
        match self.spec.target {
            Target::Region { x, y, w, h, .. } => {
                let src = [x as f32 / tw, y as f32 / th, (x + w) as f32 / tw, (y + h) as f32 / th];
                (src, [0.0, 0.0, 1.0, 1.0], (w as f32, h as f32))
            }
            _ => {
                let (cw, ch) = (f.content.0.min(d.Width), f.content.1.min(d.Height));
                ([0.0, 0.0, cw as f32 / tw, ch as f32 / th], letterbox(cw, ch, self.comp.out_w, self.comp.out_h), (cw as f32, ch as f32))
            }
        }
    }

    /// Webcam and ripples for this frame (positions in output pixels).
    fn overlays(&mut self, sh: &Shared, src_px: (f32, f32), dst: [f32; 4], now: i64) {
        let (ow, oh) = (self.comp.out_w as f32, self.comp.out_h as f32);
        if self.cam.is_some() && self.comp.has_camera() {
            let (fx, fy) = *sh.cam_pos.lock().unwrap();
            let r = self.spec.cam.size * oh / 2.0;
            self.comp.params.cam = [(fx * ow).clamp(r, ow - r), (fy * oh).clamp(r, oh - r), r, 1.0];
            self.comp.params.cam2[1] = if self.spec.cam.mirror { 1.0 } else { 0.0 };
        } else {
            self.comp.params.cam[3] = 0.0;
        }
        self.comp.params.rip = [[0.0; 4]; gpu::MAX_RIPPLES];
        if !self.spec.taps { return; }
        let r = target_rect(&self.spec.target);
        crate::hooks::taps_since(now - RIPPLE, &mut self.taps);
        for (i, t) in self.taps.iter().rev().take(gpu::MAX_RIPPLES).enumerate() {
            let sx = (t.x - r.left) as f32 / src_px.0;
            let sy = (t.y - r.top) as f32 / src_px.1;
            if !(0.0..=1.0).contains(&sx) || !(0.0..=1.0).contains(&sy) { continue; }
            let x = (dst[0] + sx * (dst[2] - dst[0])) * ow;
            let y = (dst[1] + sy * (dst[3] - dst[1])) * oh;
            let age = ((now - t.t) as f32 / RIPPLE as f32).clamp(0.0, 1.0);
            self.comp.params.rip[i] = [x, y, age, if t.touch { 2.0 } else { 1.0 }];
        }
    }

    /// Encode the current picture at capture time `at` (QPC).
    fn emit(&mut self, sh: &Shared, at: i64) -> Result<(), String> {
        let Some(f) = self.last.as_ref() else { return Ok(()) };
        let now = qpc_100ns();
        let Some(mut rel) = self.clock.rel(at).or_else(|| self.clock.rel(now)) else { return Ok(()) };
        if rel <= self.last_rel { rel = self.last_rel + 10_000; }
        let (src, dst, src_px) = self.geometry(f);
        let tex = f.tex.clone();
        self.comp.params.src = src;
        self.comp.params.dst = dst;
        self.overlays(sh, src_px, dst, now);
        let Some(view) = self.comp.source_view(&tex) else { return Ok(()) };
        let dur = 10_000_000 / sh.fps_cap.load(Ordering::Relaxed).max(1) as i64;
        let t_write = Instant::now();
        let e = |r: windows::core::Error| format!("Encoder: {} (0x{:08X})", r.message(), r.code().0);
        match &mut self.sink {
            Sink::File { sink, rgb, .. } => {
                if sink.gpu {
                    let slot = self.comp.convert(&view);
                    self.last_slot = Some(slot);
                    sink.video_gpu(self.comp.slot_texture(slot), rel, dur).map_err(e)?;
                } else {
                    if !self.comp.convert_rgb(&view, rgb) { return Ok(()); }
                    sink.video_cpu(rgb, rel, dur).map_err(e)?;
                    self.last_slot = Some(0);
                }
            }
            Sink::Replay { enc, ring, .. } => {
                let slot = self.comp.convert(&view);
                self.last_slot = Some(slot);
                enc.submit(self.comp.slot_texture(slot), rel, dur)?;
                enc.pump(&mut |p| ring.push_video(p))?;
            }
        }
        let write_ms = t_write.elapsed().as_secs_f32() * 1000.0;
        // on a beat: a picture that came a little late must not push all the following ones back
        let beat = self.last_emit.saturating_add(dur);
        self.last_emit = if now - beat < dur { beat } else { now };
        self.last_rel = rel;
        let mut st = sh.stats.lock().unwrap();
        st.frames += 1;
        if st.latency_ms.len() < 1000 {
            st.latency_ms.push((qpc_100ns() - at) as f32 / 10_000.0);
            st.write_ms.push(write_ms);
        }
        st.gpu_ms.append(&mut self.comp.gpu_ms);
        Ok(())
    }

    /// Re-send the last frame (still screen, or the end of the recording) at recording time `rel`.
    fn repeat(&mut self, sh: &Shared, rel: i64) -> Result<(), String> {
        let Some(slot) = self.last_slot else { return Ok(()) };
        if rel <= self.last_rel { return Ok(()); }
        let dur = 10_000_000 / sh.fps_cap.load(Ordering::Relaxed).max(1) as i64;
        let e = |r: windows::core::Error| format!("Encoder: {} (0x{:08X})", r.message(), r.code().0);
        match &mut self.sink {
            Sink::File { sink, rgb, .. } => {
                if sink.gpu { sink.video_gpu(self.comp.slot_texture(slot), rel, dur).map_err(e)?; } else { sink.video_cpu(rgb, rel, dur).map_err(e)?; }
            }
            Sink::Replay { enc, ring, .. } => {
                enc.submit(self.comp.slot_texture(slot), rel, dur)?;
                enc.pump(&mut |p| ring.push_video(p))?;
            }
        }
        self.last_emit = qpc_100ns();
        self.last_rel = rel;
        sh.stats.lock().unwrap().heartbeats += 1;
        Ok(())
    }

    /// Mix and hand over audio up to timeline frame `until`.
    fn audio(&mut self, until: i64) -> Result<(), String> {
        let Some(mx) = self.mixer.clone() else { return Ok(()) };
        if until - mx.emitted() < 960 { return Ok(()); }
        let Some(start) = mx.pull(until, &mut self.pcm) else { return Ok(()) };
        let t = audio::frames_to_100ns(start);
        for track in 0..self.pcm.len() {
            audio::to_i16(&self.pcm[track], &mut self.pcm16);
            match &mut self.sink {
                Sink::File { sink, .. } => sink.audio(track, &self.pcm16, t).map_err(|r| format!("Audio: {}", r.message()))?,
                Sink::Replay { aac: Some(a), ring, .. } => a.encode(&self.pcm16, t, &mut |p| ring.push_audio(p))?,
                Sink::Replay { .. } => {}
            }
        }
        Ok(())
    }

    fn pump_replay(&mut self, sh: &Shared, send: &dyn Fn(Event)) -> Result<(), String> {
        let Sink::Replay { enc, ring, dir, aac } = &mut self.sink else { return Ok(()) };
        enc.pump(&mut |p| ring.push_video(p))?;
        {
            let mut st = sh.stats.lock().unwrap();
            st.replay_bytes = ring.bytes;
            st.replay_secs = ring.seconds();
            st.skipped += std::mem::take(&mut enc.dropped);
        }
        if sh.save_replay.swap(false, Ordering::SeqCst) {
            let (v, a) = ring.snapshot();
            let vt = replay::type_blob(&enc.out_type);
            let at = aac.as_ref().and_then(|a| replay::type_blob(&a.out_type));
            let path = crate::sys::new_file(dir, "Cosmos Replay", "mp4");
            let thumb = self.last.as_ref().map(|f| f.tex.clone())
                .and_then(|t| self.comp.source_view(&t)).and_then(|v| self.comp.thumbnail(&v, 320));
            let Some(vt) = vt else { send(Event::ReplaySaved { result: Err("The encoder has not produced a picture yet.".into()), thumb: None }); return Ok(()) };
            // write on another thread: the buffer keeps recording meanwhile
            let (otx, orx) = std::sync::mpsc::channel();
            std::thread::spawn(move || { let _ = otx.send(replay::save(&path, &vt, at.as_deref(), &v, &a)); });
            self.pending_save = Some((orx, thumb));
        }
        Ok(())
    }

    fn run(mut self, sh: &Shared, send: &dyn Fn(Event)) {
        let wake = HANDLE(sh.wake as _);
        let mut error: Option<String> = None;
        let mut started = false;
        let mut last_disk = Instant::now();
        let mut last_tick = Instant::now();
        let mut usage = crate::perf::Usage::new();
        let mut note: Option<String> = None;
        // audio is mixed on these wake-ups; the background replay buffer wakes less often
        let mut before = qpc_100ns();
        let idle_wake = if matches!(self.sink, Sink::Replay { .. }) { 50u32 } else { 20 };
        loop {
            let now = qpc_100ns();
            let interval = 10_000_000 / sh.fps_cap.load(Ordering::Relaxed).max(1) as i64;
            let mut timeout = idle_wake;
            // a frame is waiting for the frame-rate cap: wake exactly when it may go
            // (not while armed or paused: then frames only replace the held one)
            if self.dirty.is_some() && started && !self.clock.paused() {
                timeout = timeout.min(((self.last_emit + interval - now).max(0) / 10_000) as u32);
            }
            unsafe { let _ = WaitForMultipleObjects(&[self.frame_ev, wake], false, timeout); }
            if sh.stop.load(Ordering::SeqCst) { break; }
            if self.cap.closed.load(Ordering::SeqCst) {
                note = Some(if matches!(self.spec.target, Target::Window(_)) { "The window was closed." } else { "The screen was disconnected." }.into());
                break;
            }
            let now = qpc_100ns();
            // the PC was asleep: that time isn't in the recording
            if started && now - before > audio::SLEPT && !self.clock.paused() { self.clock.pause(before); self.clock.resume(now); }
            before = now;
            // frame rate (battery rule may lower it while recording)
            let cap_fps = sh.fps_cap.load(Ordering::Relaxed);
            if cap_fps != self.fps_applied { self.cap.set_fps(cap_fps); self.fps_applied = cap_fps; }
            let mut skipped = 0;
            let (frame, recreated) = self.cap.latest(&mut skipped);
            if recreated { self.comp.reset_sources(); }
            if let Some(f) = frame {
                self.dirty = Some(f.time);
                self.last = Some(f);
            }
            if skipped > 0 { sh.stats.lock().unwrap().skipped += skipped; }
            self.sync_mic(sh);
            self.sync_cam(sh, wake);
            // webcam frame → GPU, and the on-screen bubble preview
            let mut cam_frame = None;
            if let Some(c) = &self.cam {
                let f = c.frame.lock().unwrap();
                if f.seq != self.cam_seq { cam_frame = Some((f.w, f.h, f.nv12.clone(), f.seq)); }
                if let Some(err) = c.error.lock().unwrap().take() { send(Event::Notice(err)); }
            }
            if let Some((w, h, data, seq)) = cam_frame {
                self.cam_seq = seq;
                self.comp.set_camera(w, h, &data);
                if started { self.dirty.get_or_insert(now); }
                if let Some(hd) = self.comp.render_preview() {
                    if hd != self.preview_handle { self.preview_handle = hd; send(Event::Preview(hd)); } else { send(Event::PreviewFrame); }
                }
            }
            for s in &self.sources {
                if let Some(err) = s.error.lock().unwrap().take() { send(Event::Notice(format!("No {}: {err}", s.what))); }
            }
            if !sh.go.load(Ordering::SeqCst) { continue; }
            if !started {
                started = true;
                self.clock.start(now);
                self.dirty.get_or_insert(now);
            }
            // pause (button, or the screen locked)
            let paused = sh.user_pause.load(Ordering::SeqCst) || sh.lock_pause.load(Ordering::SeqCst);
            if paused != self.clock.paused() {
                if paused { self.clock.pause(now); } else { self.clock.resume(now); self.dirty.get_or_insert(now); }
            }
            sh.elapsed.store(self.clock.elapsed(now), Ordering::Relaxed);
            if paused { continue; }
            // video
            let ripples = self.spec.taps && {
                crate::hooks::taps_since(now - RIPPLE, &mut self.taps);
                !self.taps.is_empty()
            };
            if ripples { self.dirty.get_or_insert(now); }
            let r = if let Some(at) = self.dirty.filter(|_| now - self.last_emit >= interval - 10_000) {
                self.dirty = None;
                self.emit(sh, at)
            } else if self.dirty.is_none() && now - self.last_emit >= HEARTBEAT {
                match self.clock.rel(now) { Some(rel) => self.repeat(sh, rel), None => Ok(()) }
            } else { Ok(()) };
            // audio
            let r = r.and_then(|_| match self.clock.rel(now) {
                Some(rel) => self.audio(audio::frames_for(rel) - AUDIO_LAG),
                None => Ok(()),
            });
            let r = r.and_then(|_| self.pump_replay(sh, send));
            if let Err(e) = r { error = Some(e); break; }
            self.poll_save(send);
            if last_tick.elapsed().as_millis() >= 1000 {
                last_tick = Instant::now();
                let mut stats = sh.take_stats();
                (stats.engine_cpu_pct, stats.engine_working_set_mb, stats.engine_private_mb) = usage.sample();
                send(Event::Tick { elapsed: self.clock.elapsed(now) as f64 / 1e7, fps: sh.fps_cap.load(Ordering::Relaxed), stats });
            }
            // disk space (files only), every 10 s
            if let Sink::File { path, .. } = &self.sink
                && last_disk.elapsed().as_secs() >= 10 {
                    last_disk = Instant::now();
                    if crate::sys::free_bytes(path.parent().unwrap_or(path)).is_some_and(|b| b < 300 * 1024 * 1024) {
                        note = Some("The disk is almost full, so the recording was stopped.".into());
                        break;
                    }
                }
        }
        self.finish(sh, started, error.or(note), send);
    }

    fn poll_save(&mut self, send: &dyn Fn(Event)) {
        let done = self.pending_save.as_ref().and_then(|(rx, _)| rx.try_recv().ok());
        if let Some(result) = done {
            let thumb = self.pending_save.take().and_then(|(_, t)| t);
            send(Event::ReplaySaved { result, thumb });
        }
    }

    fn finish(mut self, sh: &Shared, started: bool, note: Option<String>, send: &dyn Fn(Event)) {
        let now = qpc_100ns();
        // stop the audio threads first so nothing arrives after the final mix
        self.sources.clear();
        self.cam = None;
        let thumb = self.last.as_ref().map(|f| f.tex.clone())
            .and_then(|t| self.comp.source_view(&t)).and_then(|v| self.comp.thumbnail(&v, 320));
        let end = self.clock.elapsed(now);
        if started {
            // the last picture lasts until the stop, then the remaining sound
            if self.clock.paused() { self.clock.resume(now); }
            let _ = self.repeat(sh, end);
            let _ = self.audio(audio::frames_for(end));
        }
        // a replay still being written: wait for it so its card still appears
        if let Some((rx, t)) = self.pending_save.take()
            && let Ok(result) = rx.recv_timeout(std::time::Duration::from_secs(60)) { send(Event::ReplaySaved { result, thumb: t }); }
        let frame_ev = self.frame_ev;
        let ev = match self.sink {
            Sink::File { sink, path, .. } => {
                if !started {
                    drop(sink);
                    let _ = std::fs::remove_file(&path);
                    Event::Cancelled
                } else {
                    let r = sink.finish();
                    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let note = match r { Ok(_) => note, Err(e) => Some(format!("The file could not be finished: {}", e.message())) };
                    Event::Finished { path, thumb, secs: end as f64 / 1e7, bytes, note }
                }
            }
            Sink::Replay { .. } => match note { Some(n) => Event::Failed(n), None => Event::Cancelled },
        };
        drop(self.last.take());
        drop(self.cap);
        unsafe { let _ = CloseHandle(frame_ev); }
        send(ev);
    }
}
