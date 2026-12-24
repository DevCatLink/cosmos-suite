//! Video: the player (Media Foundation Media Engine in frame-server mode on our D3D11 device:
//! hardware decode, audio and A/V sync handled by Windows, frames copied GPU→GPU into a texture we draw)
//! and the frame grabber for thumbnails / seek-bar previews (source reader with a private hardware
//! device; the GPU scales frames down so only tiny images reach the CPU).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{BSTR, GUID, HSTRING, Interface, Result, implement};

use galaxy_picker::wic::Bitmap;

// ---------------------------------------------------------------- player

/// Engine events, written by Media Foundation threads, read by the UI.
pub struct Shared {
    pub wake: Box<dyn Fn() + Send + Sync>,
    /// Bumped on every event (the UI polls for new frames after it changes).
    pub serial: AtomicU32,
    /// MF_MEDIA_ENGINE_ERR code of the last error (0 = none).
    pub error: AtomicU32,
    pub error_hr: AtomicU32,
}

#[implement(IMFMediaEngineNotify)]
struct Notify { shared: Arc<Shared> }

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> Result<()> {
        if event as i32 == MF_MEDIA_ENGINE_EVENT_ERROR.0 {
            self.shared.error.store(param1 as u32, Ordering::Relaxed);
            self.shared.error_hr.store(param2, Ordering::Relaxed);
        }
        self.shared.serial.fetch_add(1, Ordering::Relaxed);
        (self.shared.wake)();
        Ok(())
    }
}

pub struct Player {
    engine: IMFMediaEngine,
    ex: Option<IMFMediaEngineEx>,
    pub shared: Arc<Shared>,
    tex: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    pub size: (u32, u32),
    /// A frame has been copied for the current source.
    pub has_frame: bool,
    pub path: Option<PathBuf>,
    start_at: Option<f64>,
}

