//! A video file as a source: read by Windows (on the graphics chip where it can), its pictures wait in
//! a slot like a camera's, its sound goes straight into the mix. It is not played on the speakers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::core::{GUID, HSTRING, Interface};

use super::mp4;
use crate::rec::audio::{Clock, Mixer, RATE, Resampler, frames_for, frames_to_100ns};
use crate::rec::device::RecDevice;
use crate::sys::qpc_100ns;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const END: u32 = (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32;
const MS: i64 = 10_000;
/// Sound goes into the mix this much before it is due.
const AHEAD: i64 = 200 * MS;
/// Later than this and the time moves on: the PC slept, or it can't keep up.
const LOST: i64 = 1_000 * MS;

/// The newest picture (NV12). No size: there is nothing to show.
#[derive(Default)]
pub struct Shown { pub w: u32, pub h: u32, pub nv12: Vec<u8>, pub seq: u64, /// Colours as in HD video (BT.709).
    pub hd: bool }

#[derive(Default)]
struct Ctl { stop: AtomicBool, again: AtomicBool, looped: AtomicBool, /// The graphics chip decodes.
    chip: AtomicBool, /// Linear, as bits.
    gain: AtomicU32 }

/// A place in the mix, given back when both the player and its thread are gone.
struct Place { mixer: Arc<Mixer>, src: usize }
impl Drop for Place { fn drop(&mut self) { self.mixer.remove_source(self.src); } }

pub struct Player {
    ctl: Arc<Ctl>,
    pub frame: Arc<Mutex<Shown>>,
    pub error: Arc<Mutex<Option<String>>>,
    place: Arc<Place>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// Pictures are not made bigger than `max`. `track`: where the sound goes.
    pub fn start(path: PathBuf, max: (u32, u32), mixer: Arc<Mixer>, track: usize, wake: HANDLE) -> Player {
        let (ctl, frame, error) = (Arc::new(Ctl::default()), Arc::new(Mutex::new(Shown::default())), Arc::new(Mutex::new(None)));
        let src = mixer.add_source(track);
        let place = Arc::new(Place { mixer, src });
        let run = Run { ctl: ctl.clone(), frame: frame.clone(), place: place.clone(), wake: wake.0 as isize, seen: false, gain: 0.0 };
        let e2 = error.clone();
        let thread = std::thread::Builder::new().name("video-file".into()).spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let mut run = run;
            if let Err(e) = run.all(&path, max) { *e2.lock().unwrap() = Some(e); }
            run.clear();
        }).ok();
        Player { ctl, frame, error, place, thread }
    }
    pub fn set(&self, looped: bool, gain: f32) {
        self.ctl.looped.store(looped, Ordering::Relaxed);
        self.ctl.gain.store(gain.to_bits(), Ordering::Relaxed);
    }
    /// Play from the start. The old picture is gone at once.
    pub fn again(&self) {
        let mut f = self.frame.lock().unwrap();
        self.ctl.again.store(true, Ordering::SeqCst);
        (f.w, f.h) = (0, 0);
        f.seq += 1;
        drop(f);
        self.place.mixer.silence(self.place.src);
    }
    /// End without waiting: a slow disk must not hold up a recording.
    pub fn stop(mut self) -> Option<JoinHandle<()>> {
        self.set(false, 0.0);
        self.ctl.stop.store(true, Ordering::SeqCst);
        self.place.mixer.silence(self.place.src);
        self.thread.take()
    }
}

struct Run { ctl: Arc<Ctl>, frame: Arc<Mutex<Shown>>, place: Arc<Place>, wake: isize, seen: bool, gain: f32 }

/// An open file.
struct File {
    reader: IMFSourceReader,
    video: Option<Video>,
    audio: Option<Audio>,
    /// Keeps the graphics device that decodes.
    _dev: Option<RecDevice>,
}
struct Video { size: (u32, u32), coded: (u32, u32), stride: u32, turn: u32, hd: bool, shift: Option<i64>, start: Option<i64> }
struct Audio { ch: usize, rate: Option<Resampler>, shift: Option<i64>, start: Option<i64> }

type Sample = (i64, i64, Vec<u8>);

