//! Media Foundation / WIC helpers that run on the import worker thread:
//! probing, thumbnails, still images and audio decoding into the on-disk PCM cache.

use std::io::Write;
use std::path::Path;

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Result};

pub const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub const AUDIO_STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
pub const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
pub const SAMPLE_RATE: u32 = 48_000;
/// Waveform peaks per second (1 byte each: tiny, stays in RAM).
pub const PEAKS_PER_SEC: usize = 100;

#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub duration: f64,
    pub has_video: bool,
    pub has_audio: bool,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub rotation: u32, // quarter turns clockwise needed to display upright
    /// Film time minus the reader's time for pictures (see mp4.rs); the sound's is applied while decoding.
    pub shift: f64,
    /// The reader's time of the first picture.
    pub first: f64,
}

pub fn attrs(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    Ok(a.unwrap())
}

pub fn open_reader(path: &Path, a: Option<&IMFAttributes>) -> Result<IMFSourceReader> {
    unsafe { MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), a) }
}

pub fn probe(path: &Path) -> Result<Probe> {
    let r = open_reader(path, None)?;
    let mut p = Probe::default();
    unsafe {
        if let Ok(pv) = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) {
            p.duration = u64::try_from(&pv).unwrap_or(0) as f64 / 1e7;
        }
        if let Ok(t) = r.GetNativeMediaType(VIDEO_STREAM, 0) {
            p.has_video = true;
            if let Ok(fs) = t.GetUINT64(&MF_MT_FRAME_SIZE) { p.w = (fs >> 32) as u32; p.h = fs as u32; }
            // coded sizes are multiples of 8 or 16: 1080 lines can come as 1088
            if let Some((w, h)) = visible(&t).filter(|v| v.0 <= p.w && v.1 <= p.h) { (p.w, p.h) = (w, h); }
            if let Ok(fr) = t.GetUINT64(&MF_MT_FRAME_RATE) {
                let (n, d) = ((fr >> 32) as f64, (fr as u32) as f64);
                if d > 0.0 { p.fps = n / d; }
            }
            if let Ok(rot) = t.GetUINT32(&MF_MT_VIDEO_ROTATION) { p.rotation = (rot / 90) % 4; }
        }
        p.has_audio = r.GetNativeMediaType(AUDIO_STREAM, 0).is_ok();
    }
    if p.has_video {
        let start = super::mp4::starts_of(path).video;
        let times = picture_times(&r, if start.is_none() || !(1.0..=240.0).contains(&p.fps) { 40 } else { 1 }).unwrap_or_default();
        p.first = times.first().copied().unwrap_or(0.0);
        p.shift = start.map_or(0.0, |s| s - p.first);
        p.fps = real_fps(p.fps, times);
    }
    if p.fps <= 0.0 { p.fps = 30.0; }
    Ok(p)
}

/// The part of the coded picture that is meant to be seen.
pub fn visible(t: &IMFMediaType) -> Option<(u32, u32)> {
    let mut b = [0u8; 16]; // MFVideoArea: offsets (4 + 4 bytes), width, height
    unsafe { t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut b, None).ok()? };
    let v = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (v(8) > 0 && v(12) > 0).then_some((v(8) as u32, v(12) as u32))
}

/// Times of the first `n` pictures as stored (not decoded, so this costs next to nothing).
fn picture_times(r: &IMFSourceReader, n: usize) -> Result<Vec<f64>> {
    let mut out = Vec::new();
    unsafe {
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(VIDEO_STREAM, true)?;
        let native = r.GetNativeMediaType(VIDEO_STREAM, 0)?;
        r.SetCurrentMediaType(VIDEO_STREAM, None, &native)?;
        for _ in 0..n + 10 {
            let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
            r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
            if s.is_some() { out.push(ts as f64 / 1e7); }
            if out.len() >= n || flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 { break; }
        }
    }
    Ok(out)
}