impl Player {
    pub fn new(manager: &IMFDXGIDeviceManager, wake: impl Fn() + Send + Sync + 'static) -> Result<Player> {
        unsafe {
            let shared = Arc::new(Shared { wake: Box::new(wake), serial: AtomicU32::new(0), error: AtomicU32::new(0), error_hr: AtomicU32::new(0) });
            let notify: IMFMediaEngineNotify = Notify { shared: shared.clone() }.into();
            let factory: IMFMediaEngineClassFactory = windows::Win32::System::Com::CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, windows::Win32::System::Com::CLSCTX_INPROC_SERVER)?;
            let mut a = None;
            MFCreateAttributes(&mut a, 3)?;
            let a = a.unwrap();
            a.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, manager)?;
            a.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            a.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let engine = factory.CreateInstance(0, &a)?;
            let ex = engine.cast::<IMFMediaEngineEx>().ok();
            Ok(Player { engine, ex, shared, tex: None, size: (0, 0), has_frame: false, path: None, start_at: None })
        }
    }

    pub fn open(&mut self, path: &Path) {
        self.shared.error.store(0, Ordering::Relaxed);
        self.has_frame = false;
        self.size = (0, 0);
        self.start_at = None;
        self.path = Some(path.to_path_buf());
        unsafe {
            let _ = self.engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()));
            let _ = self.engine.Play();
        }
    }

    /// Stop and release the file (when leaving the video).
    pub fn close(&mut self) {
        unsafe {
            let _ = self.engine.Pause();
            let _ = self.engine.SetSource(&BSTR::new());
        }
        self.path = None;
        self.has_frame = false;
        self.tex = None;
    }

    pub fn error(&self) -> Option<String> {
        let e = self.shared.error.load(Ordering::Relaxed);
        if e == 0 { return None; }
        let hr = self.shared.error_hr.load(Ordering::Relaxed);
        Some(match e {
            3 => "This video can't be decoded. For HEVC/H.265 install \"HEVC Video Extensions\" from the Microsoft Store.".into(),
            4 => "This video format isn't supported on this PC.".into(),
            _ => format!("Couldn't play this video (error {e}, {hr:#010x})."),
        })
    }

    pub fn playing(&self) -> bool { unsafe { self.path.is_some() && !self.engine.IsPaused().as_bool() && !self.engine.IsEnded().as_bool() } }
    pub fn time(&self) -> f64 { unsafe { self.engine.GetCurrentTime() } }
    pub fn duration(&self) -> f64 { let d = unsafe { self.engine.GetDuration() }; if d.is_finite() { d } else { 0.0 } }

    #[cfg(test)]
    pub fn has_audio(&self) -> bool { unsafe { self.engine.HasAudio().as_bool() } }

    pub fn play(&mut self) {
        unsafe {
            if self.engine.IsEnded().as_bool() { let _ = self.engine.SetCurrentTime(0.0); }
            let _ = self.engine.Play();
        }
    }
    pub fn pause(&mut self) { unsafe { let _ = self.engine.Pause(); } }
    pub fn toggle(&mut self) { if self.playing() { self.pause() } else { self.play() } }

    /// Exact seek, or a fast keyframe seek while the user drags the seek bar.
    pub fn seek(&mut self, t: f64, fast: bool) {
        let t = t.clamp(0.0, self.duration().max(0.0));
        unsafe {
            match (&self.ex, fast) {
                (Some(ex), true) => { let _ = ex.SetCurrentTimeEx(t, MF_MEDIA_ENGINE_SEEK_MODE_APPROXIMATE); }
                _ => { let _ = self.engine.SetCurrentTime(t); }
            }
        }
    }
    /// Go on where another player was (`update` seeks once the engine knows the video).
    pub fn resume(&mut self, t: f64, playing: bool) {
        self.start_at = Some(t);
        if !playing { self.pause(); }
    }

    pub fn step(&mut self, forward: bool) {
        unsafe {
            let _ = self.engine.Pause();
            if let Some(ex) = &self.ex { let _ = ex.FrameStep(forward); }
        }
    }
    pub fn set_rate(&mut self, r: f64) { unsafe { let _ = self.engine.SetDefaultPlaybackRate(r); let _ = self.engine.SetPlaybackRate(r); } }
    pub fn set_volume(&mut self, v: f32) { unsafe { let _ = self.engine.SetVolume(v.clamp(0.0, 1.0) as f64); } }
    pub fn set_muted(&mut self, m: bool) { unsafe { let _ = self.engine.SetMuted(m); } }
    pub fn set_loop(&mut self, l: bool) { unsafe { let _ = self.engine.SetLoop(l); } }

    /// Copy a new frame into our texture if the engine has one. Returns the texture when it changed.
    pub fn update(&mut self, device: &ID3D11Device) -> Option<ID3D11ShaderResourceView> {
        self.path.as_ref()?;
        if self.duration() > 0.0 { if let Some(t) = self.start_at.take() { self.seek(t, false); } }
        unsafe {
            let mut pts = 0i64;
            // the raw call: S_FALSE (no new frame) must not count as success
            let hr = (Interface::vtable(&self.engine).OnVideoStreamTick)(Interface::as_raw(&self.engine), &mut pts);
            if hr.0 != 0 { return None; }
            let (mut w, mut h) = (0u32, 0u32);
            if self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)).is_err() || w == 0 || h == 0 { return None; }
            if self.tex.is_none() || self.size != (w, h) {
                let d = D3D11_TEXTURE2D_DESC {
                    Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, ..Default::default()
                };
                let mut t = None;
                device.CreateTexture2D(&d, None, Some(&mut t)).ok()?;
                let t = t?;
                let mut srv = None;
                device.CreateShaderResourceView(&t, None, Some(&mut srv)).ok()?;
                self.tex = Some((t, srv?));
                self.size = (w, h);
            }
            let (t, srv) = self.tex.as_ref()?;
            let r = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
            self.engine.TransferVideoFrame(t, None, &r, None).ok()?;
            self.has_frame = true;
            Some(srv.clone())
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) { unsafe { let _ = self.engine.Shutdown(); } }
}

