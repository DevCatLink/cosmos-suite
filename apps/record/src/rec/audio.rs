//! Sound for a recording: WASAPI loopback (everything you hear), per-app loopback (only the
//! recorded window's process tree) and a microphone, each on its own MMCSS thread, placed on one
//! timeline by their QPC timestamps (the same clock as the video frames) and mixed into one or two
//! tracks of 48 kHz stereo.
//!
//! Loopback delivers nothing while nothing plays, so sources are positioned by timestamp, not by
//! counting samples: a gap simply stays silent, and small jitter is absorbed by writing on from
//! the source's own cursor.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HSTRING, Interface, implement};

pub const RATE: u32 = 48_000;

// A few format constants, defined here instead of pulling in the (large) KernelStreaming and
// Multimedia modules of the windows crate just for them.
const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const KSDATAFORMAT_SUBTYPE_PCM: windows::core::GUID = windows::core::GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: windows::core::GUID = windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
/// Frames of 100 ns → 48 kHz frames.
fn to_frames(t100: i64) -> i64 { (t100 as i128 * RATE as i128 / 10_000_000) as i64 }
pub fn frames_to_100ns(f: i64) -> i64 { (f as i128 * 10_000_000 / RATE as i128) as i64 }

// ---------- recording clock ----------

/// Recording time: QPC minus the start, minus every pause. Shared by video and audio.
pub struct Clock {
    t0: AtomicI64,
    paused_total: AtomicI64,
    /// QPC when the current pause began (0 = running).
    paused_at: AtomicI64,
}

impl Clock {
    pub fn new() -> Self { Clock { t0: AtomicI64::new(i64::MAX), paused_total: AtomicI64::new(0), paused_at: AtomicI64::new(0) } }
    pub fn start(&self, now: i64) { self.t0.store(now, Ordering::SeqCst); }
    pub fn paused(&self) -> bool { self.paused_at.load(Ordering::SeqCst) != 0 }
    pub fn pause(&self, now: i64) { if !self.paused() { self.paused_at.store(now.max(1), Ordering::SeqCst); } }
    pub fn resume(&self, now: i64) {
        let at = self.paused_at.swap(0, Ordering::SeqCst);
        if at != 0 { self.paused_total.fetch_add(now - at, Ordering::SeqCst); }
    }
    /// Recording time (100 ns) of a QPC instant; None before the start or while paused.
    pub fn rel(&self, t: i64) -> Option<i64> {
        let t0 = self.t0.load(Ordering::SeqCst);
        if t0 == i64::MAX || self.paused() { return None; }
        let r = t - t0 - self.paused_total.load(Ordering::SeqCst);
        (r >= 0).then_some(r)
    }
    /// Recording time now, also while paused (frozen at the pause).
    pub fn elapsed(&self, now: i64) -> i64 {
        let t0 = self.t0.load(Ordering::SeqCst);
        if t0 == i64::MAX { return 0; }
        let at = self.paused_at.load(Ordering::SeqCst);
        let end = if at != 0 { at } else { now };
        (end - t0 - self.paused_total.load(Ordering::SeqCst)).max(0)
    }
}

// ---------- mixer ----------

struct SrcBuf {
    track: usize,
    /// Timeline frame of data[0].
    start: i64,
    /// Interleaved stereo.
    data: VecDeque<f32>,
    cursor: Option<i64>,
    /// Its source has ended: the next one takes the place.
    free: bool,
}

struct MixState { srcs: Vec<SrcBuf>, emitted: i64, tracks: usize }

pub struct Mixer { st: Mutex<MixState>, pub clock: Arc<Clock> }

/// Jitter tolerated before a source is re-synced to its timestamps (20 ms).
const RESYNC: i64 = 960;
/// The clock runs on while the PC sleeps. A hole longer than this (100 ns) means that it slept, or
/// stood still for some other reason: recordings leave the hole out.
pub const SLEPT: i64 = 100_000_000;
/// So nothing longer is ever mixed at once or filled with silence (48 kHz frames).
const HOLE: i64 = 10 * RATE as i64;

impl Mixer {
    pub fn new(clock: Arc<Clock>, tracks: usize) -> Self {
        Mixer { st: Mutex::new(MixState { srcs: Vec::new(), emitted: 0, tracks: tracks.max(1) }), clock }
    }

