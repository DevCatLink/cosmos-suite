//! Webcam for the picture-in-picture bubble: a Media Foundation source reader asking for NV12 at
//! about 640 px wide (the bubble is small; a bigger frame would only cost power). The newest frame
//! waits in a shared slot; the record thread uploads it to two small GPU textures (Y and UV).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::SetEvent;
use windows::core::PWSTR;

#[derive(Default)]
pub struct CamFrame { pub w: u32, pub h: u32, pub nv12: Vec<u8>, pub seq: u64 }

pub struct Camera {
    stop: Arc<AtomicBool>,
    pub frame: Arc<Mutex<CamFrame>>,
    pub error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

fn attr_string(a: &IMFActivate, key: &windows::core::GUID) -> Option<String> {
    unsafe {
        let mut p = PWSTR::null();
        let mut n = 0u32;
        a.GetAllocatedString(key, &mut p, &mut n).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn devices() -> Vec<IMFActivate> {
    unsafe {
        let mut a = None;
        if MFCreateAttributes(&mut a, 1).is_err() { return Vec::new(); }
        let a: IMFAttributes = a.unwrap();
        if a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID).is_err() { return Vec::new(); }
        let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        if MFEnumDeviceSources(&a, &mut arr, &mut count).is_err() || arr.is_null() { return Vec::new(); }
        let mut out = Vec::new();
        for i in 0..count as usize {
            if let Some(x) = std::ptr::read(arr.add(i)) { out.push(x); }
        }
        CoTaskMemFree(Some(arr as _));
        out
    }
}

/// Cameras: (symbolic link, friendly name).
pub fn list() -> Vec<(String, String)> {
    devices().iter().filter_map(|d| {
        let link = attr_string(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)?;
        Some((link, attr_string(d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_else(|| "Camera".into())))
    }).collect()
}

/// `width`: the camera's own mode nearest to it is used (the bubble needs far less than a big picture).
/// If `device` isn't there, the first camera is used.
pub fn start(device: Option<String>, width: u32, wake: HANDLE) -> Camera { open(device, width, true, wake) }

/// Only `device` itself (None: the first one). In a scene another camera must not take its place.
pub fn start_exactly(device: Option<String>, width: u32, wake: HANDLE) -> Camera { open(device, width, false, wake) }

fn open(device: Option<String>, width: u32, other: bool, wake: HANDLE) -> Camera {
    let stop = Arc::new(AtomicBool::new(false));
    let frame = Arc::new(Mutex::new(CamFrame::default()));
    let error = Arc::new(Mutex::new(None));
    let (s2, f2, e2) = (stop.clone(), frame.clone(), error.clone());
    let wake = wake.0 as isize;
    let thread = std::thread::Builder::new().name("webcam".into()).spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        // the bubble is decoration: keep this thread off the big cores
        crate::sys::eco_qos_current_thread();
        if let Err(e) = run(device, width, other, &s2, &f2, wake) { *e2.lock().unwrap() = Some(e); }
    }).ok();
    Camera { stop, frame, error, thread }
}

fn run(device: Option<String>, width: u32, other: bool, stop: &AtomicBool, slot: &Mutex<CamFrame>, wake: isize) -> Result<(), String> {
    let e = |r: windows::core::Error| format!("Camera: {} (0x{:08X})", r.message(), r.code().0);
    let devs = devices();
    let pick = device.as_ref()
        .and_then(|want| devs.iter().find(|d| attr_string(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK).as_deref() == Some(want.as_str())))
        .or(devs.first().filter(|_| other || device.is_none()))
        .ok_or_else(|| if devs.is_empty() { "No camera found." } else { "This camera isn't connected." }.to_string())?;
    unsafe {
        let source: IMFMediaSource = pick.ActivateObject().map_err(e)?;
        let mut a = None;
        MFCreateAttributes(&mut a, 2).map_err(e)?;
        let a: IMFAttributes = a.unwrap();
        // the reader's video processor converts MJPG/YUY2 webcams to NV12 for us
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).map_err(e)?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, &a).map_err(e)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // the native mode nearest the wanted width at ≥ 24 fps
        let mut best: Option<(i64, IMFMediaType)> = None;
        for i in 0.. {
            let Ok(t) = reader.GetNativeMediaType(stream, i) else { break };
            let Ok(fs) = t.GetUINT64(&MF_MT_FRAME_SIZE) else { continue };
            let w = (fs >> 32) as i64;
            let fps = t.GetUINT64(&MF_MT_FRAME_RATE).map(|r| (r >> 32) as f64 / (r as u32).max(1) as f64).unwrap_or(30.0);
            let score = (w - width as i64).abs() + if fps < 23.0 { 10_000 } else { 0 };
            if best.as_ref().is_none_or(|(s, _)| score < *s) { best = Some((score, t)); }
        }
        if let Some((_, t)) = &best { let _ = reader.SetCurrentMediaType(stream, None, t); }
        let cur = reader.GetCurrentMediaType(stream).map_err(e)?;
        let fs = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(e)?;
        let (w, h) = (((fs >> 32) as u32) & !1, (fs as u32) & !1);
        let out = MFCreateMediaType().map_err(e)?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(e)?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(e)?;
        reader.SetCurrentMediaType(stream, None, &out).map_err(e)?;
        let need = (w * h * 3 / 2) as usize;
        let mut buf = Vec::with_capacity(need);
        let mut end = Ok(());
        while !stop.load(Ordering::Relaxed) {
            let mut flags = 0u32;
            let mut sample: Option<IMFSample> = None;
            if reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample)).is_err() { end = Err("The camera stopped. Is it still connected?".to_string()); break; }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 { end = Err("The camera stopped. Is it still connected?".to_string()); break; }
            let Some(sample) = sample else { continue };
            let Ok(mb) = sample.ConvertToContiguousBuffer() else { continue };
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            if mb.Lock(&mut p, None, Some(&mut len)).is_err() { continue; }
            buf.clear();
            if len as usize >= need {
                buf.extend_from_slice(std::slice::from_raw_parts(p, need));
            }
            let _ = mb.Unlock();
            if buf.len() == need {
                let mut f = slot.lock().unwrap();
                f.w = w;
                f.h = h;
                std::mem::swap(&mut f.nv12, &mut buf);
                f.seq += 1;
                drop(f);
                let _ = SetEvent(HANDLE(wake as _));
            }
        }
        let _ = source.Shutdown();
        end
    }
}