/// Some files give half their frame rate (MKV from ffmpeg) or their clock (1000) instead: look at
/// the pictures' own times then.
fn real_fps(told: f64, mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    let mut gaps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).filter(|g| *g > 1e-4).collect();
    if gaps.len() < 8 { return told; }
    gaps.sort_by(f64::total_cmp);
    let seen = 1.0 / gaps[gaps.len() / 2];
    let usual = |f: f64, tolerance: f64| crate::ui::FRAME_RATES.into_iter().chain([120.0, 240.0]).map(|u| (u, (f / u - 1.0).abs())).filter(|x| x.1 < tolerance)
        .min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
    if (seen / told - 2.0).abs() < 0.12 { return usual(told * 2.0, 1e-4).unwrap_or(told * 2.0); }
    // a changing frame rate: compare the averages
    let average = gaps.len() as f64 / (times[times.len() - 1] - times[0]);
    if (average / told - 2.0).abs() < 0.12 { return told * 2.0; }
    if (1.0..=240.0).contains(&told) { return told; }
    usual(seen, 0.04).unwrap_or(seen.clamp(1.0, 240.0))
}

/// Does the file claim another frame rate than its pictures have (`fps`, see `real_fps`)?
pub fn wrong_rate(native: &IMFMediaType, fps: f64) -> bool {
    #[cfg(feature = "selftest")]
    if std::env::var_os("GX_OLD_RATE").is_some() { return false; }
    let Ok(r) = (unsafe { native.GetUINT64(&MF_MT_FRAME_RATE) }) else { return false };
    let told = (r >> 32) as f64 / (r as u32).max(1) as f64;
    told > 0.0 && (told / fps - 1.0).abs() > 0.01
}

/// The video processor behind a reader fits the pictures to the frame rate the file claims. With a wrong
/// one (MKV from ffmpeg: half) every second picture could go missing: let it pass on all of them.
pub fn keep_every_picture(reader: &IMFSourceReader) {
    #[cfg(feature = "selftest")]
    if std::env::var_os("GX_OLD_RATE").is_some() { return; }
    let Ok(ex) = windows::core::Interface::cast::<IMFSourceReaderEx>(reader) else { return };
    for i in 0..16 {
        let mut t = None;
        if unsafe { ex.GetTransformForStream(VIDEO_STREAM, i, None, &mut t) }.is_err() { break; }
        if let Some(a) = t.and_then(|t| unsafe { t.GetAttributes() }.ok()) { let _ = unsafe { a.SetUINT32(&MF_XVP_DISABLE_FRC, 1) }; }
    }
}

/// Start and length of a picture in a file with a wrong frame rate: its lengths are wrong too, and such
/// files round their times to milliseconds. Takes the exact time of the picture that is meant.
/// A picture shorter than `frame` belongs to a film with a changing frame rate: there is no grid then.
pub fn on_grid(st: f64, dur: f64, frame: f64) -> (f64, f64) {
    if dur > 0.0 && dur < frame * 0.9 { return (st, dur); }
    let exact = (st / frame).round() * frame;
    (if (st - exact).abs() <= 1.1e-3 { exact } else { st }, frame)
}

/// Grab one frame on the CPU and shrink it to an RGBA thumbnail (rotation applied).
pub fn thumbnail(path: &Path, p: &Probe, max_w: u32) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let a = attrs(1).ok()?;
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).ok()?;
        let r = open_reader(path, Some(&a)).ok()?;
        r.SetStreamSelection(ALL_STREAMS, false).ok()?;
        r.SetStreamSelection(VIDEO_STREAM, true).ok()?;
        let mt = MFCreateMediaType().ok()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).ok()?;
        r.SetCurrentMediaType(VIDEO_STREAM, None, &mt).ok()?;
        let cur = r.GetCurrentMediaType(VIDEO_STREAM).ok()?;
        let fs = cur.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
        let (w, h) = ((fs >> 32) as u32, fs as u32);
        let t = (p.duration * 0.1).min(1.0);
        let _ = r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((t * 1e7) as i64));
        for _ in 0..30 {
            let mut flags = 0u32;
            let mut sample = None;
            r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), None, Some(&mut sample)).ok()?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { return None; }
            let Some(sample) = sample else { continue };
            let buf = sample.ConvertToContiguousBuffer().ok()?;
            let (ptr, pitch) = lock_2d(&buf)?;
            let out = shrink_bgrx(ptr, pitch, w, h, max_w, p.rotation);
            unlock_2d(&buf);
            return Some(out);
        }
        None
    }
}

