//! Media Foundation / WIC helpers that run on the import worker thread:
//! probing, thumbnails and still images.

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Result};

/// Frame rates that are in use.
pub const FRAME_RATES: [f64; 8] = [24000.0 / 1001.0, 24.0, 25.0, 30000.0 / 1001.0, 30.0, 50.0, 60000.0 / 1001.0, 60.0];

pub const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub duration: f64,
    pub has_video: bool,
    pub has_audio: bool,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    /// The file gives another frame rate than its pictures have.
    pub wrong_rate: bool,
    pub rotation: u32, // quarter turns clockwise needed to display upright
    /// Film time minus the reader's time (the reader ignores edit lists).
    pub shift: f64,
}

pub fn attrs(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    Ok(a.unwrap())
}

pub fn open_reader(path: &Path, a: Option<&IMFAttributes>) -> Result<IMFSourceReader> {
    unsafe { MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), a) }
}

/// Size of the stored picture and of the part to show: encoders work in blocks, so a 1080p video
/// can be stored with 1088 rows.
pub fn sizes(t: &IMFMediaType) -> Result<((u32, u32), (u32, u32))> {
    unsafe {
        let fs = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let full = ((fs >> 32) as u32, fs as u32);
        let mut b = [0u8; 16]; // MFVideoArea: two offsets of 4 bytes, then width and height
        let mut n = 0;
        let mut shown = full;
        if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut b, Some(&mut n)).is_ok() && n == 16 && b[..8] == [0; 8] {
            let v = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
            let (w, h) = (v(8), v(12));
            if w > 0 && h > 0 && w as u32 <= full.0 && h as u32 <= full.1 { shown = (w as u32, h as u32); }
        }
        Ok((full, shown))
    }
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
            if let Ok((_, (w, h))) = sizes(&t) { p.w = w; p.h = h; }
            if let Ok(fr) = t.GetUINT64(&MF_MT_FRAME_RATE) {
                let (n, d) = ((fr >> 32) as f64, (fr as u32) as f64);
                if d > 0.0 { p.fps = n / d; }
            }
            if let Ok(rot) = t.GetUINT32(&MF_MT_VIDEO_ROTATION) { p.rotation = (rot / 90) % 4; }
        }
        p.has_audio = r.GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0).is_ok();
    }
    if p.has_video {
        let start = super::mp4::starts_of(path).video;
        let times = picture_times(&r, if start.is_none() || !(1.0..=240.0).contains(&p.fps) { 40 } else { 1 }).unwrap_or_default();
        p.shift = start.map_or(0.0, |s| s - times.first().copied().unwrap_or(0.0));
        let told = p.fps;
        p.fps = real_fps(told, times);
        p.wrong_rate = p.fps != told;
    }
    if p.fps <= 0.0 { p.fps = 30.0; }
    Ok(p)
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
    let usual = |f: f64, tolerance: f64| FRAME_RATES.into_iter().chain([120.0, 240.0]).map(|u| (u, (f / u - 1.0).abs())).filter(|x| x.1 < tolerance)
        .min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
    if (seen / told - 2.0).abs() < 0.12 { return usual(told * 2.0, 1e-4).unwrap_or(told * 2.0); }
    // a changing frame rate: compare the averages
    let average = gaps.len() as f64 / (times[times.len() - 1] - times[0]);
    if (average / told - 2.0).abs() < 0.12 { return told * 2.0; }
    if (1.0..=240.0).contains(&told) { return told; }
    usual(seen, 0.04).unwrap_or(seen.clamp(1.0, 240.0))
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
        let (full, (w, h)) = sizes(&cur).ok()?;
        if w == 0 || h == 0 { return None; }
        let t = (p.duration * 0.1).min(1.0);
        let _ = r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((t * 1e7) as i64));
        for _ in 0..30 {
            let mut flags = 0u32;
            let mut sample = None;
            r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), None, Some(&mut sample)).ok()?;
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 { return None; }
            let Some(sample) = sample else { continue };
            let buf = sample.ConvertToContiguousBuffer().ok()?;
            let (ptr, pitch) = lock_2d(&buf)?;
            let pitch = if pitch == 0 { (full.0 * 4) as isize } else { pitch };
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
        if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer>(buf) {
            if b2.Unlock2D().is_ok() { return; }
        }
        let _ = buf.Unlock();
    }
}

/// Box-free nearest downscale of a BGRX image into RGBA with rotation (quarter turns clockwise).
fn shrink_bgrx(src: *const u8, pitch: isize, w: u32, h: u32, max_w: u32, rot: u32) -> (Vec<u8>, u32, u32) {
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

/// Thumbnail of an upright BGRA image.
pub fn bgra_thumb(px: &[u8], w: u32, h: u32, max_w: u32) -> (Vec<u8>, u32, u32) {
    shrink_bgrx(px.as_ptr(), (w * 4) as isize, w, h, max_w, 0)
}
