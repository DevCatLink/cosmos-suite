//! H.264 decoding with the NDK MediaCodec in low-latency mode, straight into an AImageReader
//! (GPU-sampled hardware buffers). The render thread takes the newest image and draws it as an
//! external texture; images the screen didn't get to are counted as dropped.
//!
//! Frames arrive in order on one channel together with the stream (re)configuration, so a new
//! stream's first key frame can never overtake its configuration.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ndk::hardware_buffer::HardwareBufferUsage;
use ndk::media::image_reader::{ImageFormat, ImageReader};
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;

pub enum Job {
    Configure { sid: u32, w: u32, h: u32, fps: u32 },
    Frame { sid: u32, id: u32, ts: i64, key: bool, data: Vec<u8> },
    Stop,
}

/// What we know about a frame between network arrival and the screen.
#[derive(Clone, Copy)]
pub struct Meta { pub sid: u32, pub ts: i64, pub queued: Instant, pub dec_ms: f32 }

/// The AImageReader the codec renders into. AImageReader calls are thread-safe.
pub struct Reader { pub r: ImageReader, pub sid: u32, pub w: u32, pub h: u32 }
unsafe impl Send for Reader {}
unsafe impl Sync for Reader {}

#[derive(Default)]
pub struct Shared {
    pub reader: Option<Arc<Reader>>,
    /// Frame id (= presentation time in µs) -> its metadata.
    pub meta: HashMap<u32, Meta>,
    pub decoded: u32,
    pub low_latency: bool,
    pub name: String,
}

pub static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

pub fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap();
    f(g.get_or_insert_with(Shared::default))
}

/// Start the decoder thread; returns the job queue.
pub fn start() -> Sender<Job> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("decode".into()).spawn(move || run(rx));
    tx
}

struct Codec {
    c: MediaCodec,
    /// Stream id, width, height, frame rate.
    cfg: (u32, u32, u32, u32),
    /// Frames fed whose output hasn't come back, and when the last one went in.
    pending: u32,
    fed: Instant,
}

/// Output is looked for this long after the last frame: a frame the codec swallowed never comes.
const DRAIN_FOR: Duration = Duration::from_millis(500);

/// Split an Annex-B access unit into NAL units (with their start codes).
fn nals(au: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            let s = if i > 0 && au[i - 1] == 0 { i - 1 } else { i };
            starts.push(s);
            i += 3;
        } else { i += 1; }
    }
    starts.iter().enumerate().map(|(k, &s)| &au[s..starts.get(k + 1).copied().unwrap_or(au.len())]).collect()
}

fn nal_type(n: &[u8]) -> u8 {
    let off = if n.len() > 3 && n[2] == 1 { 3 } else { 4 };
    n.get(off).map(|b| b & 0x1f).unwrap_or(0)
}

fn open(sid: u32, w: u32, h: u32, fps: u32, sps: &[u8], pps: &[u8]) -> Option<Codec> {
    // the image reader first: its surface is where the codec renders
    let reader = match ImageReader::new_with_usage(w as i32, h as i32, ImageFormat::PRIVATE, HardwareBufferUsage::GPU_SAMPLED_IMAGE, 4) {
        Ok(r) => r,
        Err(e) => { log::error!("image reader: {e:?}"); return None; }
    };
    let mut reader = reader;
    let _ = reader.set_image_listener(Box::new(|_| crate::wake()));
    let window = reader.window().ok()?;
    let c = MediaCodec::from_decoder_type("video/avc")?;
    let name = c.name().unwrap_or_default();
    let fmt = |vendor: bool| {
        let mut f = MediaFormat::new();
        f.set_str("mime", "video/avc");
        f.set_i32("width", w as i32);
        f.set_i32("height", h as i32);
        f.set_buffer("csd-0", sps);
        f.set_buffer("csd-1", pps);
        f.set_i32("low-latency", 1); // KEY_LOW_LATENCY (Android 11+)
        f.set_i32("priority", 0);    // realtime
        f.set_f32("operating-rate", fps as f32);
        if vendor {
            // the same switch under the SoC vendors' own names (Exynos 9611/1280, Snapdragon 720G)
            f.set_i32("vendor.rtc-ext-dec-low-latency.enable", 1);
            f.set_i32("vendor.qti-ext-dec-low-latency.enable", 1);
            f.set_i32("vendor.qti-ext-dec-picture-order.enable", 1);
        }
        f
    };
    let ok = c.configure(&fmt(true), Some(&window), MediaCodecDirection::Decoder).is_ok()
        || c.configure(&fmt(false), Some(&window), MediaCodecDirection::Decoder).is_ok();
    if !ok || c.start().is_err() { log::error!("decoder {name} failed to start"); return None; }
    let low = c.output_format().i32("low-latency").unwrap_or(0) == 1;
    with(|s| {
        s.reader = Some(Arc::new(Reader { r: reader, sid, w, h }));
        s.low_latency = low;
        s.name = name;
    });
    Some(Codec { c, cfg: (sid, w, h, fps), pending: 0, fed: Instant::now() })
}

