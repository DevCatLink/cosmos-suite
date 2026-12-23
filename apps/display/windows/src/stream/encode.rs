//! H.264 encoding with the hardware Media Foundation transform (Adreno 680 on the Galaxy Book S),
//! driven directly (no sink writer) so every access unit comes back the moment it is ready.
//! Low-latency mode, CBR, no B-frames, Main profile; an IDR on request (new tablet, lost packet)
//! and otherwise a GOP of two seconds' worth of frames (the MF codec API has no portable
//! intra-refresh switch). Falls back to the software encoder and to CPU input if the hardware
//! one can't take GPU surfaces.

use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use crate::sys::ffi::{codec_set, Variant};

pub struct Packet {
    pub data: Vec<u8>,
    pub key: bool,
    /// Sample time we passed in (100 ns units), echoes the capture timestamp.
    pub time: i64,
}

pub struct Encoder {
    mft: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    codec: Option<ICodecAPI>,
    /// MFT allocates output samples itself.
    provides: bool,
    out_size: u32,
    /// Async MFT: inputs it asked for but hasn't got yet.
    need: u32,
    /// Inputs given whose output hasn't come back (a pipelining encoder holds one).
    pub outstanding: u32,
    /// GPU surfaces accepted (else frames are copied to system memory first).
    gpu: bool,
    staging: Option<ID3D11Texture2D>,
    w: u32,
    h: u32,
    fps: u32,
    pub name: String,
}

fn hr(e: windows::core::Error) -> String { format!("{} (0x{:08X})", e.message(), e.code().0) }

/// Encoder MFTs taking NV12 and producing H.264, hardware first.
fn candidates(hardware: bool) -> Vec<IMFActivate> {
    let inp = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let flags = if hardware { MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER } else { MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER };
    let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut n = 0u32;
    let mut v = vec![];
    unsafe {
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, Some(&inp), Some(&out), &mut ptr, &mut n).is_ok() && !ptr.is_null() {
            for i in 0..n as usize { if let Some(a) = (*ptr.add(i)).take() { v.push(a); } }
            CoTaskMemFree(Some(ptr as _));
        }
    }
    v
}

fn friendly(a: &IMFActivate) -> String {
    unsafe {
        let mut p = windows::core::PWSTR::null();
        let mut len = 0;
        if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut len).is_ok() {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            return s;
        }
    }
    "H.264 encoder".into()
}

impl Encoder {
    pub fn new(device: &ID3D11Device, manager: &IMFDXGIDeviceManager, w: u32, h: u32, fps: u32, kbps: u32) -> Result<Encoder, String> {
        let mut errors = vec![];
        for hw in [true, false] {
            for a in candidates(hw) {
                let name = friendly(&a);
                match Self::open(&a, device, manager, w, h, fps, kbps, name.clone()) {
                    Ok(e) => return Ok(e),
                    Err(err) => { errors.push(format!("{name}: {err}")); unsafe { let _ = a.ShutdownObject(); } }
                }
            }
        }
        Err(format!("No H.264 encoder could be opened. {}", errors.join("; ")))
    }

    #[allow(clippy::too_many_arguments)]
    fn open(a: &IMFActivate, device: &ID3D11Device, manager: &IMFDXGIDeviceManager, w: u32, h: u32, fps: u32, kbps: u32, name: String) -> Result<Encoder, String> {
        unsafe {
            let mft: IMFTransform = a.ActivateObject().map_err(hr)?;
            let attrs = mft.GetAttributes().ok();
            let mut events = None;
            if let Some(at) = &attrs {
                if at.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    at.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).map_err(hr)?;
                    events = Some(mft.cast::<IMFMediaEventGenerator>().map_err(hr)?);
                }
                let _ = at.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let d3d_aware = attrs.as_ref().is_some_and(|at| at.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0);
            let gpu = d3d_aware && mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).is_ok();