/// Lock a buffer for reading; returns pointer to the top row and its (possibly negative) pitch.
pub unsafe fn lock_2d(buf: &IMFMediaBuffer) -> Option<(*const u8, isize)> {
    unsafe {
        if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer>(buf) {
            let mut p = std::ptr::null_mut();
            let mut pitch = 0i32;
            if b2.Lock2D(&mut p, &mut pitch).is_ok() { return Some((p as *const u8, pitch as isize)); }
        }
        let mut p = std::ptr::null_mut();
        buf.Lock(&mut p, None, None).ok()?;
        Some((p as *const u8, 0))
    }
}

pub unsafe fn unlock_2d(buf: &IMFMediaBuffer) {
    unsafe {
        if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer>(buf)
            && b2.Unlock2D().is_ok() { return; }
        let _ = buf.Unlock();
    }
}

/// Box-free nearest downscale of a BGRX image into RGBA with rotation (quarter turns clockwise).
fn shrink_bgrx(src: *const u8, pitch: isize, w: u32, h: u32, max_w: u32, rot: u32) -> (Vec<u8>, u32, u32) {
    let pitch = if pitch == 0 { (w * 4) as isize } else { pitch };
    let (dw0, dh0) = if rot % 2 == 1 { (h, w) } else { (w, h) };
    let scale = (max_w as f32 / dw0 as f32).min(1.0);
    let (ow, oh) = (((dw0 as f32 * scale) as u32).max(1), ((dh0 as f32 * scale) as u32).max(1));
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for y in 0..oh {
        for x in 0..ow {
            // display coords -> source coords
            let (dx, dy) = ((x as f32 + 0.5) / ow as f32, (y as f32 + 0.5) / oh as f32);
            let (sx, sy) = match rot { 1 => (dy, 1.0 - dx), 2 => (1.0 - dx, 1.0 - dy), 3 => (1.0 - dy, dx), _ => (dx, dy) };
            let (px, py) = (((sx * w as f32) as u32).min(w - 1), ((sy * h as f32) as u32).min(h - 1));
            unsafe {
                let s = src.offset(py as isize * pitch + px as isize * 4);
                let o = ((y * ow + x) * 4) as usize;
                out[o] = *s.add(2);
                out[o + 1] = *s.add(1);
                out[o + 2] = *s;
                out[o + 3] = 255;
            }
        }
    }
    (out, ow, oh)
}

/// Decode a still image with WIC into premultiplied BGRA, limited to `max_dim`. Also returns EXIF rotation.
pub fn load_image(path: &Path, max_dim: u32) -> Result<(Vec<u8>, u32, u32, u32)> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let dec = f.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None,
            windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let mut rot = 0u32;
        if let Ok(q) = frame.GetMetadataQueryReader() {
            let mut pv = PROPVARIANT::default();
            if q.GetMetadataByName(&HSTRING::from("/app1/ifd/{ushort=274}"), &mut pv).is_ok() {
                rot = match u16::try_from(&pv).unwrap_or(1) { 6 => 1, 3 => 2, 8 => 3, _ => 0 };
            }
        }
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let s = (max_dim as f32 / w.max(h) as f32).min(1.0);
        let (tw, th) = (((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1));
        let scaler = f.CreateBitmapScaler()?;
        scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)?;
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut px = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut px)?;
        Ok((px, tw, th, rot))
    }
}

pub fn bgra_thumb(px: &[u8], w: u32, h: u32, rot: u32, max_w: u32) -> (Vec<u8>, u32, u32) {
    shrink_bgrx(px.as_ptr(), (w * 4) as isize, w, h, max_w, rot)
}

/// Decode all audio to 48 kHz stereo i16 into `cache` (a file), returning the waveform peaks.
/// Memory stays flat: samples stream to disk and are memory-mapped later. Stops when `wanted` says no.
pub fn decode_audio(path: &Path, cache: &Path, wanted: impl Fn() -> bool) -> Result<Vec<u8>> {
    let part = cache.with_extension(format!("{}.part", super::part_tag()));
    let r = decode_audio_to(path, &part, &wanted).and_then(|peaks| {
        super::keep_part(&part, cache)?;
        std::fs::write(cache.with_extension("peaks"), &peaks)?;
        Ok(peaks)
    });
    // a full disk or a closed project must not leave half a file behind
    if r.is_err() { let _ = std::fs::remove_file(&part); }
    r
}