    pub fn add_source(&self, track: usize) -> usize {
        let mut st = self.st.lock().unwrap();
        let track = track.min(st.tracks - 1);
        let new = SrcBuf { track, start: 0, data: VecDeque::new(), cursor: None, free: false };
        if let Some(i) = st.srcs.iter().position(|s| s.free && s.data.is_empty()) { st.srcs[i] = new; return i; }
        st.srcs.push(new);
        st.srcs.len() - 1
    }

    /// `src` has ended and pushes nothing any more. What it left is still played.
    pub fn remove_source(&self, src: usize) { self.st.lock().unwrap().srcs[src].free = true; }

    /// Drop what `src` has pushed ahead.
    pub fn silence(&self, src: usize) { let s = &mut self.st.lock().unwrap().srcs[src]; s.data.clear(); s.cursor = None; }

    /// The next packet lands exactly at its own time.
    fn resync(&self, src: usize) { self.st.lock().unwrap().srcs[src].cursor = None; }

    /// Place `frames` (interleaved stereo) captured at QPC `qpc`.
    pub fn push(&self, src: usize, qpc: i64, frames: &[f32]) {
        let Some(rel) = self.clock.rel(qpc) else { return };
        let pos = to_frames(rel);
        let n = (frames.len() / 2) as i64;
        let mut st = self.st.lock().unwrap();
        let emitted = st.emitted;
        let s = &mut st.srcs[src];
        let mut at = match s.cursor { Some(c) if (pos - c).abs() <= RESYNC => c, _ => pos };
        s.cursor = Some(at + n);
        let mut skip = 0usize;
        if at < emitted { skip = ((emitted - at).min(n)) as usize; at = emitted; }
        if skip as i64 >= n { return; }
        if at - s.start > 2 * HOLE { s.data.clear(); }
        if s.data.is_empty() { s.start = at; }
        let end = s.start + (s.data.len() / 2) as i64;
        if at > end {
            s.data.extend(std::iter::repeat_n(0.0, ((at - end) * 2) as usize));
        } else if at < end {
            // resynced backwards: newest data wins
            s.data.truncate(((at - s.start).max(0) * 2) as usize);
            if s.data.is_empty() { s.start = at; }
        }
        s.data.extend(&frames[skip * 2..]);
    }

    /// Mix everything up to timeline frame `until` into `out` (one interleaved buffer per track).
    /// Returns the timeline frame of out[..][0], or None when nothing is due. After a long hole only
    /// the last part comes.
    pub fn pull(&self, until: i64, out: &mut [Vec<f32>]) -> Option<i64> {
        let mut st = self.st.lock().unwrap();
        let from = st.emitted.max(until - HOLE);
        if until <= st.emitted { return None; }
        let n = (until - from) as usize;
        for o in out.iter_mut() { o.clear(); o.resize(n * 2, 0.0); }
        for s in st.srcs.iter_mut() {
            let Some(o) = out.get_mut(s.track) else { continue };
            let off = s.start - from; // where data[0] lands in out
            let avail = (s.data.len() / 2) as i64;
            let a = off.max(0);
            let b = (off + avail).min(n as i64);
            for i in a..b {
                let j = ((i - off) * 2) as usize;
                o[i as usize * 2] += s.data[j];
                o[i as usize * 2 + 1] += s.data[j + 1];
            }
            // drop what was consumed
            let consumed = (until - s.start).clamp(0, avail);
            s.data.drain(..(consumed * 2) as usize);
            s.start += consumed;
            if s.data.is_empty() { s.start = s.start.max(until); }
        }
        st.emitted = until;
        Some(from)
    }

    pub fn emitted(&self) -> i64 { self.st.lock().unwrap().emitted }
}