// ---------------------------------------------------------------- frame grabber

/// One per worker thread: grabs small frames from videos with hardware decode + GPU scaling.
pub struct Grabber {
    device: Option<ID3D11Device>,
    manager: Option<IMFDXGIDeviceManager>,
    /// Reader kept open for repeated grabs from the same file (seek-bar previews).
    open: Option<(PathBuf, IMFSourceReader, u32, u32, u32, f64)>,
}

const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

impl Grabber {
    pub fn new() -> Grabber {
        use windows::Win32::Graphics::Direct3D::*;
        unsafe {
            let mut dev = None;
            let _ = D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None);
            let mut manager = None;
            if let Some(d) = &dev {
                if let Ok(mt) = d.cast::<ID3D11Multithread>() { let _ = mt.SetMultithreadProtected(true); }
                let mut token = 0u32;
                let mut m = None;
                if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok() {
                    if let Some(m) = m { if m.ResetDevice(d, token).is_ok() { manager = Some(m); } }
                }
            }
            Grabber { device: dev, manager, open: None }
        }
    }

    /// Open (or reuse) a reader scaled so the frame's short side is about `short` px.
    /// `gpu`: decode and scale on the private D3D11 device; otherwise MF's software video processor.
    fn reader(&mut self, path: &Path, short: u32, gpu: bool) -> std::result::Result<(), String> {
        if self.open.as_ref().is_some_and(|o| o.0 == path) { return Ok(()); }
        self.open = None;
        let e = |what: &str| { let w = what.to_string(); move |err: windows::core::Error| format!("{w}: {} ({:#010x})", err.message(), err.code().0) };
        unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 4).map_err(e("attributes"))?;
            let a = a.ok_or("attributes")?;
            match (&self.manager, gpu) {
                (Some(m), true) => {
                    let _ = a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m);
                    let _ = a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                    let _ = a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1);
                }
                _ => { let _ = a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1); }
            }
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &a).map_err(e("open"))?;
            let _ = r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            r.SetStreamSelection(VIDEO_STREAM, true).map_err(e("no video stream"))?;
            let dur = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok().map(|pv| u64::try_from(&pv).unwrap_or(0) as f64 / 1e7).unwrap_or(0.0);
            let native = r.GetNativeMediaType(VIDEO_STREAM, 0).map_err(e("video type"))?;
            let fs = native.GetUINT64(&MF_MT_FRAME_SIZE).map_err(e("frame size"))?;
            let (sw, sh) = ((fs >> 32) as u32, fs as u32);
            let rot = native.GetUINT32(&MF_MT_VIDEO_ROTATION).map(|r| (r / 90) % 4).unwrap_or(0);
            // ask the video processor for a small frame (even sizes); the software one may refuse scaling
            let s = (short as f32 / sw.min(sh).max(1) as f32).min(1.0);
            let (tw, th) = ((((sw as f32 * s) as u32) + 1) & !1, (((sh as f32 * s) as u32) + 1) & !1);
            let mt = MFCreateMediaType().map_err(e("media type"))?;
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e("media type"))?;
            mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(e("media type"))?;
            let _ = mt.SetUINT64(&MF_MT_FRAME_SIZE, ((tw.max(2) as u64) << 32) | th.max(2) as u64);
            if r.SetCurrentMediaType(VIDEO_STREAM, None, &mt).is_err() {
                let _ = mt.DeleteItem(&MF_MT_FRAME_SIZE);
                r.SetCurrentMediaType(VIDEO_STREAM, None, &mt).map_err(e("RGB32 output"))?;
            }
            let cur = r.GetCurrentMediaType(VIDEO_STREAM).map_err(e("output type"))?;
            let fs = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(e("output size"))?;
            self.open = Some((path.to_path_buf(), r, (fs >> 32) as u32, fs as u32, rot, dur));
        }
        Ok(())
    }

    pub fn duration(&mut self, path: &Path) -> Option<f64> {
        if self.reader(path, 160, true).is_err() { self.reader(path, 160, false).ok()?; }
        self.open.as_ref().map(|o| o.5)
    }

    /// Frame near `t` seconds (None = a representative frame ~10 % in), short side ≈ `short`, upright.
    /// Tries the GPU path first, then software decoding. Returns the picture and the video's duration.
    pub fn grab(&mut self, path: &Path, t: Option<f64>, short: u32) -> std::result::Result<(Bitmap, f64), String> {
        match self.grab_with(path, t, short, true) {
            Ok(x) => Ok(x),
            Err(gpu_err) => {
                self.open = None;
                // the graphics driver was reset or updated: this device never works again
                if self.device.as_ref().is_some_and(|d| unsafe { d.GetDeviceRemovedReason() }.is_err()) { *self = Grabber::new(); }
                // the software reader is kept only for this file; the next one tries the GPU again
                self.grab_with(path, t, short, false).or_else(|sw| {
                    // jumping can land behind the last frame (seen with a short .m2ts): then the very first one, without
                    // a jump. Not for a wanted time: the seek bar must not show a wrong picture.
                    let first = if t.is_none() { [true, false].into_iter().find_map(|gpu| self.grab_with(path, Some(0.0), short, gpu).ok()) } else { None };
                    first.ok_or_else(|| format!("GPU: {gpu_err}; software: {sw}"))
                })
            }
        }
    }

    fn grab_with(&mut self, path: &Path, t: Option<f64>, short: u32, gpu: bool) -> std::result::Result<(Bitmap, f64), String> {
        // after a failure there is no reader, and a new one starts at the first frame by itself
        let fresh = self.open.is_none();
        self.reader(path, short, gpu)?;
        let (_, r, w, h, rot, dur) = self.open.as_mut().ok_or("no reader")?;
        let (rot, dur) = (*rot, *dur);
        let t = t.unwrap_or((dur * 0.1).min(3.0)).clamp(0.0, (dur - 0.05).max(0.0));
        let res = unsafe {
            if t > 0.0 || !fresh { let _ = r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((t * 1e7) as i64)); }
            let mut out = Err("no frame decoded".to_string());
            for _ in 0..12 {
                let mut flags = 0u32;
                let mut sample = None;
                if let Err(err) = r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), None, Some(&mut sample)) {
                    out = Err(format!("ReadSample: {} ({:#010x})", err.message(), err.code().0));
                    break;
                }
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 { out = Err("the decoder gave up".into()); break; }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { out = Err("end of stream before a frame".into()); break; }
                // some decoders learn the real frame size only from the data
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    let Ok(fs) = r.GetCurrentMediaType(VIDEO_STREAM).and_then(|t| t.GetUINT64(&MF_MT_FRAME_SIZE)) else { out = Err("output size".into()); break };
                    (*w, *h) = ((fs >> 32) as u32, fs as u32);
                }
                let Some(s) = sample else { continue };
                let buf = match s.ConvertToContiguousBuffer() { Ok(b) => b, Err(err) => { out = Err(format!("buffer: {}", err.message())); break } };
                out = copy_frame(&buf, *w, *h, rot, short).map(|b| (b, dur)).ok_or_else(|| "couldn't lock the frame".to_string());
                break;
            }
            out
        };
        if res.is_err() { self.open = None; }
        res
    }
}