fn decode_audio_to(path: &Path, part: &Path, wanted: &impl Fn() -> bool) -> Result<Vec<u8>> {
    unsafe {
        let r = open_reader(path, None)?;
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(AUDIO_STREAM, true)?;
        let mt = MFCreateMediaType()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
        mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        mt.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        mt.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SAMPLE_RATE * 4)?;
        let direct = r.SetCurrentMediaType(AUDIO_STREAM, None, &mt).is_ok();
        let (src_rate, src_ch) = if direct {
            (SAMPLE_RATE, 2u32)
        } else {
            // fall back to native PCM and convert ourselves
            let mt2 = MFCreateMediaType()?;
            mt2.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            mt2.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            mt2.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            r.SetCurrentMediaType(AUDIO_STREAM, None, &mt2)?;
            let cur = r.GetCurrentMediaType(AUDIO_STREAM)?;
            (cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1))
        };
        if let Some(dir) = part.parent() { let _ = std::fs::create_dir_all(dir); }
        let film_start = super::mp4::starts_of(path).audio.or_else(|| super::mp3::start(path));
        let mut shift = None; // film time minus the reader's time, known with the first sound
        let longest = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok()).unwrap_or(0) as f64 / 1e7 + 5.0;
        let mut written = 0i64;
        let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(part)?);
        let mut peaks: Vec<u8> = Vec::new();
        let per_peak = (SAMPLE_RATE as usize) / PEAKS_PER_SEC;
        let (mut peak_acc, mut peak_n) = (0u16, 0usize);
        let mut frame_buf: Vec<i16> = Vec::with_capacity(1 << 16);
        let mut resample_pos = 0.0f64;
        let step = src_rate as f64 / SAMPLE_RATE as f64;
        let mut carry: Vec<[i16; 2]> = Vec::new();
        loop {
            if !wanted() { return Err(E_ABORT.into()); }
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample = None;
            if r.ReadSample(AUDIO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)).is_err() { break; }
            if let Some(s) = sample {
                let buf = s.ConvertToContiguousBuffer()?;
                let mut p = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&mut p, None, Some(&mut len))?;
                let data = std::slice::from_raw_parts(p as *const i16, len as usize / 2);
                frame_buf.clear();
                if direct {
                    frame_buf.extend_from_slice(data);
                } else {
                    // down/up-mix to stereo, then linear resample to 48 kHz
                    for fr in data.chunks_exact(src_ch as usize) {
                        let l = fr[0];
                        let rr = if src_ch > 1 { fr[1] } else { fr[0] };
                        carry.push([l, rr]);
                    }
                    while resample_pos + 1.0 < carry.len() as f64 {
                        let i = resample_pos as usize;
                        let f = (resample_pos - i as f64) as f32;
                        for c in 0..2 {
                            let a = carry[i][c] as f32;
                            let b = carry[i + 1][c] as f32;
                            frame_buf.push((a + (b - a) * f) as i16);
                        }
                        resample_pos += step;
                    }
                    let used = resample_pos as usize;
                    carry.drain(..used.min(carry.len()));
                    resample_pos -= used as f64;
                }
                let _ = buf.Unlock();
                // put it where the film has it: skip what lies before the start, silence for what is missing
                let ts = ts as f64 / 1e7;
                let at = ts + *shift.get_or_insert_with(|| film_start.map_or(0.0, |s| s - ts));
                match place(at, written, frame_buf.len() / 2, longest) {
                    Place::Skip(n) => { frame_buf.drain(..n * 2); }
                    Place::Pad(mut n) => {
                        written += n as i64;
                        peaks.resize(peaks.len() + (peak_n + n) / per_peak, 0); // (the sound right before a gap may lose its last peak)
                        peak_n = (peak_n + n) % per_peak;
                        let zeros = [0u8; 4096];
                        while n > 0 { let k = n.min(1024); out.write_all(&zeros[..k * 4])?; n -= k; }
                    }
                    Place::Keep => {}
                }
                written += (frame_buf.len() / 2) as i64;
                for fr in frame_buf.chunks_exact(2) {
                    let m = fr[0].unsigned_abs().max(fr[1].unsigned_abs());
                    peak_acc = peak_acc.max(m);
                    peak_n += 1;
                    if peak_n == per_peak {
                        peaks.push(((peak_acc as u32 * 255) / 32768).min(255) as u8);
                        peak_acc = 0;
                        peak_n = 0;
                    }
                }
                let bytes = std::slice::from_raw_parts(frame_buf.as_ptr() as *const u8, frame_buf.len() * 2);
                out.write_all(bytes)?;
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 { break; }
        }
        out.flush()?;
        Ok(peaks)
    }
}