pub fn to_i16(src: &[f32], dst: &mut Vec<i16>) {
    dst.clear();
    dst.extend(src.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
}

pub fn frames_for(t100: i64) -> i64 { to_frames(t100) }

// ---------- noise gate ----------

/// A soft noise gate for the microphone: opens fast when you speak, holds, then fades out, so
/// keyboard hiss and the room stay out of the video between sentences.
pub struct Gate { thresh: f32, env: f32, gain: f32, hold: u32 }

impl Gate {
    pub fn new(db: f32) -> Self { Gate { thresh: 10f32.powf(db / 20.0), env: 0.0, gain: 0.0, hold: 0 } }
    pub fn process(&mut self, st: &mut [f32]) {
        const ATTACK: f32 = 1.0 - 1.0 / (0.001 * RATE as f32); // 1 ms
        const RELEASE: f32 = 1.0 - 1.0 / (0.120 * RATE as f32); // 120 ms
        const OPEN: f32 = 1.0 / (0.004 * RATE as f32); // gain ramp up in 4 ms
        const CLOSE: f32 = 1.0 / (0.080 * RATE as f32); // and down in 80 ms
        const HOLD: u32 = RATE / 5; // 200 ms
        for f in st.chunks_exact_mut(2) {
            let x = f[0].abs().max(f[1].abs());
            self.env = if x > self.env { x + (self.env - x) * ATTACK.min(0.5) } else { x + (self.env - x) * RELEASE };
            if self.env > self.thresh { self.hold = HOLD; } else if self.hold > 0 { self.hold -= 1; }
            let target = if self.hold > 0 { 1.0 } else { 0.0 };
            self.gain = if target > self.gain { (self.gain + OPEN).min(1.0) } else { (self.gain - CLOSE).max(0.0) };
            f[0] *= self.gain;
            f[1] *= self.gain;
        }
    }
}

// ---------- loudness ----------

/// Never louder than `top`: a peak is turned down at once, then the loudness comes back slowly.
/// Without it, two loud sounds together crackle.
pub struct Limiter { top: f32, gain: f32 }

impl Limiter {
    pub fn new(top: f32) -> Self { Limiter { top, gain: 1.0 } }
    pub fn process(&mut self, st: &mut [f32]) {
        const BACK: f32 = 1.0 / (0.1 * RATE as f32); // 100 ms
        for f in st.chunks_exact_mut(2) {
            let x = f[0].abs().max(f[1].abs());
            self.gain += (1.0 - self.gain) * BACK;
            if x * self.gain > self.top { self.gain = self.top / x; }
            f[0] *= self.gain;
            f[1] *= self.gain;
        }
    }
}

/// Brings quiet and loud words closer together (a compressor): above -24 dB three times louder
/// becomes less than one and a half times, then everything is lifted by 10 dB.
pub struct Leveler { env: f32, limit: Limiter }

impl Leveler {
    pub fn new() -> Self { Leveler { env: 0.0, limit: Limiter::new(0.89) } }
    pub fn process(&mut self, st: &mut [f32]) {
        const ATTACK: f32 = 1.0 / (0.005 * RATE as f32);
        const RELEASE: f32 = 1.0 / (0.150 * RATE as f32);
        const FROM: f32 = 0.0631; // -24 dB
        const LIFT: f32 = 3.162; // 10 dB
        for f in st.chunks_exact_mut(2) {
            let x = f[0].abs().max(f[1].abs());
            self.env += (x - self.env) * if x > self.env { ATTACK } else { RELEASE };
            let g = LIFT * if self.env > FROM { (self.env / FROM).powf(1.0 / 3.0 - 1.0) } else { 1.0 };
            f[0] *= g;
            f[1] *= g;
        }
        self.limit.process(st);
    }
}
impl Default for Leveler { fn default() -> Self { Leveler::new() } }

/// A gain that moves smoothly between two values, so nothing clicks.
pub struct Ramp { gain: f32, hold: u32 }

impl Ramp {
    pub fn new(gain: f32) -> Self { Ramp { gain, hold: 0 } }
    /// Push to talk: silent unless `on`, and a little longer after it.
    pub fn talk(&mut self, on: bool, st: &mut [f32]) {
        const STEP: f32 = 1.0 / (0.005 * RATE as f32);
        for f in st.chunks_exact_mut(2) {
            if on { self.hold = RATE / 5; } else { self.hold = self.hold.saturating_sub(1); }
            self.gain = if self.hold > 0 { (self.gain + STEP).min(1.0) } else { (self.gain - STEP).max(0.0) };
            f[0] *= self.gain;
            f[1] *= self.gain;
        }
    }
    /// `st` gets 12 dB quieter while there is a voice.
    pub fn duck(&mut self, voice: &[f32], st: &mut [f32]) {
        const LOW: f32 = 0.25;
        const DOWN: f32 = (1.0 - LOW) / (0.04 * RATE as f32);
        const UP: f32 = (1.0 - LOW) / (0.6 * RATE as f32);
        for (v, f) in voice.chunks_exact(2).zip(st.chunks_exact_mut(2)) {
            if v[0].abs().max(v[1].abs()) > 0.02 { self.hold = RATE * 2 / 5; } else { self.hold = self.hold.saturating_sub(1); }
            self.gain = if self.hold > 0 { (self.gain - DOWN).max(LOW) } else { (self.gain + UP).min(1.0) };
            f[0] *= self.gain;
            f[1] *= self.gain;
        }
    }
}

// ---------- capture sources ----------

#[derive(Clone, Debug)]
pub enum Endpoint {
    /// Everything played on the default output device.
    Loopback,
    /// Only this process (and its children): the recorded window's app.
    Process(u32),
    /// A microphone (endpoint id; None = default).
    Mic(Option<String>),
}

/// What is done to a microphone. Other sound stays as it is.
#[derive(Clone, Copy)]
pub struct Voice { pub denoise: bool, pub gate_db: Option<f32>, pub gain: f32, pub level: bool }
impl Default for Voice { fn default() -> Self { Voice { denoise: false, gate_db: None, gain: 1.0, level: false } } }

/// What can be changed while a source runs.
pub struct Dials { gain: AtomicU32, delay: AtomicI64 }
impl Dials {
    pub fn set_gain(&self, g: f32) { self.gain.store(g.to_bits(), Ordering::Relaxed); }
    /// Later by this much (ms), so it fits a picture that comes late.
    pub fn set_delay(&self, ms: u32) { self.delay.store(ms as i64 * 10_000, Ordering::Relaxed); }
    fn gain(&self) -> f32 { f32::from_bits(self.gain.load(Ordering::Relaxed)) }
}

/// A running capture thread.
pub struct Source {
    stop: Arc<AtomicBool>,
    pub muted: Arc<AtomicBool>,
    pub dials: Arc<Dials>,
    thread: Option<JoinHandle<()>>,
    pub what: String,
    pub error: Arc<Mutex<Option<String>>>,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

pub fn spawn(ep: Endpoint, mixer: Arc<Mixer>, track: usize, voice: Voice) -> Source {
    let stop = Arc::new(AtomicBool::new(false));
    let muted = Arc::new(AtomicBool::new(false));
    let error = Arc::new(Mutex::new(None));
    let src = mixer.add_source(track);
    let what = match &ep { Endpoint::Loopback => "system audio", Endpoint::Process(_) => "app audio", Endpoint::Mic(_) => "microphone" }.to_string();
    let dials = Arc::new(Dials { gain: AtomicU32::new(voice.gain.to_bits()), delay: AtomicI64::new(0) });
    let (s2, m2, e2, d2) = (stop.clone(), muted.clone(), error.clone(), dials.clone());
    let thread = std::thread::Builder::new().name(format!("audio-{what}")).spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        crate::sys::mmcss_audio();
        crate::sys::high_qos_current_thread();
        let report = |err: String| *e2.lock().unwrap() = Some(err);
        if let Err(err) = run(&ep, &mixer, src, (voice, &d2), &s2, &m2, &report) { report(err); }
        mixer.remove_source(src);
    }).ok();
    Source { stop, muted, dials, thread, what, error }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(isize);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _op: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        unsafe { let _ = SetEvent(HANDLE(self.0 as _)); }
        Ok(())
    }
}

