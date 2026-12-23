//! Optimized media (proxies), Resolve-style.
//!
//! Screen and game recordings often have a single keyframe for the whole file, so every jump
//! means decoding from the very start. For such files (and anything above 1080p) the import
//! worker makes a small H.264 proxy with a keyframe every 12 frames and no B-frames: jumps and
//! scrubbing decode at most 11 frames, and playback decodes a quarter of the pixels.
//! Decode → GPU scale → hardware encode all stay on the GPU when the driver allows it.
//! The viewer uses the proxy; export always reads the original.

use std::path::Path;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Result};

use crate::tune;
use super::probe::{ALL_STREAMS, Probe, VIDEO_STREAM, attrs, open_reader};

/// Proxy height (source orientation). 540 lines are enough for the viewer on a 1080p laptop panel; faster
/// PCs have sharper screens and decode 1080 lines just as smoothly.
pub fn lines() -> u32 { if tune::tier() == tune::Tier::Small { 540 } else { 1080 } }

/// Name of the proxy in the cache. Another size is another file.
pub fn file_name(key: &str) -> String { match lines() { 540 => format!("{key}.proxy.mp4"), n => format!("{key}.{n}.proxy.mp4") } }
const GOP: u32 = 12;

/// Does this file need a proxy? Long GOP (seeking lands far before the target) or bigger than 1080p.
pub fn needs_proxy(path: &Path, p: &Probe) -> bool {
    if !p.has_video || p.duration < 2.0 { return false; }
    if (p.w as u64) * (p.h as u64) > 1920 * 1088 { return true; }
    long_gop(path, p).unwrap_or(false)
}

/// Seek to the middle and look at where the compressed stream actually restarts.
/// Reading compressed samples costs nothing: no decoder is loaded.
fn long_gop(path: &Path, p: &Probe) -> Result<bool> {
    unsafe {
        let r = open_reader(path, None)?;
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(VIDEO_STREAM, true)?;
        let native = r.GetNativeMediaType(VIDEO_STREAM, 0)?;
        r.SetCurrentMediaType(VIDEO_STREAM, None, &native)?;
        let target = p.duration * 0.5;
        r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((target * 1e7) as i64))?;
        for _ in 0..4 {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut s = None;
            r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { return Ok(true); }
            if s.is_some() { return Ok(target - ts as f64 / 1e7 > 2.5); }
        }
        Ok(false)
    }
}

fn video_type(sub: &GUID, w: u32, h: u32, fps: f64) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        let num = (fps * 1000.0).round().max(1000.0) as u64;
        t.SetUINT64(&MF_MT_FRAME_RATE, (num << 32) | 1000)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        Ok(t)
    }
}

fn gcd(a: u64, b: u64) -> u64 { if b == 0 { a.max(1) } else { gcd(b, a % b) } }

/// Build the proxy at `out`. `progress` gets 0..1; stops when `wanted` says no.
/// Tries the all-GPU path first, then a system-memory path.
pub fn make(path: &Path, out: &Path, p: &Probe, manager: Option<&IMFDXGIDeviceManager>, wanted: impl Fn() -> bool, mut progress: impl FnMut(f32)) -> std::result::Result<(), String> {
    let part = out.with_extension(format!("{}.part.mp4", super::part_tag()));
    let mut last_err = String::new();
    for gpu in [true, false] {
        if gpu && manager.is_none() { continue; }
        let _ = std::fs::remove_file(&part);
        match make_with(path, &part, p, if gpu { manager } else { None }, &wanted, &mut progress) {
            Ok(true) => {
                return super::keep_part(&part, out).map_err(|e| e.to_string());
            }
            Ok(false) => { let _ = std::fs::remove_file(&part); return Err("cancelled".into()); }
            Err(e) => last_err = format!("{} (0x{:08X})", e.message(), e.code().0),
        }
    }
    let _ = std::fs::remove_file(&part);
    Err(last_err)
}

fn make_with(path: &Path, part: &Path, p: &Probe, manager: Option<&IMFDXGIDeviceManager>, wanted: &impl Fn() -> bool, progress: &mut impl FnMut(f32)) -> Result<bool> {
    // proxy size: 540 or 1080 lines, width from the aspect, both multiples of 16 for every encoder
    let h = lines().min(p.h.max(16));
    let w = ((h as f64 * p.w as f64 / p.h.max(1) as f64 / 16.0).round() as u32 * 16).max(16);
    let h = h.div_ceil(16) * 16;
    unsafe {
        let ra = attrs(4)?;
        if let Some(m) = manager {
            ra.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m)?;
            ra.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        ra.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let r = open_reader(path, Some(&ra))?;
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(VIDEO_STREAM, true)?;
        let fps = p.fps.clamp(1.0, 240.0);
        // 540 lines become 544: let the picture fill them instead of getting black lines around it
        let to = video_type(&MFVideoFormat_NV12, w, h, fps)?;
        let (n, d) = (p.w as u64 * h as u64, p.h.max(1) as u64 * w as u64);
        let g = gcd(n, d);
        to.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (n / g) << 32 | (d / g))?;
        r.SetCurrentMediaType(VIDEO_STREAM, None, &to).or_else(|_| r.SetCurrentMediaType(VIDEO_STREAM, None, &video_type(&MFVideoFormat_NV12, w, h, fps)?))?;
        super::probe::keep_every_picture(&r);
        let wrong = r.GetNativeMediaType(VIDEO_STREAM, 0).is_ok_and(|n| super::probe::wrong_rate(&n, fps));

        let wa = attrs(4)?;
        wa.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        wa.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        if let Some(m) = manager { wa.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m)?; }
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(part.as_os_str()), None, &wa)?;
        let outt = video_type(&MFVideoFormat_H264, w, h, fps)?;
        // ~4 Mbit/s at 540p30, ~9 at 1080p30: clean enough to judge focus and colour, small on disk
        let bits = if h > 600 { 0.15 } else { 0.27 };
        outt.SetUINT32(&MF_MT_AVG_BITRATE, ((w * h) as f64 * fps.min(60.0) * bits) as u32)?;
        let _ = outt.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32);
        let _ = outt.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, GOP);
        let vs = writer.AddStream(&outt)?;
        let enc = attrs(3)?;
        enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, GOP)?;
        enc.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
        writer.SetInputMediaType(vs, &video_type(&MFVideoFormat_NV12, w, h, fps)?, &enc)?;
        writer.BeginWriting()?;

        let dur = p.duration.max(0.001);
        let mut last_report = -1.0f32;
        let mut wrote = 0u64;
        loop {
            if !wanted() { return Ok(false); }
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample = None;
            r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            if let Some(s) = sample {
                // keep the original timestamps so proxy and original line up frame for frame (VFR too)
                s.SetSampleTime(ts)?;
                if wrong {
                    let (t, d) = super::probe::on_grid(ts as f64 / 1e7, s.GetSampleDuration().unwrap_or(0) as f64 / 1e7, 1.0 / fps);
                    s.SetSampleTime((t * 1e7).round() as i64)?;
                    s.SetSampleDuration((d * 1e7) as i64)?;
                }
                if s.GetSampleDuration().map(|d| d <= 0).unwrap_or(true) { s.SetSampleDuration((1e7 / fps) as i64)?; }
                writer.WriteSample(vs, &s)?;
                wrote += 1;
                let f = (ts as f64 / 1e7 / dur) as f32;
                if f - last_report >= 0.01 {
                    last_report = f;
                    progress(f.clamp(0.0, 0.999));
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { break; }
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 { return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL)); }
        }
        if wrote == 0 { return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL)); }
        writer.Finalize()?;
        Ok(true)
    }
}