#[derive(Debug, PartialEq)]
enum Place { Keep, Skip(usize), Pad(usize) }

/// Where a block of `len` frames that belongs at film time `at` goes after `written` frames. Only
/// clear gaps count: stored times are often rounded to milliseconds.
fn place(at: f64, written: i64, len: usize, longest: f64) -> Place {
    if at.is_nan() || at >= longest { return Place::Keep; }
    let late = (at * SAMPLE_RATE as f64).round() as i64 - written;
    if written == 0 && late < 0 { return Place::Skip(((-late) as usize).min(len)); }
    if (written == 0 && late > 0) || late > SAMPLE_RATE as i64 * 15 / 1000 { return Place::Pad(late as usize); }
    Place::Keep
}

/// Filmstrip thumbnails for the timeline. Uses a private D3D11 device so the video engine
/// decodes and scales on the GPU; only tiny frames come back to the CPU. Seeks are keyframe-only.
pub struct StripDecoder { _device: Option<windows::Win32::Graphics::Direct3D11::ID3D11Device>, manager: Option<IMFDXGIDeviceManager> }

impl StripDecoder {
    pub fn new() -> Self {
        use windows::Win32::Graphics::Direct3D::*;
        use windows::Win32::Graphics::Direct3D11::*;
        unsafe {
            let mut dev = None;
            let ok = D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).is_ok();
            let mut manager = None;
            if ok
                && let Some(d) = &dev {
                    if let Ok(mt) = windows::core::Interface::cast::<ID3D11Multithread>(d) { let _ = mt.SetMultithreadProtected(true); }
                    let mut token = 0u32;
                    let mut m = None;
                    if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok()
                        && let Some(m) = m && m.ResetDevice(d, token).is_ok() { manager = Some(m); }
                }
            StripDecoder { _device: dev, manager }
        }
    }

    pub fn manager(&self) -> Option<&IMFDXGIDeviceManager> { self.manager.as_ref() }

    /// Calls `emit` with batches of (time, rgba, w, h) until it returns false. `shift`: film time minus this file's.
    #[allow(clippy::type_complexity)]
    pub fn run(&self, path: &Path, p: &Probe, shift: f64, height: u32, mut emit: impl FnMut(Vec<(f64, Vec<u8>, u32, u32)>) -> bool) {
        if !p.has_video || p.duration <= 0.0 || p.w == 0 { return; }
        let count = ((p.duration / 2.0).ceil() as usize).clamp(1, 60);
        let step = p.duration / count as f64;
        unsafe {
            let Ok(a) = attrs(4) else { return };
            if let Some(m) = &self.manager {
                let _ = a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m);
                let _ = a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                let _ = a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1);
            } else {
                let _ = a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
            }
            let Ok(r) = open_reader(path, Some(&a)) else { return };
            let _ = r.SetStreamSelection(ALL_STREAMS, false);
            let _ = r.SetStreamSelection(VIDEO_STREAM, true);
            // ask the video processor to scale down on the GPU (source orientation)
            let (sw, sh) = (p.w, p.h);
            let th = if p.rotation % 2 == 1 { (height as f32 * sh as f32 / sw as f32) as u32 } else { height };
            let tw = ((th as f32 * sw as f32 / sh as f32) as u32 + 1) & !1;
            let th = (th + 1) & !1;
            let Ok(mt) = MFCreateMediaType() else { return };
            let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
            let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32);
            let _ = mt.SetUINT64(&MF_MT_FRAME_SIZE, ((tw as u64) << 32) | th as u64);
            if r.SetCurrentMediaType(VIDEO_STREAM, None, &mt).is_err() {
                let _ = mt.DeleteItem(&MF_MT_FRAME_SIZE);
                if r.SetCurrentMediaType(VIDEO_STREAM, None, &mt).is_err() { return; }
            }
            let Ok(cur) = r.GetCurrentMediaType(VIDEO_STREAM) else { return };
            let Ok(fs) = cur.GetUINT64(&MF_MT_FRAME_SIZE) else { return };
            let (w, h) = ((fs >> 32) as u32, fs as u32);
            let mut batch = Vec::new();
            for i in 0..count {
                let t = i as f64 * step;
                let _ = r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(((t - shift).max(0.0) * 1e7) as i64));
                let mut got = None;
                for _ in 0..8 {
                    let mut flags = 0u32;
                    let mut ts = 0i64;
                    let mut sample = None;
                    if r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)).is_err() { break; }
                    if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { break; }
                    if let Some(s) = sample { got = Some((s, ts as f64 / 1e7 + shift)); break; }
                }
                let Some((s, st)) = got else { continue };
                let Ok(buf) = s.ConvertToContiguousBuffer() else { continue };
                if let Some((ptr, pitch)) = lock_2d(&buf) {
                    let max_w = if p.rotation % 2 == 1 { (height as f32 * h as f32 / w as f32) as u32 } else { (height as f32 * w as f32 / h as f32) as u32 };
                    let (px, ow, oh) = shrink_bgrx(ptr, pitch, w, h, max_w.max(8), p.rotation);
                    unlock_2d(&buf);
                    batch.push((st.max(t.min(st)), px, ow, oh));
                }
                if batch.len() >= 6 && !emit(std::mem::take(&mut batch)) { return; }
            }
            if !batch.is_empty() { emit(batch); }
        }
    }
}