/// An audio client that hears only `pid` and its child processes (Windows 10 2004+).
fn process_client(pid: u32) -> Result<IAudioClient, String> {
    let e = |r: windows::core::Error| format!("app audio: {} (0x{:08X})", r.message(), r.code().0);
    unsafe {
        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE },
            },
        };
        // A VT_BLOB pointing at our stack struct. ManuallyDrop: PropVariantClear must not free it.
        let mut pv = std::mem::ManuallyDrop::new(PROPVARIANT::default());
        {
            let inner = &mut *pv.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = windows::Win32::System::Com::BLOB {
                cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                pBlobData: &params as *const _ as *mut u8,
            };
        }
        let ev = CreateEventW(None, false, false, None).map_err(e)?;
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(ev.0 as isize).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*pv as *const PROPVARIANT), &handler);
        let op = match op { Ok(o) => o, Err(err) => { let _ = CloseHandle(ev); return Err(e(err)); } };
        let waited = WaitForSingleObject(ev, 5000);
        let _ = CloseHandle(ev);
        if waited != WAIT_OBJECT_0 { return Err("app audio: Windows did not answer".into()); }
        let mut hr = windows::core::HRESULT(0);
        let mut unk = None;
        op.GetActivateResult(&mut hr, &mut unk).map_err(e)?;
        hr.ok().map_err(e)?;
        unk.ok_or_else(|| "app audio: no client".to_string())?.cast().map_err(e)
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// The source's sample format when Windows could not convert to ours.
#[derive(Clone, Copy)]
struct Fmt { float: bool, bits: u16, ch: u16, rate: u32 }