fn bad(e: windows::core::Error) -> String { format!("Windows can't play this video (0x{:08X}). It may lack the codec.", e.code().0) }

/// The biggest size with the same shape that fits, even numbers only.
pub fn fit(size: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let k = (max.0 as f64 / size.0.max(1) as f64).min(max.1 as f64 / size.1.max(1) as f64).min(1.0);
    let even = |v: u32| (((v as f64 * k / 2.0).round() as u32) * 2).max(2);
    (even(size.0), even(size.1))
}

/// Take the visible part out of a decoder's picture, turned upright. `turn`: quarter turns clockwise.
pub fn upright(src: &[u8], coded: (u32, u32), stride: u32, size: (u32, u32), turn: u32, out: &mut Vec<u8>) -> Option<(u32, u32)> {
    let (w, h, s) = (size.0 as usize & !1, size.1 as usize & !1, stride.max(coded.0) as usize);
    let uv = s * coded.1 as usize;
    if w < 2 || h < 2 || size.0 > coded.0 || size.1 > coded.1 || src.len() < uv + s * (h / 2 - 1) + w { return None; }
    out.clear();
    if turn.is_multiple_of(4) {
        for y in 0..h { out.extend_from_slice(&src[y * s..y * s + w]); }
        for y in 0..h / 2 { out.extend_from_slice(&src[uv + y * s..uv + y * s + w]); }
        return Some((w as u32, h as u32));
    }
    // where a point of the new picture is in the old one
    let from = |x: usize, y: usize, w: usize, h: usize| match turn % 4 { 1 => (y, h - 1 - x), 2 => (w - 1 - x, h - 1 - y), _ => (w - 1 - y, x) };
    let (nw, nh) = if turn % 2 == 1 { (h, w) } else { (w, h) };
    out.reserve(nw * nh * 3 / 2);
    for y in 0..nh { for x in 0..nw { let (a, b) = from(x, y, w, h); out.push(src[b * s + a]); } }
    for y in 0..nh / 2 { for x in 0..nw / 2 { let (a, b) = from(x, y, w / 2, h / 2); let i = uv + b * s + a * 2; out.extend_from_slice(&src[i..i + 2]); } }
    Some((nw as u32, nh as u32))
}

