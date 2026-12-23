//! Hardware video decoding: Media Foundation source reader bound to our D3D11 device.
//! Frames are decoded by the video engine of the graphics chip into GPU textures and copied GPU->GPU only.
//! A small LRU pool keeps decoders for the clips around the playhead (RAM light).
//! Each decoder also keeps a few already-decoded frames just before where it is (GPU copies), so
//! stepping back frame by frame with the arrow keys doesn't seek and re-decode a whole GOP each time.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::JoinHandle;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT};
use windows::core::{GUID, Interface};

use crate::tune::{self, Tier};
use super::probe::{self, ALL_STREAMS, VIDEO_STREAM};

/// Per PC: decoders alive at once (each holds hardware surfaces), and the frames each one keeps for
/// stepping back, in bytes and in number.
fn limits() -> (usize, u64, usize) {
    match tune::tier() {
        Tier::Small => (6, 48 << 20, 10), // 1080p: 5 frames, 4K: 1
        Tier::Middle => (10, 200 << 20, 24), // 1080p: 24, 4K: 6
        Tier::Big => (12, 256 << 20, 30), // in the card's own memory, costs none of the PC's
    }
}

/// A decoded frame kept for stepping back (see `cache_sample`).
struct Cached { tex: ID3D11Texture2D, srv: ID3D11ShaderResourceView, t: (f64, f64), desc: (u32, u32, DXGI_FORMAT) }

/// A texture frames are copied into.
struct Image { tex: Option<ID3D11Texture2D>, srv: Option<ID3D11ShaderResourceView>, desc: (u32, u32, DXGI_FORMAT) }
impl Image { fn new() -> Self { Image { tex: None, srv: None, desc: (0, 0, DXGI_FORMAT_UNKNOWN) } } }

/// The two frames around a moment, for smooth motion. `b` is None in `t.1` at the end of the file.
struct Pair { a: Image, b: Image, t: ((f64, f64), Option<(f64, f64)>) }

/// What `DecoderPool::pair` found.
pub struct Around<'a> {
    pub a: &'a ID3D11ShaderResourceView,
    /// The next frame, None at the end of the file or while it isn't decoded yet.
    pub b: Option<&'a ID3D11ShaderResourceView>,
    /// Where `t` is between them, 0..1.
    pub k: f32,
    pub uv: [f32; 2],
    pub size: (u32, u32),
    /// Start times (100 ns), to tell pairs apart.
    pub key: (u64, u64),
}

pub struct Frame<'a> { pub srv: &'a ID3D11ShaderResourceView, pub uv: [f32; 2] }

type Answer = windows::core::Result<(u32, i64, Option<IMFSample>)>;

fn read_one(reader: &IMFSourceReader) -> Answer {
    let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
    unsafe { reader.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)) }?;
    Ok((flags, ts, sample))
}

/// Media Foundation's readers and samples may be used from any thread, by one at a time.
struct Sent<T>(T);
unsafe impl<T> Send for Sent<T> {}
impl<T> Sent<T> { fn take(self) -> T { self.0 } }

/// A thread that reads the next few pictures. While it runs, nobody else touches the reader.
struct Ahead {
    rx: Option<Receiver<Sent<Answer>>>,
    thread: Option<JoinHandle<()>>,
}

impl Ahead {
    fn start(reader: &IMFSourceReader, depth: usize) -> Option<Ahead> {
        let (tx, rx) = sync_channel(depth);
        let reader = Sent(reader.clone());
        let run = move || {
            let reader = reader.take();
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            loop {
                let r = read_one(&reader);
                let last = r.as_ref().map_or(true, |r| r.0 & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0);
                if tx.send(Sent(r)).is_err() || last { break; }
            }
            drop(reader);
            unsafe { CoUninitialize(); }
        };
        let thread = std::thread::Builder::new().name("read ahead".into()).spawn(run).ok()?;
        Some(Ahead { rx: Some(rx), thread: Some(thread) })
    }