fn parse_fmt(w: *const WAVEFORMATEX) -> Option<Fmt> {
    unsafe {
        let f = std::ptr::read_unaligned(w);
        let mut float = f.wFormatTag == WAVE_FORMAT_IEEE_FLOAT;
        if f.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
            let x = std::ptr::read_unaligned(w as *const WAVEFORMATEXTENSIBLE);
            let sub = x.SubFormat;
            float = sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            if !float && sub != KSDATAFORMAT_SUBTYPE_PCM { return None; }
        } else if !float && f.wFormatTag != WAVE_FORMAT_PCM { return None; }
        if !(float && f.wBitsPerSample == 32) && !(!float && (f.wBitsPerSample == 16 || f.wBitsPerSample == 32)) { return None; }
        Some(Fmt { float, bits: f.wBitsPerSample, ch: f.nChannels.max(1), rate: f.nSamplesPerSec })
    }
}

/// Linear-interpolating resampler with state across packets (only used when Windows did not
/// convert the device rate for us).
pub struct Resampler { ratio: f64, pos: f64, last: [f32; 2] }

impl Resampler {
    /// From `rate` to ours.
    pub fn new(rate: u32) -> Self { Resampler { ratio: rate as f64 / RATE as f64, pos: 0.0, last: [0.0; 2] } }
    /// The rate it converts from.
    pub fn from(&self) -> i64 { (self.ratio * RATE as f64).round() as i64 }
    pub fn run(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let n = input.len() / 2;
        if n == 0 { return; }
        let get = |i: isize, c: usize, last: &[f32; 2]| if i < 0 { last[c] } else { input[i as usize * 2 + c] };
        while self.pos < n as f64 {
            let i = self.pos.floor() as isize - 1; // pos is relative to `last` at -1
            let t = (self.pos - self.pos.floor()) as f32;
            for c in 0..2 { out.push(get(i, c, &self.last) * (1.0 - t) + get(i + 1, c, &self.last) * t); }
            self.pos += self.ratio;
        }
        self.pos -= n as f64;
        self.last = [input[(n - 1) * 2], input[(n - 1) * 2 + 1]];
    }
}