impl File {
    fn open(path: &Path, max: (u32, u32), chip: bool) -> Result<File, String> {
        unsafe {
            let dev = if chip { Some(RecDevice::new()?) } else { None };
            let mut a = None;
            MFCreateAttributes(&mut a, 4).map_err(bad)?;
            let a: IMFAttributes = a.unwrap();
            if let Some(d) = &dev {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, d.manager.as_ref().ok_or("no device manager")?).map_err(bad)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).map_err(bad)?;
            }
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).map_err(bad)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &a).map_err(bad)?;
            reader.SetStreamSelection(ALL, false).map_err(bad)?;
            let starts = mp4::starts_of(path);
            let time = |s: Option<f64>| s.map(|s| (s * 1e7) as i64);
            let video = File::video(&reader, max, time(starts.video));
            let audio = File::audio(&reader, time(starts.audio));
            if let (Err(e), None) = (&video, &audio) { return Err(e.clone()); }
            // a file with pictures that can't be read is not a sound file
            if let Err(e) = &video && reader.GetNativeMediaType(VIDEO, 0).is_ok() { return Err(e.clone()); }
            Ok(File { reader, video: video.ok(), audio, _dev: dev })
        }
    }

    unsafe fn video(r: &IMFSourceReader, max: (u32, u32), start: Option<i64>) -> Result<Video, String> {
        unsafe {
            let native = r.GetNativeMediaType(VIDEO, 0).map_err(bad)?;
            r.SetStreamSelection(VIDEO, true).map_err(bad)?;
            let two = |v: u64| ((v >> 32) as u32, v as u32);
            let turn = native.GetUINT32(&MF_MT_VIDEO_ROTATION).map_or(0, |r| (r / 90) % 4);
            let mut size = two(native.GetUINT64(&MF_MT_FRAME_SIZE).map_err(bad)?);
            // coded sizes are rounded up: 1080 lines come as 1088
            if let Some(v) = visible(&native).filter(|v| v.0 <= size.0 && v.1 <= size.1) { size = v; }
            let want = fit(size, if turn % 2 == 1 { (max.1, max.0) } else { max });
            // first with everything, then with less: not every decoder and driver can do all of it
            for step in 0..3 {
                let t = MFCreateMediaType().map_err(bad)?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(bad)?;
                t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(bad)?;
                if step < 2 { t.SetUINT64(&MF_MT_FRAME_SIZE, (want.0 as u64) << 32 | want.1 as u64).map_err(bad)?; }
                if step < 1 { t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32).map_err(bad)?; }
                match r.SetCurrentMediaType(VIDEO, None, &t) { Ok(()) => break, Err(e) if step == 2 => return Err(bad(e)), Err(_) => {} }
            }
            // a wrong frame rate in the file must not cost pictures
            if let Ok(ex) = r.cast::<IMFSourceReaderEx>() {
                for i in 0..16 {
                    let mut t = None;
                    if ex.GetTransformForStream(VIDEO, i, None, &mut t).is_err() { break; }
                    if let Some(a) = t.and_then(|t| t.GetAttributes().ok()) { let _ = a.SetUINT32(&MF_XVP_DISABLE_FRC, 1); }
                }
            }
            let mut v = Video { size, coded: size, stride: 0, turn, hd: false, shift: None, start };
            v.look(r)?;
            Ok(v)
        }
    }

    unsafe fn audio(r: &IMFSourceReader, start: Option<i64>) -> Option<Audio> {
        unsafe {
            r.GetNativeMediaType(AUDIO, 0).ok()?;
            r.SetStreamSelection(AUDIO, true).ok()?;
            for full in [true, false] {
                let t = MFCreateMediaType().ok()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
                t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).ok()?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32).ok()?;
                if full {
                    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
                    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).ok()?;
                    t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 8).ok()?;
                    t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 8).ok()?;
                }
                if r.SetCurrentMediaType(AUDIO, None, &t).is_ok() { break; }
                // only pictures then
                if !full { let _ = r.SetStreamSelection(AUDIO, false); return None; }
            }
            let now = r.GetCurrentMediaType(AUDIO).ok()?;
            let (ch, rate) = (now.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()?.max(1) as usize, now.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok()?.max(1));
            Some(Audio { ch, rate: (rate != RATE).then(|| Resampler::new(rate)), shift: None, start })
        }
    }

    /// The next piece of a stream: time and length in the film, data. None at the end.
    fn read(&mut self, stream: u32) -> Result<Option<Sample>, String> {
        unsafe {
            loop {
                let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
                self.reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).map_err(bad)?;
                if stream == VIDEO && flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 && let Some(v) = &mut self.video { v.look(&self.reader)?; }
                if let Some(s) = s {
                    let s: IMFSample = s;
                    let shift = match stream { VIDEO => self.video.as_mut().map(|v| (&mut v.shift, v.start)), _ => self.audio.as_mut().map(|v| (&mut v.shift, v.start)) };
                    let ts = ts + shift.map_or(0, |(s, start)| *s.get_or_insert_with(|| start.map_or(0, |f| f - ts)));
                    let b = s.ConvertToContiguousBuffer().map_err(bad)?;
                    let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                    b.Lock(&mut p, None, Some(&mut len)).map_err(bad)?;
                    let data = std::slice::from_raw_parts(p, len as usize).to_vec();
                    let _ = b.Unlock();
                    return Ok(Some((ts, s.GetSampleDuration().unwrap_or(0).max(0), data)));
                }
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 { return Err("This video is damaged.".into()); }
                if flags & END != 0 { return Ok(None); }
            }
        }
    }

    fn rewind(&self) -> Result<(), String> { unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64)) }.map_err(bad) }
}

impl Video {
    /// What the pictures look like now.
    unsafe fn look(&mut self, r: &IMFSourceReader) -> Result<(), String> {
        unsafe {
            let t = r.GetCurrentMediaType(VIDEO).map_err(bad)?;
            let v = t.GetUINT64(&MF_MT_FRAME_SIZE).map_err(bad)?;
            self.coded = ((v >> 32) as u32, v as u32);
            self.size = visible(&t).filter(|v| v.0 <= self.coded.0 && v.1 <= self.coded.1).unwrap_or(self.coded);
            self.stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(0, |s| (s as i32).unsigned_abs());
            self.hd = match t.GetUINT32(&MF_MT_YUV_MATRIX) { Ok(m) if m as i32 == MFVideoTransferMatrix_BT709.0 => true, Ok(m) if m as i32 == MFVideoTransferMatrix_BT601.0 => false, _ => self.size.0.min(self.size.1) >= 720 };
            Ok(())
        }
    }
}

