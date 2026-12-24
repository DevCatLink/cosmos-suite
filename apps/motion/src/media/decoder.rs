//! Hardware video decoding: Media Foundation source reader bound to our D3D11 device.
//! Frames are decoded by the Snapdragon video engine into GPU textures and copied GPU->GPU only.
//! A small LRU pool keeps decoders for the clips around the playhead (RAM light).

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, Interface};

use super::probe::{self, ALL_STREAMS, VIDEO_STREAM};

/// Decoders kept alive (each holds hardware surfaces). A frame that shows more videos than this
/// at once keeps all of its own: closing one of them would mean reopening it for every frame.
const MAX_DECODERS: usize = 6;
/// Wait this long before a decoder that reported an error is opened again.
const RETRY: Duration = Duration::from_secs(1);

pub struct Frame<'a> { pub srv: &'a ID3D11ShaderResourceView, pub uv: [f32; 2] }

struct VideoDecoder {
    reader: IMFSourceReader,
    tex: Option<ID3D11Texture2D>,
    srv: Option<ID3D11ShaderResourceView>,
    tex_desc: (u32, u32, DXGI_FORMAT),
    /// Stored size; `frame_w` x `frame_h` of it is the picture.
    full: (u32, u32),
    frame_w: u32,
    frame_h: u32,
    cur: (f64, f64),
    /// Read already, but it begins later than what was asked for: the next one to use.
    next: Option<(IMFSample, (f64, f64))>,
    eof: bool,
    /// When reading failed (damaged file, or the video engine went away in standby).
    failed: Option<Instant>,
    last_used: Instant,
    frame_dur: f64,
    /// The file's frame rate is wrong, and so are the lengths of its pictures.
    wrong_rate: bool,
    /// Current frame is the keyframe shown while scrubbing, not the exact frame.
    approx: bool,
    chasing: bool,
    path: std::path::PathBuf,
}

/// `VideoDecoder::cur` while no frame is held.
const NO_FRAME: (f64, f64) = (-1.0, -1.0);

impl VideoDecoder {
    fn seek(&mut self, t: f64) {
        unsafe {
            let _ = self.reader.Flush(VIDEO_STREAM);
            let _ = self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((t * 1e7) as i64));
        }
        self.next = None;
        self.eof = false;
        self.cur = NO_FRAME;
    }
}

/// The video processor behind the reader fits the pictures to the frame rate the file claims: with a
/// wrong one (MKV from ffmpeg: half) every second picture is missing. Tell it to pass on all of them.
fn keep_every_picture(reader: &IMFSourceReader) {
    let Ok(ex) = reader.cast::<IMFSourceReaderEx>() else { return };
    for i in 0.. {
        let mut t = None;
        if unsafe { ex.GetTransformForStream(VIDEO_STREAM, i, None, &mut t) }.is_err() { break; }
        if let Some(a) = t.and_then(|t| unsafe { t.GetAttributes() }.ok()) { let _ = unsafe { a.SetUINT32(&MF_XVP_DISABLE_FRC, 1) }; }
    }
}

/// Start and length of a picture in a file with a wrong frame rate. Such files also round their times
/// to milliseconds: take the exact time of the picture that is meant.
/// A picture shorter than `frame` belongs to a film with a changing frame rate: there is no grid then.
fn on_grid(st: f64, dur: f64, frame: f64) -> (f64, f64) {
    if dur > 0.0 && dur < frame * 0.9 { return (st, dur); }
    let exact = (st / frame).round() * frame;
    (if (st - exact).abs() <= 1.1e-3 { exact } else { st }, frame)
}

pub struct DecoderPool {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    manager: Option<IMFDXGIDeviceManager>,
    decoders: HashMap<i64, (usize, VideoDecoder)>,
    pub hardware: bool,
    /// Set when a decoder hasn't reached its target frame yet (call again next UI frame).
    pub incomplete: bool,
    /// Decode deadline for the current render (None = decode exactly, e.g. export).
    /// Shared by every decoder in one render so several tracks can't add up to a stall.
    deadline: Option<Instant>,
    /// Start of the current render: decoders used since then belong to it.
    began: Instant,
}