/// Endpoint id of a device.
fn device_id(d: &IMMDevice) -> Option<String> {
    unsafe {
        let p = d.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// Why a capture ended without an error.
#[derive(PartialEq)]
enum End { Stopped, DeviceChanged }

/// Capture until the recording ends. When the sound device goes away or Windows switches to another
/// default device (headphones plugged in, a USB microphone pulled out), carry on with the new one:
/// the gap stays silent, because sources are placed by timestamp. `report` gets the reason once: at
/// once if no device worked yet, else if there is still none after a few seconds. It keeps trying,
/// a device may be plugged in later.
fn run(ep: &Endpoint, mixer: &Mixer, src: usize, voice: (Voice, &Dials), stop: &AtomicBool, muted: &AtomicBool, report: &dyn Fn(String)) -> Result<(), String> {
    const TRIES: u32 = 5;
    let mut failed = 0;
    let mut opened = false;
    loop {
        match capture(ep, mixer, src, voice, stop, muted, &mut opened) {
            Ok(End::Stopped) => return Ok(()),
            Ok(End::DeviceChanged) => failed = 0,
            // an app can't be plugged in later
            Err(e) if !opened && matches!(ep, Endpoint::Process(_)) => return Err(e),
            Err(e) => { failed += 1; if failed == if opened { TRIES } else { 1 } { report(e); } }
        }
        // the new device may need a moment
        for _ in 0..if failed == 0 { 1 } else { 10 } {
            if stop.load(Ordering::Relaxed) { return Ok(()); }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// An event that is closed on every way out.
struct Event(HANDLE);
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

fn capture(ep: &Endpoint, mixer: &Mixer, src: usize, voice: (Voice, &Dials), stop: &AtomicBool, muted: &AtomicBool, opened: &mut bool) -> Result<End, String> {
    let e = |r: windows::core::Error| format!("{} (0x{:08X})", r.message(), r.code().0);
    unsafe {
        // `follow`: we use Windows' default device (its flow and id) and move along when it changes
        let (client, loopback, follow) = match ep {
            Endpoint::Process(pid) => (process_client(*pid)?, true, None),
            Endpoint::Loopback => {
                let en = enumerator().map_err(e)?;
                let d = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(e)?;
                (d.Activate::<IAudioClient>(CLSCTX_ALL, None).map_err(e)?, true, device_id(&d).map(|id| (en, eRender, id)))
            }
            Endpoint::Mic(id) => {
                let en = enumerator().map_err(e)?;
                // the chosen microphone; Windows' default one if it is not plugged in (an unplugged
                // device can still be looked up, only opening it fails)
                let chosen = id.as_ref().and_then(|id| en.GetDevice(&HSTRING::from(id.as_str())).ok())
                    .and_then(|d| d.Activate::<IAudioClient>(CLSCTX_ALL, None).ok());
                match chosen {
                    Some(c) => (c, false, None),
                    None => {
                        let d = en.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(e)?;
                        (d.Activate::<IAudioClient>(CLSCTX_ALL, None).map_err(e)?, false, device_id(&d).map(|id| (en, eCapture, id)))
                    }
                }
            }
        };
        // Ask for 48 kHz float stereo and let the audio engine convert (rate, channels, format).
        let want = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 8,
            nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0,
        };
        let base = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        let conv = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let mut fmt = Fmt { float: true, bits: 32, ch: 2, rate: RATE };
        if client.Initialize(AUDCLNT_SHAREMODE_SHARED, base | conv, 2_000_000, 0, &want, None).is_err() {
            let mix = client.GetMixFormat().map_err(e)?;
            let parsed = parse_fmt(mix);
            let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, base, 2_000_000, 0, mix, None);
            CoTaskMemFree(Some(mix as _));
            r.map_err(e)?;
            fmt = parsed.ok_or_else(|| "unsupported audio format".to_string())?;
        }
        let ev = Event(CreateEventW(None, false, false, None).map_err(e)?);
        client.SetEventHandle(ev.0).map_err(e)?;
        let cap: IAudioCaptureClient = client.GetService().map_err(e)?;
        client.Start().map_err(e)?;
        *opened = true;
        let mut end = End::Stopped;
        let mut checked = std::time::Instant::now();
        let (voice, dials) = voice;
        let mut delay = dials.delay.load(Ordering::Relaxed);
        let mut level = (voice.level && !loopback).then(Leveler::new);
        let mut gate = voice.gate_db.map(Gate::new);
        let mut denoise = (voice.denoise && !loopback).then(super::denoise::Denoise::new);
        let mut clean: Vec<f32> = Vec::new();
        let mut resampler = (fmt.rate != RATE).then(|| Resampler::new(fmt.rate));
        let mut stereo: Vec<f32> = Vec::new();
        let mut out: Vec<f32> = Vec::new();
        'capture: while !stop.load(Ordering::Relaxed) {
            // 10 ms timeout: loopback may not signal while nothing plays
            let _ = WaitForSingleObject(ev.0, 10);
            if let Some((en, flow, id)) = follow.as_ref().filter(|_| checked.elapsed().as_millis() >= 1000) {
                checked = std::time::Instant::now();
                let now = en.GetDefaultAudioEndpoint(*flow, eConsole).ok().and_then(|d| device_id(&d));
                if now.is_some_and(|n| n != *id) { end = End::DeviceChanged; break; }
            }
            loop {
                // an error here means the device is gone (unplugged, or its format was changed)
                let Ok(n) = cap.GetNextPacketSize() else { end = End::DeviceChanged; break 'capture };
                if n == 0 { break; }
                let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                if cap.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc)).is_err() { break; }
                let now = crate::sys::qpc_100ns();
                let at = if qpc == 0 || flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                    now - (frames as i64 * 10_000_000 / fmt.rate.max(1) as i64)
                } else { qpc as i64 };
                stereo.clear();
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() || muted.load(Ordering::Relaxed);
                if silent {
                    stereo.resize(frames as usize * 2, 0.0);
                } else {
                    let ch = fmt.ch as usize;
                    let count = frames as usize * ch;
                    let sample = |i: usize| -> f32 {
                        if fmt.float { *(data as *const f32).add(i) }
                        else if fmt.bits == 16 { *(data as *const i16).add(i) as f32 / 32768.0 }
                        else { *(data as *const i32).add(i) as f32 / 2_147_483_648.0 }
                    };
                    stereo.reserve(frames as usize * 2);
                    let mut i = 0;
                    while i < count {
                        let l = sample(i);
                        let r = if ch > 1 { sample(i + 1) } else { l };
                        stereo.push(l);
                        stereo.push(r);
                        i += ch;
                    }
                }
                let _ = cap.ReleaseBuffer(frames);
                let samples: &mut Vec<f32> = match resampler.as_mut() {
                    Some(rs) => { out.clear(); rs.run(&stereo, &mut out); &mut out }
                    None => &mut stereo,
                };
                let (samples, at) = match denoise.as_mut() {
                    Some(d) => { let t = d.run(samples, at, &mut clean); (&mut clean, t) }
                    None => (samples, at),
                };
                if samples.is_empty() { continue; }
                if !loopback {
                    let gain = dials.gain();
                    if (gain - 1.0).abs() > 0.01 { for s in samples.iter_mut() { *s *= gain; } }
                    if let Some(gate) = gate.as_mut() { gate.process(samples); }
                    if let Some(l) = level.as_mut() { l.process(samples); }
                }
                let d = dials.delay.load(Ordering::Relaxed);
                if d != delay { delay = d; mixer.resync(src); }
                mixer.push(src, at + d, samples);
            }
        }
        let _ = client.Stop();
        Ok(end)
    }
}