    fn next(&self) -> Answer {
        // the thread ends after the last picture
        self.rx.as_ref().and_then(|rx| rx.recv().ok()).map_or(Ok((MF_SOURCE_READERF_ENDOFSTREAM.0 as u32, 0, None)), Sent::take)
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.rx = None; // its next send fails
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

struct VideoDecoder {
    /// Before `reader`, so it has ended when the reader goes.
    ahead: Option<Ahead>,
    /// How many pictures may be read ahead (0: none) and how many were read in order since the last jump.
    depth: usize,
    in_order: u32,
    reader: IMFSourceReader,
    tex: Option<ID3D11Texture2D>,
    srv: Option<ID3D11ShaderResourceView>,
    tex_desc: (u32, u32, DXGI_FORMAT),
    frame_w: u32,
    frame_h: u32,
    /// Time span of the last sample read from the source (where the reader is).
    cur: (f64, f64),
    /// Read already, but it begins later than what was asked for: the next one to use.
    next: Option<(IMFSample, (f64, f64))>,
    /// The reader has just jumped: what comes next need not follow the frame in `tex`.
    jumped: bool,
    /// Time span of the frame in `tex` (what is shown; differs from `cur` while holding).
    tex_t: (f64, f64),
    cache: Vec<Cached>,
    eof: bool,
    last_used: Instant,
    frame_dur: f64,
    /// The file claims a wrong frame rate, so its pictures' lengths are wrong too.
    wrong_rate: bool,
    /// Current frame is the keyframe shown while scrubbing, not the exact frame.
    approx: bool,
    chasing: bool,
    /// Frames around the playhead (clips with smooth motion only).
    pair: Option<Pair>,
    /// The reader reported an error: it must not be used again. A new one is opened a second later.
    broken: Option<Instant>,
    path: std::path::PathBuf,
}

impl VideoDecoder {
    /// Frames this decoder may keep (by its frame size).
    fn cache_cap(&self) -> usize {
        let (w, h) = if self.tex_desc.0 > 0 { (self.tex_desc.0, self.tex_desc.1) } else { (self.frame_w, self.frame_h) };
        DecoderPool::cap_for(w, h)
    }

    /// The reader's next answer: flags, time and picture. With `depth` a thread reads that far ahead once pictures
    /// are asked for in order, so the decoder works while the picture before is drawn and encoded.
    fn read(&mut self) -> Answer {
        let was = crate::hang::at(crate::hang::At::ReadVideo);
        if self.depth > 0 && self.ahead.is_none() && self.in_order >= 2 { self.ahead = Ahead::start(&self.reader, self.depth); }
        let r = match &self.ahead {
            Some(a) => a.next(),
            None => { self.in_order += 1; read_one(&self.reader) }
        };
        crate::hang::back(was);
        r
    }

    fn jump(&mut self, t: f64) {
        self.ahead = None; // waits for its thread, the reader is ours again
        self.in_order = 0;
        self.next = None;
        self.jumped = true;
        unsafe {
            let _ = self.reader.Flush(VIDEO_STREAM);
            let _ = self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((t * 1e7) as i64));
        }
    }

    /// Time span of a picture from the reader.
    fn span(&self, ts: i64, sample: &IMFSample) -> (f64, f64) {
        let st = ts as f64 / 1e7;
        let dur = unsafe { sample.GetSampleDuration().map(|x| x as f64 / 1e7).unwrap_or(0.0) };
        let (st, dur) = if self.wrong_rate { probe::on_grid(st, dur, self.frame_dur) } else { (st, if dur > 0.0 { dur } else { self.frame_dur }) };
        (st, st + dur)
    }

    /// An error in the video arrives as a flag, not as a failed call, and then no frame ever comes:
    /// waiting for one would freeze the app. Also gives up after very many answers without a frame.
    fn gave_up(&mut self, flags: u32, nothing: bool, empty: &mut u32) -> bool {
        *empty = if nothing { *empty + 1 } else { 0 };
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 == 0 && *empty < 1000 { return false; }
        crate::media::log(&format!("reading a video failed at {:.2} s (flags {flags:#x}, {empty} empty answers)", self.cur.1));
        self.broken = Some(Instant::now());
        self.eof = true;
        true
    }
}

pub struct DecoderPool {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    manager: Option<IMFDXGIDeviceManager>,
    decoders: HashMap<i64, (usize, VideoDecoder)>,
    pub hardware: bool,
    /// Set when a decoder hasn't reached its target frame yet (call again next UI frame).
    pub incomplete: bool,
    /// Max frames decoded per call (None = unlimited, used by export).
    /// Decode deadline for the current render (None = decode exactly, e.g. export).
    /// Shared by every decoder in one render so several tracks can't add up to a stall.
    pub deadline: Option<Instant>,
    /// Keep showing the last exact frame until the new one is fully decoded, instead of showing
    /// the frames on the way there (paused: frame steps and clicks; not while playing or scrubbing).
    pub hold: bool,
    /// Keep recently decoded frames for stepping back (off while playing and exporting).
    pub cache_on: bool,
    /// Pictures to read ahead per decoder (exports; 0 elsewhere).
    pub ahead: usize,
}

impl DecoderPool {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Self {
        let mut manager = None;
        unsafe {
            let mut token = 0u32;
            let mut m = None;
            if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok()
                && let Some(m) = m
                    && m.ResetDevice(device, token).is_ok() { manager = Some(m); }
        }
        DecoderPool { device: device.clone(), ctx: ctx.clone(), hardware: manager.is_some(), manager, decoders: HashMap::new(), incomplete: false, deadline: None, hold: false, cache_on: false, ahead: 0 }
    }