fn feed(c: &mut Codec, id: u32, data: &[u8]) -> bool {
    match c.c.dequeue_input_buffer(Duration::from_millis(30)) {
        Ok(DequeuedInputBufferResult::Buffer(mut b)) => {
            let buf = b.buffer_mut();
            if buf.len() < data.len() { log::warn!("frame larger than the input buffer"); return false; }
            for (d, s) in buf.iter_mut().zip(data) { d.write(*s); }
            let ok = c.c.queue_input_buffer(b, 0, data.len(), id as u64, 0).is_ok();
            if ok { c.pending += 1; c.fed = Instant::now(); }
            ok
        }
        _ => false,
    }
}

/// Render everything the codec finished (release with render=true -> the image reader).
/// false = the codec failed and has to be opened again.
fn drain(c: &mut Codec) -> bool {
    loop {
        match c.c.dequeue_output_buffer(Duration::ZERO) {
            Ok(DequeuedOutputBufferInfoResult::Buffer(b)) => {
                let id = b.info().presentation_time_us() as u32;
                let _ = c.c.release_output_buffer(b, true);
                c.pending = c.pending.saturating_sub(1);
                with(|s| {
                    s.decoded += 1;
                    if let Some(m) = s.meta.get_mut(&id) { m.dec_ms = m.queued.elapsed().as_secs_f32() * 1000.0; }
                });
            }
            Ok(DequeuedOutputBufferInfoResult::TryAgainLater) => return true,
            Err(e) => { log::error!("decoder: {e:?}"); return false; }
            Ok(_) => {}
        }
    }
}

fn run(rx: Receiver<Job>) {
    let mut codec: Option<Codec> = None;
    // configured stream waiting for its first key frame (SPS/PPS become the codec's csd)
    let mut want: Option<(u32, u32, u32, u32)> = None;
    loop {
        let job = match &codec {
            Some(c) if c.pending > 0 && c.fed.elapsed() < DRAIN_FOR => match rx.recv_timeout(Duration::from_millis(2)) {
                Ok(j) => Some(j),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            _ => match rx.recv() { Ok(j) => Some(j), Err(_) => return },
        };
        match job {
            Some(Job::Stop) => { codec = None; want = None; with(|s| { s.reader = None; s.meta.clear(); }); }
            Some(Job::Configure { sid, w, h, fps }) => {
                // a new stream (settings, rotation, recovery): fresh codec + reader on its key frame
                codec = None;
                with(|s| { s.reader = None; s.meta.clear(); });
                want = Some((sid, w, h, fps));
            }
            Some(Job::Frame { sid, id, ts, key, data }) => {
                if codec.is_none() {
                    let Some((wsid, w, h, fps)) = want.filter(|(s, ..)| *s == sid) else { continue };
                    if !key { crate::net::request_key(); continue; }
                    let units = nals(&data);
                    let (sps, pps) = (units.iter().find(|n| nal_type(n) == 7), units.iter().find(|n| nal_type(n) == 8));
                    let (Some(sps), Some(pps)) = (sps, pps) else { crate::net::request_key(); continue };
                    codec = open(wsid, w, h, fps, sps, pps);
                    if codec.is_none() { crate::net::fatal("This tablet couldn't start its H.264 decoder."); continue; }
                    want = None;
                }
                let c = codec.as_mut().unwrap();
                if sid != c.cfg.0 { continue; }
                with(|s| {
                    s.meta.insert(id, Meta { sid, ts, queued: Instant::now(), dec_ms: 0.0 });
                    if s.meta.len() > 64 { let min = *s.meta.keys().min().unwrap(); s.meta.remove(&min); }
                });
                if !feed(c, id, &data) { crate::net::request_key(); }
            }
            None => {}
        }
        if let Some(cfg) = codec.as_mut().and_then(|c| (!drain(c)).then_some(c.cfg)) {
            // the system took the codec away or it broke: start again with the next key frame
            codec = None;
            with(|s| { s.reader = None; s.meta.clear(); });
            want = Some(cfg);
            crate::net::request_key();
        }
    }
}