/// The part of the coded picture that is meant to be seen.
unsafe fn visible(t: &IMFMediaType) -> Option<(u32, u32)> {
    let mut b = [0u8; 16]; // MFVideoArea: offsets (4 + 4 bytes), width, height
    unsafe { t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut b, None).ok()? };
    let v = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (v(8) > 0 && v(12) > 0).then_some((v(8) as u32, v(12) as u32))
}

impl Run {
    fn stopped(&self) -> bool { self.ctl.stop.load(Ordering::SeqCst) }
    fn wake(&self) { unsafe { let _ = SetEvent(HANDLE(self.wake as _)); } }

    fn all(&mut self, path: &Path, max: (u32, u32)) -> Result<(), String> {
        if !path.is_file() { return Err("The video file is gone.".into()); }
        // the chip first; a file it can't read may still work on the processor
        let mut last = Ok(());
        for chip in [true, false] {
            self.ctl.chip.store(chip, Ordering::Relaxed);
            last = File::open(path, max, chip).and_then(|f| self.play(f));
            match &last { Ok(()) => return Ok(()), Err(e) => crate::sys::log(&format!("video file, {}: {e}", if chip { "graphics chip" } else { "processor" })) }
            if self.seen || self.stopped() { break; }
        }
        last
    }

    fn clear(&mut self) {
        let mut f = self.frame.lock().unwrap();
        if f.w != 0 { (f.w, f.h) = (0, 0); f.seq += 1; }
        drop(f);
        self.wake();
    }

    fn show(&mut self, v: &Video, data: &[u8], buf: &mut Vec<u8>) {
        let Some((w, h)) = upright(data, v.coded, v.stride, v.size, v.turn, buf) else { return };
        let mut f = self.frame.lock().unwrap();
        // asked to start again meanwhile: this picture is from before
        if self.ctl.again.load(Ordering::SeqCst) { return; }
        (f.w, f.h, f.hd) = (w, h, v.hd);
        std::mem::swap(&mut f.nv12, buf);
        f.seq += 1;
        drop(f);
        self.seen = true;
        self.wake();
    }

    fn sound(&mut self, a: &mut Audio, at: i64, data: &[u8], buf: &mut Vec<f32>) {
        buf.clear();
        for f in data.chunks_exact(4 * a.ch) {
            let s = |i: usize| f32::from_le_bytes([f[i * 4], f[i * 4 + 1], f[i * 4 + 2], f[i * 4 + 3]]);
            buf.extend([s(0), s((a.ch - 1).min(1))]);
        }
        if let Some(r) = &mut a.rate { let mut out = Vec::new(); r.run(buf, &mut out); *buf = out; }
        let want = f32::from_bits(self.ctl.gain.load(Ordering::Relaxed));
        // in 10 ms from one loudness to the next, so nothing clicks
        let step = 1.0 / (RATE as f32 / 100.0);
        for f in buf.chunks_exact_mut(2) {
            self.gain += (want - self.gain).clamp(-step, step);
            f[0] *= self.gain;
            f[1] *= self.gain;
        }
        if !self.stopped() && !self.ctl.again.load(Ordering::SeqCst) { self.place.mixer.push(self.place.src, at, buf); }
    }