/// BGRX frame buffer → upright opaque BGRA bitmap. The software path may refuse to scale and hand over
/// the full frame: that is averaged down here so its short side stays near `short`.
fn copy_frame(buf: &IMFMediaBuffer, w: u32, h: u32, rot: u32, short: u32) -> Option<Bitmap> {
    if w == 0 || h == 0 || w > 16_384 || h > 16_384 { return None; }
    unsafe {
        let mut ptr = std::ptr::null_mut();
        let two_d = buf.cast::<IMF2DBuffer2>().ok();
        // the memory that may be read: `len` bytes from `start`; the first row begins at `ptr`
        let (start, len, pitch) = if let Some(b2) = &two_d {
            let (mut pitch, mut start, mut len) = (0i32, std::ptr::null_mut(), 0u32);
            b2.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut ptr, &mut pitch, &mut start, &mut len).ok()?;
            (start, len, pitch as isize)
        } else {
            let mut len = 0u32;
            buf.Lock(&mut ptr, None, Some(&mut len)).ok()?;
            (ptr, len, w as isize * 4)
        };
        let out = if ptr.is_null() || start.is_null() { None } else {
            scale_frame(std::slice::from_raw_parts(start, len as usize), ptr.offset_from(start), pitch, w, h, rot, short)
        };
        match two_d { Some(b2) => { let _ = b2.Unlock2D(); } None => { let _ = buf.Unlock(); } }
        out
    }
}