/// Active microphones: (endpoint id, friendly name). Listed through Media Foundation's audio
/// capture enumeration, whose endpoint ids are the same ones WASAPI opens.
pub fn microphones() -> Vec<(String, String)> {
    use windows::Win32::Media::MediaFoundation::*;
    let mut out = Vec::new();
    unsafe {
        let mut a = None;
        if MFCreateAttributes(&mut a, 1).is_err() { return out; }
        let Some(a): Option<IMFAttributes> = a else { return out };
        if a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_GUID).is_err() { return out; }
        let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        if MFEnumDeviceSources(&a, &mut arr, &mut n).is_err() || arr.is_null() { return out; }
        let get = |d: &IMFActivate, key: &windows::core::GUID| -> Option<String> {
            let mut p = windows::core::PWSTR::null();
            let mut len = 0u32;
            d.GetAllocatedString(key, &mut p, &mut len).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        };
        for i in 0..n as usize {
            if let Some(d) = std::ptr::read(arr.add(i))
                && let Some(id) = get(&d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_ENDPOINT_ID) {
                    out.push((id, get(&d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_else(|| "Microphone".into())));
                }
        }
        CoTaskMemFree(Some(arr as _));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000; // in 100 ns
    fn tone(v: f32, ms: usize) -> Vec<f32> { vec![v; ms * 48 * 2] }

    /// The sound device changes mid-recording: the new one's packets land at their own time, the gap
    /// is silent, and nothing shifts against the video.
    #[test]
    fn device_change_leaves_a_silent_gap() {
        let clock = Arc::new(Clock::new());
        let t0 = 1_000 * MS;
        clock.start(t0);
        let m = Mixer::new(clock, 1);
        let s = m.add_source(0);
        for i in 0..10 { m.push(s, t0 + i * 10 * MS, &tone(0.5, 10)); }
        for i in 40..50 { m.push(s, t0 + i * 10 * MS, &tone(0.25, 10)); }
        let mut out = vec![Vec::new()];
        assert_eq!(m.pull(500 * 48, &mut out), Some(0));
        let at = |ms: usize| out[0][ms * 48 * 2];
        assert_eq!((at(50), at(99), at(101), at(399), at(401), at(499)), (0.5, 0.5, 0.0, 0.0, 0.25, 0.25));
    }

    /// Eight hours asleep: neither the sound that arrives first nor the next mix fills them.
    #[test]
    fn a_night_asleep_is_not_mixed() {
        let clock = Arc::new(Clock::new());
        clock.start(0);
        let m = Mixer::new(clock.clone(), 1);
        let s = m.add_source(0);
        m.push(s, 0, &tone(0.5, 10));
        let night = 8 * 3600 * 1000 * MS;
        m.push(s, night, &tone(0.25, 10));
        assert!(m.st.lock().unwrap().srcs[s].data.len() <= 10 * 48 * 2);
        let mut out = vec![Vec::new()];
        let from = m.pull(to_frames(night) + 480, &mut out).unwrap();
        assert!(out[0].len() as i64 <= HOLE * 2);
        assert_eq!(out[0][((to_frames(night) - from) * 2) as usize], 0.25);
        // the recording leaves the night out: what comes next lands behind what was there before
        clock.pause(20 * MS);
        clock.resume(night + 20 * MS);
        assert_eq!(clock.rel(night + 30 * MS), Some(30 * MS));
    }

    fn db(v: f32) -> f32 { 20.0 * v.abs().max(1e-6).log10() }
    fn wave(peak: f32, ms: usize) -> Vec<f32> { (0..ms * 48).flat_map(|i| { let v = peak * (i as f32 * 0.05).sin(); [v, v] }).collect() }
    fn top(b: &[f32]) -> f32 { b[b.len() / 2..].iter().fold(0f32, |m, v| m.max(v.abs())) }

    #[test]
    fn loudness() {
        // too loud: held at the limit; quiet again: as it was
        let mut l = Limiter::new(0.95);
        let mut b = wave(1.9, 200);
        l.process(&mut b);
        assert!(b.iter().all(|v| v.abs() <= 0.9501) && top(&b) > 0.9);
        let mut b = wave(0.5, 1500);
        l.process(&mut b);
        assert!((top(&b) - 0.5).abs() < 0.01);
        // 30 dB between two voices become less than 20, the quiet one gets 10 dB louder
        let run = |peak: f32| { let mut b = wave(peak, 800); Leveler::new().process(&mut b); db(top(&b)) };
        let (quiet, loud) = (run(0.0158), run(0.5));
        assert!((quiet + 26.0).abs() < 0.5 && loud < -5.0 && loud > -12.0, "{quiet} {loud}");
    }

    #[test]
    fn talk_and_duck() {
        let mut r = Ramp::new(0.0);
        let mut b = tone(0.5, 100);
        r.talk(false, &mut b);
        assert!(b.iter().all(|v| *v == 0.0));
        let mut b = tone(0.5, 100);
        r.talk(true, &mut b);
        assert_eq!(b[100 * 48 * 2 - 1], 0.5);
        // a word's end isn't cut off
        let mut b = tone(0.5, 400);
        r.talk(false, &mut b);
        assert_eq!((b[100 * 48 * 2], b[300 * 48 * 2]), (0.5, 0.0));
        let mut r = Ramp::new(1.0);
        let mut b = tone(0.4, 200);
        r.duck(&tone(0.3, 200), &mut b);
        assert!((b[199 * 48 * 2] - 0.1).abs() < 1e-3);
        let mut b = tone(0.4, 1500);
        r.duck(&tone(0.0, 1500), &mut b);
        assert!((b[200 * 48 * 2] - 0.1).abs() < 1e-3 && (b[1400 * 48 * 2] - 0.4).abs() < 1e-3);
    }

    #[test]
    fn pauses_are_cut_out() {
        let clock = Arc::new(Clock::new());
        clock.start(100);
        clock.pause(100 + 200 * MS);
        assert_eq!(clock.rel(100 + 300 * MS), None);
        clock.resume(100 + 700 * MS);
        assert_eq!(clock.rel(100 + 800 * MS), Some(300 * MS));
    }

    /// A 44.1 kHz device: one second in, one second out, whatever the packet size.
    #[test]
    fn resampler_keeps_the_length() {
        let mut r = Resampler { ratio: 44_100.0 / 48_000.0, pos: 0.0, last: [0.0; 2] };
        let mut n = 0;
        for _ in 0..100 { let mut out = Vec::new(); r.run(&vec![0.1; 441 * 2], &mut out); n += out.len() / 2; }
        assert!((n as i64 - 48_000).abs() <= 2, "{n}");
    }
}