    fn play(&mut self, mut f: File) -> Result<(), String> {
        let (mut nv12, mut pcm) = (Vec::new(), Vec::new());
        // when the film's start is or was due; known with the first picture
        let mut t0: Option<i64> = None;
        let mut next: Option<Sample> = None;
        let (mut no_video, mut no_audio) = (f.video.is_none(), f.audio.is_none());
        // how far the film was read: end of the last picture, end of the sound
        let (mut seen, mut heard) = (0i64, 0i64);
        let mut shown_at = 0;
        while !self.stopped() {
            if self.ctl.again.swap(false, Ordering::SeqCst) {
                f.rewind()?;
                (t0, next, seen, heard) = (None, None, 0, 0);
                (no_video, no_audio) = (f.video.is_none(), f.audio.is_none());
            }
            if next.is_none() && !no_video {
                match f.read(VIDEO)? {
                    Some(s) => { seen = seen.max(s.0 + s.1.clamp(0, 10_000 * MS)); next = Some(s); }
                    None => no_video = true,
                }
            }
            let mut now = qpc_100ns();
            let start = *t0.get_or_insert_with(|| now - next.as_ref().map_or(0, |n| n.0.max(0)));
            if next.as_ref().is_some_and(|n| now - start - n.0 > LOST) {
                t0 = next.as_ref().map(|n| now - n.0);
                continue;
            }
            while !no_audio && start + heard < now + AHEAD && !self.stopped() {
                match f.read(AUDIO)? {
                    Some((ts, _, data)) => {
                        let mut a = f.audio.take().unwrap();
                        let n = (data.len() / (4 * a.ch)) as i64 * 10_000_000 / a.rate.as_ref().map_or(RATE as i64, |r| r.from());
                        self.sound(&mut a, start + ts, &data, &mut pcm);
                        f.audio = Some(a);
                        heard = heard.max(ts + n);
                    }
                    None => no_audio = true,
                }
                now = qpc_100ns();
            }
            if let Some((ts, _, data)) = next.take_if(|n| start + n.0 <= now) {
                // too late and there are more: only now and then one, until it has caught up
                if now - start - ts < 100 * MS || now - shown_at > 200 * MS {
                    if let Some(v) = f.video.take() { self.show(&v, &data, &mut nv12); f.video = Some(v); }
                    shown_at = now;
                }
                continue;
            }
            if next.is_none() && no_video && no_audio {
                let len = seen.max(heard);
                if len < 10 * MS { return Err("There is nothing to play in this file.".into()); }
                if self.ctl.looped.load(Ordering::Relaxed) {
                    // read on already now, so there is no gap
                    f.rewind()?;
                    (seen, heard) = (0, 0);
                    (no_video, no_audio) = (f.video.is_none(), f.audio.is_none());
                    t0 = Some(start + len);
                    continue;
                }
                if now >= start + len {
                    self.clear();
                    // over: wait until it is wanted again
                    while !self.stopped() && !self.ctl.again.load(Ordering::SeqCst) {
                        if self.ctl.looped.load(Ordering::Relaxed) { self.ctl.again.store(true, Ordering::SeqCst); }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    continue;
                }
            }
            let mut wait = 20 * MS;
            if let Some(n) = &next { wait = wait.min(start + n.0 - now); }
            std::thread::sleep(Duration::from_micros((wait / 10).max(500) as u64));
        }
        Ok(())
    }
}

// ---------- for the encoder test ----------

/// How a file played, for the report of the encoder test and the unit test.
#[derive(Debug, Default)]
#[allow(dead_code)] // only printed
pub struct Tried {
    pub error: Option<String>,
    pub chip: bool,
    pub pictures: u32,
    pub size: (u32, u32),
    pub hd: bool,
    /// From the start to the first picture, and the longest time between two (ms).
    pub first: u64,
    pub gap: u64,
    /// Pieces of sound that are loud, and all of them.
    pub loud: (u32, u32),
    /// The check's own films get bright here and loud at the same moment: the sound comes later by this (ms).
    pub late: Option<i64>,
    /// Eight fields in the lower half of the first picture, as red, green, blue.
    pub colours: Vec<[u8; 3]>,
}

fn rgb(f: &Shown, x: usize, y: usize) -> [u8; 3] {
    let (w, h) = (f.w as usize, f.h as usize);
    let at = |i: usize| f.nv12[i] as f32 / 255.0;
    let uv = w * h + y / 2 * w + (x & !1);
    let (l, u, v) = ((at(y * w + x) - 0.0625) * 1.164, at(uv) - 0.5, at(uv + 1) - 0.5);
    let k = if f.hd { [1.793, 0.213, 0.533, 2.112] } else { [1.596, 0.392, 0.813, 2.017] };
    [l + k[0] * v, l - k[1] * u - k[2] * v, l + k[3] * u].map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// Play a file for a while into nothing.
pub fn try_out(path: PathBuf, time: Duration) -> Tried {
    let mut t = Tried::default();
    let clock = Arc::new(Clock::new());
    clock.start(qpc_100ns());
    let mixer = Arc::new(Mixer::new(clock.clone(), 1));
    let Ok(ev) = (unsafe { CreateEventW(None, false, false, None) }) else { return t };
    let p = Player::start(path, (1920, 1080), mixer.clone(), 0, ev);
    p.set(true, 1.0);
    let now = || clock.rel(qpc_100ns()).unwrap_or(0);
    let (mut seq, mut last, mut pcm) = (0, 0, vec![Vec::new()]);
    let (mut bright, mut beep) = (None, None);
    while now() < time.as_nanos() as i64 / 100 {
        std::thread::sleep(Duration::from_millis(2));
        {
            let f = p.frame.lock().unwrap();
            if f.seq != seq && f.w > 0 {
                (seq, t.size, t.hd) = (f.seq, (f.w, f.h), f.hd);
                let at = now();
                if t.pictures == 0 {
                    t.first = (at / MS) as u64;
                    t.colours = (0..8).map(|i| rgb(&f, (f.w * (i * 2 + 1) / 16) as usize, f.h as usize * 3 / 4)).collect();
                } else { t.gap = t.gap.max(((at - last) / MS) as u64); }
                t.pictures += 1;
                last = at;
                if bright.is_none() && f.nv12[f.w as usize * (f.h as usize / 4) + f.w as usize * 19 / 32] > 128 { bright = Some(at); }
            }
        }
        let until = frames_for(now()) - 4_800;
        if until - mixer.emitted() >= 480 && let Some(from) = mixer.pull(until, &mut pcm) {
            let i = pcm[0].iter().position(|s| s.abs() > 0.05);
            t.loud.0 += i.is_some() as u32;
            t.loud.1 += 1;
            if beep.is_none() && let Some(i) = i { beep = Some(frames_to_100ns(from + i as i64 / 2)); }
        }
    }
    t.late = bright.zip(beep).map(|(a, b)| (b - a) / MS);
    t.error = p.error.lock().unwrap().clone();
    t.chip = p.ctl.chip.load(Ordering::Relaxed);
    if let Some(h) = p.stop() { let _ = h.join(); }
    unsafe { let _ = CloseHandle(ev); }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit() {
        assert_eq!(fit((3840, 2160), (1920, 1080)), (1920, 1080));
        assert_eq!(fit((1080, 1920), (1920, 1080)), (608, 1080));
        assert_eq!(fit((640, 361), (1920, 1080)), (640, 362));
    }

    /// The part that is meant to be seen, turned the way it was filmed.
    #[test]
    fn pictures_stand_upright() {
        // 4 x 2 in rows of 6, with a line too many below
        let y = [1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9];
        let uv = [10, 11, 12, 13, 0, 0, 9, 9, 9, 9, 9, 9];
        let src: Vec<u8> = y.iter().chain(&uv).copied().collect();
        let mut out = Vec::new();
        let mut go = |turn| { let s = upright(&src, (4, 4), 6, (4, 2), turn, &mut out).unwrap(); (s, out.clone()) };
        assert_eq!(go(0), ((4, 2), vec![1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13]));
        assert_eq!(go(1), ((2, 4), vec![5, 1, 6, 2, 7, 3, 8, 4, 10, 11, 12, 13]));
        assert_eq!(go(2), ((4, 2), vec![8, 7, 6, 5, 4, 3, 2, 1, 12, 13, 10, 11]));
        assert_eq!(go(3), ((2, 4), vec![4, 8, 3, 7, 2, 6, 1, 5, 12, 13, 10, 11]));
        assert!(upright(&src[..20], (4, 4), 6, (4, 2), 0, &mut out).is_none());
    }

    /// Plays the file in RECORD_TEST_VIDEO for a while (nothing without it).
    #[test]
    fn plays_a_file() {
        let Some(path) = std::env::var_os("RECORD_TEST_VIDEO") else { return };
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL); }
        println!("{:#?}", try_out(path.into(), Duration::from_millis(5500)));
    }
}