    fn open(&self, path: &Path, fps: f64) -> Option<VideoDecoder> {
        unsafe {
            let a = probe::attrs(4).ok()?;
            let hw = self.manager.is_some();
            if let Some(m) = &self.manager {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m).ok()?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).ok()?;
                a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).ok()?;
            } else {
                a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).ok()?;
            }
            // fewer frames buffered inside the decoder = faster seeks while scrubbing; an export is faster with them
            let low = (self.ahead == 0) as u32;
            #[cfg(feature = "selftest")]
            let low = match std::env::var("GX_BUFFER").as_deref() { Ok("1") => 0, Ok("0") => 1, _ => low };
            let _ = a.SetUINT32(&MF_LOW_LATENCY, low);
            let reader = probe::open_reader(path, Some(&a)).ok()?;
            reader.SetStreamSelection(ALL_STREAMS, false).ok()?;
            reader.SetStreamSelection(VIDEO_STREAM, true).ok()?;
            let mt = MFCreateMediaType().ok()?;
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
            // coded sizes are rounded up (1080 lines come as 1088): without asking for the real size, the
            // video processor puts black lines around the picture
            let native = reader.GetNativeMediaType(VIDEO_STREAM, 0).ok()?;
            if let Some((w, h)) = probe::visible(&native).filter(|v| native.GetUINT64(&MF_MT_FRAME_SIZE).is_ok_and(|c| c != (v.0 as u64) << 32 | v.1 as u64)) {
                let _ = mt.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64);
            }
            let mut ok = false;
            for sub in [MFVideoFormat_ARGB32, MFVideoFormat_RGB32, MFVideoFormat_ARGB32, MFVideoFormat_RGB32] {
                mt.SetGUID(&MF_MT_SUBTYPE, &sub).ok()?;
                if reader.SetCurrentMediaType(VIDEO_STREAM, None, &mt).is_ok() { ok = true; break; }
                // no scaling with this driver: take the size it has
                if sub == MFVideoFormat_RGB32 { let _ = mt.DeleteItem(&MF_MT_FRAME_SIZE); }
            }
            if !ok { return None; }
            probe::keep_every_picture(&reader);
            let cur = reader.GetCurrentMediaType(VIDEO_STREAM).ok()?;
            let fs = cur.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
            let _ = hw;
            Some(VideoDecoder {
                ahead: None, depth: 0, in_order: 0, reader, tex: None, srv: None, tex_desc: (0, 0, DXGI_FORMAT_UNKNOWN),
                frame_w: (fs >> 32) as u32, frame_h: fs as u32,
                cur: (-1.0, -1.0), next: None, jumped: true, tex_t: (-1.0, -1.0), cache: Vec::new(), eof: false, last_used: Instant::now(), frame_dur: 1.0 / fps.max(1.0), wrong_rate: probe::wrong_rate(&native, fps.max(1.0)), approx: false, chasing: false, pair: None, broken: None, path: path.to_path_buf(),
            })
        }
    }

    /// Frame of `media` at source time `t` for decoder `slot` (usually the clip id).
    /// `fast`: while scrubbing, show the keyframe at/before `t` right away instead of decoding up to `t`.
    /// The DXGI device manager for the shared device (lets the encoder read our textures directly).
    pub fn manager(&self) -> Option<&IMFDXGIDeviceManager> { self.manager.as_ref() }

    pub fn frame(&mut self, slot: i64, media: usize, path: &Path, fps: f64, t: f64, fast: bool) -> Option<Frame<'_>> {
        let needs_new = match self.decoders.get(&slot) { Some((m, d)) => *m != media || d.path != path || d.broken.is_some_and(|b| b.elapsed().as_secs() >= 1), None => true };
        if needs_new {
            if self.decoders.len() >= limits().0
                && let Some((&old, _)) = self.decoders.iter().min_by_key(|(_, (_, d))| d.last_used) {
                    self.decoders.remove(&old);
                }
            self.decoders.remove(&slot);
            let was = crate::hang::at(crate::hang::At::OpenVideo);
            let d = self.open(path, fps);
            crate::hang::back(was);
            let d = d?;
            self.decoders.insert(slot, (media, d));
        }
        let (device, ctx, deadline, hold) = (self.device.clone(), self.ctx.clone(), self.deadline, self.hold);
        let cache = self.cache_on && !fast;
        let mut incomplete = false;
        let depth = self.ahead;
        let (_, d) = self.decoders.get_mut(&slot)?;
        d.depth = depth;
        d.last_used = Instant::now();
        let t = t.max(0.0);
        let have = d.srv.is_some() && t >= d.tex_t.0 - 1e-4 && t < d.tex_t.1 - 1e-4;
        // a frame decoded a moment ago (stepping back): no seek, no decode
        let cached = if have { None } else { d.cache.iter().position(|c| t >= c.t.0 - 1e-4 && t < c.t.1 - 1e-4) };
        // a fast (keyframe) frame is good enough while scrubbing if it's close
        let close_enough = fast && d.srv.is_some() && d.approx && (t - d.tex_t.0).abs() < 0.5;
        if !have && cached.is_none() && !close_enough && d.broken.is_none() && !(d.eof && t >= d.cur.0) {
            // hop forward (up to 2 s): keep decoding, it's cheaper than a seek; otherwise seek
            // continuing an unfinished decode (d.chasing) also counts as a forward hop
            let hop = if d.chasing { 30.0 } else { 2.0 };
            let forward = (d.chasing || !d.approx) && d.cur.1 >= 0.0 && t >= d.cur.1 - 1e-4 && t < d.cur.1 + hop;
            if !forward {
                d.jump(t);
                d.eof = false;
            }
            if fast && !forward {
                d.approx = true;
                Self::decode_until(&device, &ctx, d, -1.0, None, false, false);
            } else {
                // decode toward t in small steps so the UI never stalls on long GOPs
                let reached = Self::decode_until(&device, &ctx, d, t, deadline, hold, cache);
                d.approx = !reached;
                d.chasing = !reached;
                incomplete = !reached;
            }
        }
        if incomplete { self.incomplete = true; }
        let (_, d) = self.decoders.get_mut(&slot)?;
        let (srv, (w, h)) = match cached {
            Some(i) => (&d.cache[i].srv, (d.cache[i].desc.0, d.cache[i].desc.1)),
            None => (d.srv.as_ref()?, (d.tex_desc.0, d.tex_desc.1)),
        };
        let uv = [d.frame_w as f32 / w.max(1) as f32, d.frame_h as f32 / h.max(1) as f32];
        Some(Frame { srv, uv: [uv[0].min(1.0), uv[1].min(1.0)] })
    }

    /// Decode until the frame covering `t` (t < 0: the first frame). Returns false if the budget ran out.
    /// `hold`: when the budget runs out, keep showing the previous frame instead of one on the way.
    /// `cache`: keep copies of the last few frames before `t` (and of the frame being replaced).
    fn decode_until(device: &ID3D11Device, ctx: &ID3D11DeviceContext, d: &mut VideoDecoder, t: f64, deadline: Option<Instant>, hold: bool, cache: bool) -> bool {
        let mut last: Option<IMFSample> = None;
        let mut last_ts = (0.0, 0.0);
        let mut empty = 0;
        // the reader stands right behind the frame in `tex`
        let follows = !std::mem::take(&mut d.jumped) && (d.cur.0 - d.tex_t.0).abs() < 1e-4;
        let window = if cache { d.cache_cap() as f64 * d.frame_dur + 1e-4 } else { -1.0 };
        loop {
            // always decode at least one sample, then stop at the deadline
            if last.is_some() && deadline.is_some_and(|dl| Instant::now() >= dl) {
                if let Some(s) = last.take() {
                    if !(hold && d.srv.is_some()) { Self::store(device, ctx, d, &s, last_ts, cache); }
                    d.cur = last_ts;
                }
                return false;
            }
            let (sample, (st, end)) = if let Some(n) = d.next.take() { n } else {
                let Ok((flags, ts, sample)) = d.read() else { d.eof = true; return true };
                if d.gave_up(flags, sample.is_none(), &mut empty) { return true; }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { d.eof = true; return true; }
                let Some(sample) = sample else { continue };
                let span = d.span(ts, &sample);
                (sample, span)
            };
            // A gap in the film (changing frame rate): the picture before it stays on until this one begins.
            if t >= 0.0 && st > t + 2e-3 {
                if let Some(s) = last.take() {
                    d.cur = (last_ts.0, st);
                    Self::store(device, ctx, d, &s, d.cur, cache);
                    d.next = Some((sample, (st, end)));
                    return true;
                }
                if follows && d.srv.is_some() && d.tex_t.0 <= t {
                    d.tex_t.1 = st;
                    d.cur = d.tex_t;
                    d.next = Some((sample, (st, end)));
                    return true;
                }
            }
            // Only the frame we need is uploaded; earlier frames are skipped without copies,
            // except the last one of an exhausted budget (so the viewer shows progress) and the
            // few right before the target (frame cache, a GPU copy each).
            if end > t + 1e-4 || st >= t {
                Self::store(device, ctx, d, &sample, (st, end), cache);
                d.cur = (st, end);
                return true;
            }
            if t - st <= window { Self::cache_sample(device, ctx, d, &sample, (st, end), t); }
            last = Some(sample);
            last_ts = (st, end);
        }
    }

    /// The frames before and after source time `t`, for drawing the picture between them.
    /// If the time budget runs out, `b` is None and `a` is the best frame there is so far.
    pub fn pair(&mut self, slot: i64, media: usize, path: &Path, fps: f64, t: f64) -> Option<Around<'_>> {
        let t = t.max(0.0);
        let (device, ctx, deadline) = (self.device.clone(), self.ctx.clone(), self.deadline);
        if let Some((m, d)) = self.decoders.get_mut(&slot)
            && *m == media && d.path == path {
                d.last_used = Instant::now();
                // moved on by one frame: b becomes a, read the one after it
                let step = d.pair.as_ref().is_some_and(|p| p.t.1.is_some_and(|b| t >= b.0 - 1e-4 && t < b.1 - 1e-4 && (d.cur.0 - b.0).abs() < 1e-4));
                if step && let Some(mut p) = d.pair.take() {
                    std::mem::swap(&mut p.a, &mut p.b);
                    p.t.0 = p.t.1.unwrap_or(p.t.0);
                    p.t.1 = Self::read_next(&device, &ctx, d, p.t.0, &mut p.b);
                    d.pair = Some(p);
                }
            }
        let inside = |p: &Pair| t >= p.t.0.0 - 1e-4 && p.t.1.is_none_or(|b| t < b.0 - 1e-4);
        if !self.decoders.get(&slot).is_some_and(|(m, d)| *m == media && d.path == path && d.pair.as_ref().is_some_and(inside)) {
            let before = self.incomplete;
            self.incomplete = false;
            self.frame(slot, media, path, fps, t, false)?;
            let late = std::mem::replace(&mut self.incomplete, before);
            let (_, d) = self.decoders.get_mut(&slot)?;
            if !late {
                // `a` is in the step-back cache or the current frame; copy it
                let i = d.cache.iter().position(|c| t >= c.t.0 - 1e-4 && t < c.t.1 - 1e-4);
                let current = t >= d.tex_t.0 - 1e-4 && t < d.tex_t.1 - 1e-4 || i.is_none();
                let (src, desc, at) = if current { (d.tex.clone()?, d.tex_desc, d.tex_t) } else { let c = &d.cache[i?]; (c.tex.clone(), c.desc, c.t) };
                let mut p = d.pair.take().unwrap_or_else(|| Pair { a: Image::new(), b: Image::new(), t: (at, None) });
                Self::ensure_tex(&device, &mut p.a, desc.0, desc.1, desc.2);
                unsafe { ctx.CopyResource(p.a.tex.as_ref()?, &src); }
                p.t.0 = at;
                // the next frame: already decoded (after stepping back), or read it
                let near = |s: f64| s > at.0 + 1e-4 && s < at.1 + d.frame_dur * 0.5;
                let known = if near(d.tex_t.0) { Some((d.tex.clone()?, d.tex_desc, d.tex_t)) }
                    else { d.cache.iter().find(|c| near(c.t.0)).map(|c| (c.tex.clone(), c.desc, c.t)) };
                let mut ready = true;
                p.t.1 = if let Some((src, desc, bt)) = known {
                    Self::ensure_tex(&device, &mut p.b, desc.0, desc.1, desc.2);
                    unsafe { ctx.CopyResource(p.b.tex.as_ref()?, &src); }
                    Some(bt)
                } else {
                    if (d.cur.0 - at.0).abs() > 1e-4 && !d.eof {
                        // the decoder is somewhere else: go back to `a` first
                        let on_the_way = d.chasing && d.cur.1 >= 0.0 && d.cur.1 <= at.0 + 1e-4;
                        if !on_the_way { d.jump(at.0); }
                        ready = Self::decode_until(&device, &ctx, d, at.0 + (at.1 - at.0) * 0.5, deadline, true, false);
                        d.chasing = !ready;
                    }
                    if ready { Self::read_next(&device, &ctx, d, at, &mut p.b) } else { None }
                };
                if ready { d.pair = Some(p); } else { self.incomplete = true; }
            } else { self.incomplete = true; }
            if !self.decoders.get(&slot).is_some_and(|(_, d)| d.pair.as_ref().is_some_and(inside)) {
                // not there yet: show what `frame` has (it was already asked, so this decodes nothing new)
                let (_, d) = self.decoders.get(&slot)?;
                let (srv, desc) = match d.cache.iter().find(|c| t >= c.t.0 - 1e-4 && t < c.t.1 - 1e-4) { Some(c) => (&c.srv, c.desc), None => (d.srv.as_ref()?, d.tex_desc) };
                return Some(Around { a: srv, b: None, k: 0.0, uv: Self::used(d, desc), size: (d.frame_w, d.frame_h), key: (0, 0) });
            }
        }
        let (_, d) = self.decoders.get(&slot)?;
        let p = d.pair.as_ref()?;
        let ns = |s: f64| (s * 1e7).round() as u64;
        let (b, k) = match p.t.1 {
            Some(bt) => {
                // a long gap is a still picture (screen recordings): only the last frame of it moves
                let gap = (bt.0 - p.t.0.0).max(1e-6);
                let g = gap.min(d.frame_dur * 2.5);
                (p.b.srv.as_ref(), ((t - (bt.0 - g)) / g).clamp(0.0, 1.0) as f32)
            }
            None => (None, 0.0),
        };
        Some(Around { a: p.a.srv.as_ref()?, b, k, uv: Self::used(d, p.a.desc), size: (d.frame_w, d.frame_h), key: (ns(p.t.0.0), p.t.1.map_or(0, |b| ns(b.0))) })
    }

    /// Share of a texture the picture fills (decoders round sizes up).
    fn used(d: &VideoDecoder, desc: (u32, u32, DXGI_FORMAT)) -> [f32; 2] {
        [(d.frame_w as f32 / desc.0.max(1) as f32).min(1.0), (d.frame_h as f32 / desc.1.max(1) as f32).min(1.0)]
    }

    /// Read the frame after `a` into `to`; returns its time span (None at the end of the file).
    fn read_next(device: &ID3D11Device, ctx: &ID3D11DeviceContext, d: &mut VideoDecoder, a: (f64, f64), to: &mut Image) -> Option<(f64, f64)> {
        if d.broken.is_some() { return None; }
        let mut empty = 0;
        loop {
            let (sample, span) = if let Some(n) = d.next.take() { n } else {
                let read = d.read().ok().filter(|r| r.0 & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 == 0);
                let Some((flags, ts, sample)) = read else {
                    d.cur = (-1.0, -1.0); // position unknown: the next jump seeks
                    return None;
                };
                if d.gave_up(flags, sample.is_none(), &mut empty) { return None; }
                let Some(sample) = sample else { continue };
                let span = d.span(ts, &sample);
                (sample, span)
            };
            d.cur = span;
            if span.0 <= a.0 + 1e-4 { continue; }
            Self::upload(device, ctx, (d.frame_w, d.frame_h), to, &sample);
            return Some(d.cur);
        }
    }

    /// The D3D11 texture behind a hardware-decoded sample.
    fn sample_tex(sample: &IMFSample) -> Option<(ID3D11Texture2D, u32, D3D11_TEXTURE2D_DESC)> {
        unsafe {
            let buf = sample.GetBufferByIndex(0).ok()?;
            let dx = buf.cast::<IMFDXGIBuffer>().ok()?;
            let mut raw = std::ptr::null_mut();
            dx.GetResource(&ID3D11Texture2D::IID, &mut raw).ok()?;
            let src = ID3D11Texture2D::from_raw(raw);
            let sub = dx.GetSubresourceIndex().unwrap_or(0);
            let mut sd = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut sd);
            Some((src, sub, sd))
        }
    }

    /// Frames kept per decoder at this frame size.
    fn cap_for(w: u32, h: u32) -> usize {
        let (_, bytes, frames) = limits();
        ((bytes / (w as u64 * h as u64 * 4).max(1)) as usize).min(frames)
    }

    /// A cache entry to write the frame at `ts` into: a new texture, or the one farthest from
    /// `near`. None if that frame is already cached or the frames are too big to cache.
    fn cache_slot(device: &ID3D11Device, d: &mut VideoDecoder, desc: (u32, u32, DXGI_FORMAT), ts: (f64, f64), near: f64) -> Option<usize> {
        if d.cache.iter().any(|c| (c.t.0 - ts.0).abs() < 1e-4) { return None; }
        let cap = Self::cap_for(desc.0, desc.1);
        if cap == 0 { return None; }
        if d.cache.len() >= cap {
            let far = |c: &Cached| (c.t.0 - near).abs();
            let i = (0..d.cache.len()).max_by(|a, b| far(&d.cache[*a]).total_cmp(&far(&d.cache[*b])))?;
            if far(&d.cache[i]) <= (ts.0 - near).abs() { return None; } // everything kept is closer
            if d.cache[i].desc == desc { d.cache[i].t = ts; return Some(i); }
            d.cache.swap_remove(i);
        }
        let td = D3D11_TEXTURE2D_DESC {
            Width: desc.0, Height: desc.1, MipLevels: 1, ArraySize: 1, Format: desc.2,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
        };
        unsafe {
            let mut tex = None;
            device.CreateTexture2D(&td, None, Some(&mut tex)).ok()?;
            let tex: ID3D11Texture2D = tex?;
            let mut srv = None;
            device.CreateShaderResourceView(&tex, None, Some(&mut srv)).ok()?;
            d.cache.push(Cached { tex, srv: srv?, t: ts, desc });
        }
        Some(d.cache.len() - 1)
    }

    /// Keep a copy of a frame decoded on the way to the target (hardware decode only).
    fn cache_sample(device: &ID3D11Device, ctx: &ID3D11DeviceContext, d: &mut VideoDecoder, sample: &IMFSample, ts: (f64, f64), near: f64) {
        let Some((src, sub, sd)) = Self::sample_tex(sample) else { return };
        if let Some(i) = Self::cache_slot(device, d, (sd.Width, sd.Height, sd.Format), ts, near) {
            unsafe { ctx.CopySubresourceRegion(&d.cache[i].tex, 0, 0, 0, 0, &src, sub, None); }
        }
    }

    /// Show `sample` (time span `ts`). With `cache`, the frame it replaces is kept for stepping back.
    fn store(device: &ID3D11Device, ctx: &ID3D11DeviceContext, d: &mut VideoDecoder, sample: &IMFSample, ts: (f64, f64), cache: bool) {
        if cache && d.tex_t.0 >= 0.0 && (d.tex_t.0 - ts.0).abs() > 1e-4
            && let Some(cur) = d.tex.clone()
                && let Some(i) = Self::cache_slot(device, d, d.tex_desc, d.tex_t, ts.0) {
                    unsafe { ctx.CopyResource(&d.cache[i].tex, &cur); }
                }
        d.tex_t = ts;
        let mut to = Image { tex: d.tex.take(), srv: d.srv.take(), desc: d.tex_desc };
        Self::upload(device, ctx, (d.frame_w, d.frame_h), &mut to, sample);
        (d.tex, d.srv, d.tex_desc) = (to.tex, to.srv, to.desc);
    }

    /// Copy a decoded sample into `to`.
    fn upload(device: &ID3D11Device, ctx: &ID3D11DeviceContext, (w, h): (u32, u32), to: &mut Image, sample: &IMFSample) {
        unsafe {
            if let Some((src, sub, sd)) = Self::sample_tex(sample) {
                Self::ensure_tex(device, to, sd.Width, sd.Height, sd.Format);
                if let Some(dst) = &to.tex {
                    ctx.CopySubresourceRegion(dst, 0, 0, 0, 0, &src, sub, None);
                }
                return;
            }
            // CPU fallback (software decode): upload once
            Self::ensure_tex(device, to, w, h, DXGI_FORMAT_B8G8R8A8_UNORM);
            if let Ok(cb) = sample.ConvertToContiguousBuffer()
                && let Some((ptr, pitch)) = probe::lock_2d(&cb) {
                    let pitch = if pitch == 0 { (w * 4) as isize } else { pitch };
                    if let Some(dst) = &to.tex {
                        if pitch > 0 {
                            ctx.UpdateSubresource(dst, 0, None, ptr as _, pitch as u32, 0);
                        } else {
                            // bottom-up: upload row by row
                            for y in 0..h {
                                let b = D3D11_BOX { left: 0, top: y, front: 0, right: w, bottom: y + 1, back: 1 };
                                ctx.UpdateSubresource(dst, 0, Some(&b), ptr.offset(y as isize * pitch) as _, w * 4, 0);
                            }
                        }
                    }
                    probe::unlock_2d(&cb);
                }
        }
    }

    fn ensure_tex(device: &ID3D11Device, d: &mut Image, w: u32, h: u32, fmt: DXGI_FORMAT) {
        if d.tex.is_some() && d.desc == (w, h, fmt) { return; }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: fmt,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
        };
        unsafe {
            let mut tex = None;
            if device.CreateTexture2D(&desc, None, Some(&mut tex)).is_err() { return; }
            let tex: ID3D11Texture2D = tex.unwrap();
            let mut srv = None;
            let _ = device.CreateShaderResourceView(&tex, None, Some(&mut srv));
            d.tex = Some(tex);
            d.srv = srv;
            d.desc = (w, h, fmt);
        }
    }

    /// Drop decoders not used for a while (frees hardware surfaces and RAM), and the frame caches
    /// of decoders not used in the last 2 s, so only the clips being stepped through hold frames.
    pub fn gc(&mut self, max_idle_secs: f64) {
        let now = Instant::now();
        self.decoders.retain(|_, (_, d)| now.duration_since(d.last_used).as_secs_f64() < max_idle_secs);
        for (_, d) in self.decoders.values_mut() {
            if now.duration_since(d.last_used).as_secs_f64() > 2.0 { d.cache.clear(); d.pair = None; }
        }
    }

    pub fn clear(&mut self) { self.decoders.clear(); }
    pub fn count(&self) -> usize { self.decoders.len() }
}