/// `first` = offset of the top row in `mem`, `pitch` = bytes to the next row (negative: bottom-up).
/// None when the frame doesn't fit in the buffer.
fn scale_frame(mem: &[u8], first: isize, pitch: isize, w: u32, h: u32, rot: u32, short: u32) -> Option<Bitmap> {
    let (row, last) = (w as isize * 4, first + (h as isize - 1) * pitch);
    if pitch.abs() < row || first.min(last) < 0 || first.max(last) + row > mem.len() as isize { return None; }
    // k×k source pixels make one
    let k = (w.min(h) / short.max(1)).max(1);
    let (sw, sh) = (w / k, h / k);
    let (ow, oh) = if rot % 2 == 1 { (sh, sw) } else { (sw, sh) };
    let mut px = vec![0u8; ow as usize * oh as usize * 4];
    for (i, out) in px.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % ow, i as u32 / ow);
        let (sx, sy) = match rot { 1 => (y, sh - 1 - x), 2 => (sw - 1 - x, sh - 1 - y), 3 => (sw - 1 - y, x), _ => (x, y) };
        let mut sum = [0u32; 3];
        for yy in sy * k..(sy + 1) * k {
            let at = (first + yy as isize * pitch) as usize + (sx * k) as usize * 4;
            for p in mem[at..at + k as usize * 4].chunks_exact(4) { for c in 0..3 { sum[c] += p[c] as u32; } }
        }
        for c in 0..3 { out[c] = (sum[c] / (k * k)) as u8; }
        out[3] = 255;
    }
    Some(Bitmap { px, w: ow, h: oh })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4×2 frame, blue = column, green = row.
    fn frame() -> Vec<u8> { (0..2u8).flat_map(|y| (0..4u8).flat_map(move |x| [x, y, 0, 0])).collect() }

    #[test]
    fn frames_turn_and_shrink() {
        let f = frame();
        let b = scale_frame(&f, 0, 16, 4, 2, 0, 2).unwrap();
        assert_eq!((b.w, b.h, &b.px[4..8]), (4, 2, &[1, 0, 0, 255][..]));
        let b = scale_frame(&f, 0, 16, 4, 2, 1, 2).unwrap(); // clockwise: bottom left comes to the top left
        assert_eq!((b.w, b.h, &b.px[0..4]), (2, 4, &[0, 1, 0, 255][..]));
        let b = scale_frame(&f, 16, -16, 4, 2, 0, 2).unwrap(); // bottom-up
        assert_eq!(&b.px[0..4], &[0, 1, 0, 255]);
        let b = scale_frame(&f, 0, 16, 4, 2, 0, 1).unwrap(); // 2×2 pixels make one
        assert_eq!((b.w, b.h, b.px[4]), (2, 1, 2));
    }

    #[test]
    fn frame_bigger_than_its_buffer_is_refused() {
        let f = frame();
        assert!(scale_frame(&f, 0, 16, 4, 3, 0, 2).is_none());
        assert!(scale_frame(&f, 0, 16, 5, 2, 0, 2).is_none());
        assert!(scale_frame(&f, 0, -16, 4, 2, 0, 2).is_none());
    }
}