            // output first (encoders derive the input types from it)
            let out = MFCreateMediaType().map_err(hr)?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(hr)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(hr)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, kbps * 1000).map_err(hr)?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(hr)?;
            out.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1).map_err(hr)?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1).map_err(hr)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(hr)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32).map_err(hr)?;
            if mft.SetOutputType(0, &out, 0).is_err() {
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32).map_err(hr)?;
                mft.SetOutputType(0, &out, 0).map_err(hr)?;
            }
            let inp = MFCreateMediaType().map_err(hr)?;
            inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(hr)?;
            inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(hr)?;
            inp.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(hr)?;
            inp.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1).map_err(hr)?;
            inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1).map_err(hr)?;
            inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(hr)?;
            mft.SetInputType(0, &inp, 0).map_err(hr)?;

            let codec = mft.cast::<ICodecAPI>().ok();
            if let Some(c) = &codec {
                // each is best-effort: encoders support different subsets
                let _ = codec_set(c, &CODECAPI_AVLowLatencyMode, &Variant::bool(true));
                let _ = codec_set(c, &CODECAPI_AVEncCommonRateControlMode, &Variant::u32(eAVEncCommonRateControlMode_CBR.0 as u32));
                let _ = codec_set(c, &CODECAPI_AVEncCommonMeanBitRate, &Variant::u32(kbps * 1000));
                let _ = codec_set(c, &CODECAPI_AVEncMPVDefaultBPictureCount, &Variant::u32(0));
                let _ = codec_set(c, &CODECAPI_AVEncMPVGOPSize, &Variant::u32(fps * 2));
                let _ = codec_set(c, &CODECAPI_AVEncCommonQualityVsSpeed, &Variant::u32(33));
            }
            let info = mft.GetOutputStreamInfo(0).map_err(hr)?;
            let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32) != 0;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).map_err(hr)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).map_err(hr)?;
            let staging = if gpu { None } else {
                let td = D3D11_TEXTURE2D_DESC {
                    Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                    SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
                };
                let mut t = None;
                device.CreateTexture2D(&td, None, Some(&mut t)).map_err(hr)?;
                t
            };
            let tag = if gpu { "" } else { " · CPU input" };
            Ok(Encoder { mft, events, codec, provides, out_size: info.cbSize.max(w * h), need: 0, outstanding: 0, gpu, staging, w, h, fps, name: format!("{name}{tag}") })
        }
    }

    /// Encode one NV12 surface. Returns whatever access units are ready (normally exactly this one).
    pub fn encode(&mut self, ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, time: i64, key: bool) -> Result<Vec<Packet>, String> {
        let mut out = vec![];
        let sample = self.input_sample(ctx, tex, time)?;
        unsafe {
            if key { if let Some(c) = &self.codec { let _ = codec_set(c, &CODECAPI_AVEncVideoForceKeyFrame, &Variant::u32(1)); } }
            if self.events.is_some() {
                // async: wait (briefly) until the encoder asks for input
                let t = Instant::now();
                self.pump(&mut out)?;
                while self.need == 0 {
                    if t.elapsed() > Duration::from_millis(100) { return Err("encoder stalled".into()); }
                    std::thread::sleep(Duration::from_millis(1));
                    self.pump(&mut out)?;
                }
                self.need -= 1;
                self.mft.ProcessInput(0, &sample, 0).map_err(hr)?;
                self.outstanding += 1;
                // the encoded frame normally follows within a few ms; don't wait forever if it pipelines
                let t = Instant::now();
                let before = out.len();
                while out.len() == before && t.elapsed() < Duration::from_millis(40) {
                    std::thread::sleep(Duration::from_millis(1));
                    self.pump(&mut out)?;
                }
            } else {
                self.mft.ProcessInput(0, &sample, 0).map_err(hr)?;
                self.outstanding += 1;
                while let Some(p) = self.pull()? { out.push(p); }
            }
        }
        Ok(out)
    }

    /// Collect output that became ready later (async encoders that hold a frame).
    pub fn poll(&mut self) -> Result<Vec<Packet>, String> {
        let mut out = vec![];
        if self.events.is_some() { self.pump(&mut out)?; }
        Ok(out)
    }

    fn pump(&mut self, out: &mut Vec<Packet>) -> Result<(), String> {
        let Some(ev) = self.events.clone() else { return Ok(()) };
        loop {
            let e = match unsafe { ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => e,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(hr(e)),
            };
            match unsafe { e.GetType() }.map_err(hr)? {
                t if t == METransformNeedInput.0 as u32 => self.need += 1,
                t if t == METransformHaveOutput.0 as u32 => { if let Some(p) = self.pull()? { out.push(p); } }
                _ => {}
            }
        }
    }

    fn input_sample(&mut self, ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, time: i64) -> Result<IMFSample, String> {
        unsafe {
            let buf = if self.gpu {
                let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false).map_err(hr)?;
                if let Ok(b2) = b.cast::<IMF2DBuffer>() { if let Ok(n) = b2.GetContiguousLength() { let _ = b.SetCurrentLength(n); } }
                b
            } else {
                // CPU path: copy the NV12 surface out (slower, only when the encoder isn't GPU-aware)
                let st = self.staging.as_ref().unwrap();
                ctx.CopyResource(st, tex);
                let (w, h) = (self.w as usize, self.h as usize);
                let size = w * h * 3 / 2;
                let b = MFCreateMemoryBuffer(size as u32).map_err(hr)?;
                let mut p = std::ptr::null_mut();
                b.Lock(&mut p, None, None).map_err(hr)?;
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                if let Err(e) = ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m)) { let _ = b.Unlock(); return Err(hr(e)); }
                let src = m.pData as *const u8;
                for row in 0..h + h / 2 {
                    std::ptr::copy_nonoverlapping(src.add(row * m.RowPitch as usize), p.add(row * w), w);
                }
                let _ = b.Unlock();
                ctx.Unmap(st, 0);
                b.SetCurrentLength(size as u32).map_err(hr)?;
                b
            };
            let s = MFCreateSample().map_err(hr)?;
            s.AddBuffer(&buf).map_err(hr)?;
            s.SetSampleTime(time).map_err(hr)?;
            s.SetSampleDuration(10_000_000 / self.fps.max(1) as i64).map_err(hr)?;
            Ok(s)
        }
    }

    /// One ProcessOutput call. None = nothing ready.
    fn pull(&mut self) -> Result<Option<Packet>, String> {
        unsafe {
            let mine = if self.provides { None } else {
                let s = MFCreateSample().map_err(hr)?;
                s.AddBuffer(&MFCreateMemoryBuffer(self.out_size).map_err(hr)?).map_err(hr)?;
                Some(s)
            };
            let mut db = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(mine), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut db, &mut status);
            let sample = std::mem::ManuallyDrop::take(&mut db[0].pSample);
            drop(std::mem::ManuallyDrop::take(&mut db[0].pEvents));
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    // the encoder renegotiated its output (e.g. added codec data): accept and retry
                    let t = self.mft.GetOutputAvailableType(0, 0).map_err(hr)?;
                    self.mft.SetOutputType(0, &t, 0).map_err(hr)?;
                    // an async MFT allows one ProcessOutput per METransformHaveOutput (anything else is
                    // E_UNEXPECTED) and announces the frame again after the change; a sync one is asked again
                    return if self.events.is_some() { Ok(None) } else { self.pull() };
                }
                Err(e) => return Err(hr(e)),
            }
            let Some(s) = sample else { return Ok(None) };
            let b = s.ConvertToContiguousBuffer().map_err(hr)?;
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            b.Lock(&mut p, None, Some(&mut len)).map_err(hr)?;
            let data = std::slice::from_raw_parts(p, len as usize).to_vec();
            let _ = b.Unlock();
            let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0 || has_idr(&data);
            let time = s.GetSampleTime().unwrap_or(0);
            self.outstanding = self.outstanding.saturating_sub(1);
            Ok(Some(Packet { data, key, time }))
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Some(ev) = &self.events { if let Ok(s) = ev.cast::<IMFShutdown>() { let _ = s.Shutdown(); } }
        }
    }
}

/// Annex-B access unit contains an IDR slice (NAL type 5)?
pub fn has_idr(au: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            if au[i + 3] & 0x1f == 5 { return true; }
            i += 3;
        } else { i += 1; }
    }
    false
}