/// The reader's time of the first picture (0 if there is none).
pub fn first_picture(path: &Path) -> f64 {
    open_reader(path, None).and_then(|r| picture_times(&r, 1)).ok().and_then(|t| t.first().copied()).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_goes_where_the_film_has_it() {
        assert_eq!(place(-1024.0 / 48000.0, 0, 1024, 9.0), Place::Skip(1024)); // the encoder's run-in
        assert_eq!(place(0.0, 0, 1024, 9.0), Place::Keep);
        assert_eq!(place(-0.01, 0, 1024, 9.0), Place::Skip(480));
        assert_eq!(place(0.5, 0, 1024, 9.0), Place::Pad(24000)); // begins later
        assert_eq!(place(1.001, 48000, 1024, 9.0), Place::Keep); // rounded time
        assert_eq!(place(1.045, 48000, 1024, 9.0), Place::Pad(2160)); // a gap
        assert_eq!(place(0.0, 48000, 1024, 9.0), Place::Keep); // a file whose times never move
        assert_eq!(place(f64::MAX, 48000, 1024, 9.0), Place::Keep);
    }

    #[test]
    fn rounded_times_go_back_to_their_picture() {
        for fps in [24000.0 / 1001.0, 25.0, 30.0, 60.0] {
            for i in 0..500 {
                let (st, dur) = on_grid((i as f64 / fps * 1000.0).round() / 1000.0, 2.0 / fps, 1.0 / fps);
                assert!((st - i as f64 / fps).abs() < 1e-9 && dur == 1.0 / fps, "{fps} {i}");
            }
        }
        assert_eq!(on_grid(0.05, 0.0, 1.0 / 30.0).0, 0.05); // between two: as it is
        assert_eq!(on_grid(0.1, 0.033, 0.0497), (0.1, 0.033)); // changing frame rate
    }

    #[test]
    fn frame_rates_come_from_the_pictures_when_the_file_is_wrong() {
        let ms = |fps: f64| (0..40).map(|i| (i as f64 / fps * 1000.0).round() / 1000.0).collect::<Vec<_>>();
        assert_eq!(real_fps(15.000015, ms(30.0)), 30.0);
        assert_eq!(real_fps(29.97002997, ms(59.94)), 60000.0 / 1001.0);
        assert_eq!(real_fps(1000.0, ms(25.0)), 25.0);
        assert_eq!(real_fps(24.0, ms(24.0)), 24.0);
        assert_eq!(real_fps(29.5, ms(30.0)), 29.5); // a phone's average
        let every_third_missing = (0..60).filter(|i| i % 3 != 2).map(|i| (i as f64 / 30.0 * 1000.0).round() / 1000.0).collect();
        assert_eq!(real_fps(10.056, every_third_missing), 20.112);
        assert_eq!(real_fps(30.0, vec![0.0]), 30.0);
    }
}