impl DecoderPool {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Self {
        let mut manager = None;
        unsafe {
            let mut token = 0u32;
            let mut m = None;
            if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok() {
                if let Some(m) = m {
                    if m.ResetDevice(device, token).is_ok() { manager = Some(m); }
                }
            }
        }
        DecoderPool { device: device.clone(), ctx: ctx.clone(), hardware: manager.is_some(), manager, decoders: HashMap::new(), incomplete: false, deadline: None, began: Instant::now() }
    }

    /// Call before rendering a frame (see `deadline`).
    pub fn begin(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
        self.incomplete = false;
        self.began = Instant::now();
    }

    fn open(&self, path: &Path, (fps, wrong_rate): (f64, bool)) -> Option<VideoDecoder> {
        unsafe {
            let a = probe::attrs(4).ok()?;
            if let Some(m) = &self.manager {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m).ok()?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).ok()?;
                a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).ok()?;
            } else {
                a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).ok()?;
            }
            // fewer frames buffered inside the decoder = faster seeks while scrubbing
            let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
            let reader = probe::open_reader(path, Some(&a)).ok()?;
            reader.SetStreamSelection(ALL_STREAMS, false).ok()?;
            reader.SetStreamSelection(VIDEO_STREAM, true).ok()?;
            let mt = MFCreateMediaType().ok()?;
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
            let mut ok = false;
            for sub in [MFVideoFormat_ARGB32, MFVideoFormat_RGB32] {
                mt.SetGUID(&MF_MT_SUBTYPE, &sub).ok()?;
                if reader.SetCurrentMediaType(VIDEO_STREAM, None, &mt).is_ok() { ok = true; break; }
            }
            if !ok { return None; }
            keep_every_picture(&reader);
            let cur = reader.GetCurrentMediaType(VIDEO_STREAM).ok()?;
            let (full, shown) = probe::sizes(&cur).ok()?;
            Some(VideoDecoder {
                reader, tex: None, srv: None, tex_desc: (0, 0, DXGI_FORMAT_UNKNOWN),
                full, frame_w: shown.0, frame_h: shown.1,
                cur: NO_FRAME, next: None, eof: false, failed: None, last_used: Instant::now(), frame_dur: 1.0 / fps.max(1.0), wrong_rate, approx: false, chasing: false, path: path.to_path_buf(),
            })
        }
    }

    /// The DXGI device manager for the shared device (lets the encoder read our textures directly).
    pub fn manager(&self) -> Option<&IMFDXGIDeviceManager> { self.manager.as_ref() }

    /// Frame of `media` at source time `t` for decoder `slot` (one per place a video layer is used).
    /// `fast`: while scrubbing, show the keyframe at/before `t` right away instead of decoding up to `t`.
    /// `rate`: frames a second, and whether the file itself says something else.
    pub fn frame(&mut self, slot: i64, media: usize, path: &Path, rate: (f64, bool), t: f64, fast: bool) -> Option<Frame<'_>> {
        let t = t.max(0.0);
        let needs_new = match self.decoders.get(&slot) {
            Some((m, d)) => *m != media || d.path != path || (d.failed.is_some_and(|f| f.elapsed() > RETRY) && !(d.cur.0 >= 0.0 && t >= d.cur.0)),
            None => true,
        };
        if needs_new {
            if self.decoders.len() >= MAX_DECODERS {
                if let Some((&old, _)) = self.decoders.iter().filter(|(_, (_, d))| d.last_used < self.began).min_by_key(|(_, (_, d))| d.last_used) {
                    self.decoders.remove(&old);
                }
            }
            self.decoders.remove(&slot);
            let d = self.open(path, rate)?;
            self.decoders.insert(slot, (media, d));
        }
        let (device, ctx, deadline) = (self.device.clone(), self.ctx.clone(), self.deadline);
        let mut incomplete = false;
        let (_, d) = self.decoders.get_mut(&slot)?;
        d.last_used = Instant::now();
        // (a layer that starts at an odd time asks for 0.1999999 and means 0.2: that is the next frame)
        let have = d.srv.is_some() && t >= d.cur.0 - 1e-4 && t < d.cur.1 - 1e-4 && !d.approx;
        // a fast (keyframe) frame is good enough while scrubbing if it's close
        let close_enough = fast && d.srv.is_some() && d.approx && (t - d.cur.0).abs() < 0.5;
        if !have && !close_enough && d.failed.is_none() && !(d.eof && t >= d.cur.0) {
            // hop forward (up to 2 s): keep decoding, it's cheaper than a seek; otherwise seek
            // continuing an unfinished decode (d.chasing) also counts as a forward hop
            let hop = if d.chasing { 30.0 } else { 2.0 };
            let forward = (d.chasing || !d.approx) && d.cur.1 >= 0.0 && t >= d.cur.1 - 1e-4 && t < d.cur.1 + hop;
            if !forward { d.seek(t); }
            if fast && !forward {
                d.approx = true;
                Self::decode_until(&device, &ctx, d, -1.0, None);
            } else {
                // decode toward t in small steps so the UI never stalls on long GOPs
                let mut reached = Self::decode_until(&device, &ctx, d, t, deadline);
                // the picture ends before `t` and the seek landed behind it: hold its last frame
                let mut back = 2.0;
                while reached && d.eof && d.cur == NO_FRAME && d.failed.is_none() && back < t * 2.0 {
                    d.seek((t - back).max(0.0));
                    // (an unfinished decode is only continued within `hop`)
                    reached = Self::decode_until(&device, &ctx, d, t, if back < 30.0 { deadline } else { None });
                    back *= 2.0;
                }
                d.approx = !reached;
                d.chasing = !reached;
                incomplete = !reached;
            }
        }
        if incomplete { self.incomplete = true; }
        let (_, d) = self.decoders.get_mut(&slot)?;
        let srv = d.srv.as_ref()?;
        let uv = [d.frame_w as f32 / d.tex_desc.0.max(1) as f32, d.frame_h as f32 / d.tex_desc.1.max(1) as f32];
        Some(Frame { srv, uv: [uv[0].min(1.0), uv[1].min(1.0)] })
    }

    /// Decode until the frame covering `t` (t < 0: the first frame). Returns false if the budget ran out.
    fn decode_until(device: &ID3D11Device, ctx: &ID3D11DeviceContext, d: &mut VideoDecoder, t: f64, deadline: Option<Instant>) -> bool {
        let mut last: Option<IMFSample> = None;
        let mut last_ts = (0.0, 0.0);
        let mut empty = 0;
        loop {
            // always decode at least one sample, then stop at the deadline
            if (last.is_some() || empty > 0) && deadline.is_some_and(|dl| Instant::now() >= dl) {
                if let Some(s) = last.take() { Self::store(device, ctx, d, &s); d.cur = last_ts; }
                return false;
            }
            let (sample, (st, end)) = if let Some(n) = d.next.take() { n } else {
                let mut flags = 0u32;
                let mut ts = 0i64;
                let mut sample = None;
                let r = unsafe { d.reader.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)) };
                // an error can also come as a flag only, with a successful call and no sample
                let failed = r.is_err() || flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 || empty > 1000;
                if failed { d.failed = Some(Instant::now()); }
                if failed || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    // the picture ends before `t` (longer audio track): hold the last frame
                    if let Some(s) = last.take() { Self::store(device, ctx, d, &s); d.cur = last_ts; }
                    d.eof = true;
                    return true;
                }
                let Some(sample) = sample else { empty += 1; continue };
                empty = 0;
                let st = ts as f64 / 1e7;
                let dur = unsafe { sample.GetSampleDuration().map(|x| x as f64 / 1e7).unwrap_or(d.frame_dur) };
                let (st, dur) = if d.wrong_rate { on_grid(st, dur, d.frame_dur) } else { (st, if dur > 0.0 { dur } else { d.frame_dur }) };
                (sample, (st, st + dur))
            };
            // A gap in the film (changing frame rate): the picture before it stays on until this one begins.
            if t >= 0.0 && st > t + 2e-3 && (last.is_some() || d.cur != NO_FRAME) {
                if let Some(s) = last.take() { Self::store(device, ctx, d, &s); d.cur = last_ts; }
                d.cur.1 = st;
                d.next = Some((sample, (st, end)));
                return true;
            }
            // Only the frame we need is uploaded; earlier frames are skipped without copies,
            // except the last one of an exhausted budget (so the viewer shows progress).
            if end > t + 1e-4 || st >= t {
                Self::store(device, ctx, d, &sample);
                d.cur = (st, end);
                return true;
            }
            last = Some(sample);
            last_ts = (st, end);
        }
    }

    fn store(device: &ID3D11Device, ctx: &ID3D11DeviceContext, d: &mut VideoDecoder, sample: &IMFSample) {
        unsafe {
            let Ok(buf) = sample.GetBufferByIndex(0) else { return };
            if let Ok(dx) = buf.cast::<IMFDXGIBuffer>() {
                let mut raw = std::ptr::null_mut();
                if dx.GetResource(&ID3D11Texture2D::IID, &mut raw).is_ok() {
                    let src = ID3D11Texture2D::from_raw(raw);
                    let sub = dx.GetSubresourceIndex().unwrap_or(0);
                    let mut sd = D3D11_TEXTURE2D_DESC::default();
                    src.GetDesc(&mut sd);
                    Self::ensure_tex(device, d, sd.Width, sd.Height, sd.Format);
                    if let Some(dst) = &d.tex {
                        ctx.CopySubresourceRegion(dst, 0, 0, 0, 0, &src, sub, None);
                    }
                    return;
                }
            }
            // CPU fallback (software decode): upload once
            let (w, h) = d.full;
            Self::ensure_tex(device, d, w, h, DXGI_FORMAT_B8G8R8A8_UNORM);
            if let Ok(cb) = sample.ConvertToContiguousBuffer() {
                if let Some((ptr, pitch)) = probe::lock_2d(&cb) {
                    let pitch = if pitch == 0 { (w * 4) as isize } else { pitch };
                    if let Some(dst) = &d.tex {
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
    }

    fn ensure_tex(device: &ID3D11Device, d: &mut VideoDecoder, w: u32, h: u32, fmt: DXGI_FORMAT) {
        if d.tex.is_some() && d.tex_desc == (w, h, fmt) { return; }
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
            d.tex_desc = (w, h, fmt);
        }
    }

    /// Drop decoders not used for a while (frees hardware surfaces and RAM).
    pub fn gc(&mut self, max_idle_secs: f64) {
        let now = Instant::now();
        self.decoders.retain(|_, (_, d)| now.duration_since(d.last_used).as_secs_f64() < max_idle_secs);
    }

    pub fn clear(&mut self) { self.decoders.clear(); }
    pub fn is_empty(&self) -> bool { self.decoders.is_empty() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_times_mean_the_exact_ones() {
        for fps in [24000.0 / 1001.0, 25.0, 30.0, 60.0] {
            for i in 0..5000 {
                let (st, dur) = on_grid((i as f64 / fps * 1000.0).round() / 1000.0, 2.0 / fps, 1.0 / fps);
                assert!((st - i as f64 / fps).abs() < 1e-9 && dur == 1.0 / fps, "{fps} {i}");
            }
        }
        assert_eq!(on_grid(0.05, 0.0, 1.0 / 30.0).0, 0.05); // between two: as it is
        assert_eq!(on_grid(0.1, 0.033, 0.0497), (0.1, 0.033)); // changing frame rate
    }
}
