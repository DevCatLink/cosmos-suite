//! Hardware video decoding with the Media Foundation decoder MFT (H.264 / HEVC / HEVC Main10) on
//! the app's Direct3D 11 device (DXVA on the GPU's video engine):
//!  - low-latency mode (CODECAPI_AVLowLatencyMode + MF_LOW_LATENCY): one frame in → one frame out,
//!    no reorder buffering (the host sends no B-frames);
//!  - each call gets one whole access unit, exactly as moonlight-common-c's decode units arrive;
//!  - output samples are D3D11 textures (usually slices of a texture array) created with the
//!    shader-resource bind flag, so the renderer samples them directly — no CPU copies.

use std::ffi::c_int;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, Interface};

use super::ffi::{VIDEO_FORMAT_MASK_10BIT, VIDEO_FORMAT_MASK_AV1, VIDEO_FORMAT_MASK_H265};

fn err(e: windows::core::Error) -> String { format!("{} (0x{:08X})", e.message(), e.code().0) }

fn subtype(format: c_int) -> GUID {
    if format & VIDEO_FORMAT_MASK_AV1 != 0 { MFVideoFormat_AV1 } else if format & VIDEO_FORMAT_MASK_H265 != 0 { MFVideoFormat_HEVC } else { MFVideoFormat_H264 }
}

/// Decoder MFTs for this codec (synchronous, D3D11-aware ones first).
fn candidates(input: GUID) -> Vec<(IMFActivate, String, bool)> {
    let mut out = vec![];
    unsafe {
        let i = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: input };
        let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        if MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, Some(&i as *const _), None, &mut arr, &mut n).is_err() {
            return out;
        }
        for k in 0..n as usize {
            if let Some(a) = std::ptr::read(arr.add(k)) {
                let mut name = String::new();
                let mut buf = [0u16; 128];
                let mut len = 0u32;
                if a.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, Some(&mut len)).is_ok() { name = String::from_utf16_lossy(&buf[..len as usize]); }
                let d3d11 = a.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0;
                out.push((a, name, d3d11));
            }
        }
        if !arr.is_null() { CoTaskMemFree(Some(arr as _)); }
    }
    out.sort_by_key(|c| !c.2);
    out
}

/// Is there a D3D11 (DXVA) decoder for HEVC (else the stream asks the host for H.264)?
pub fn hevc_available() -> bool { candidates(MFVideoFormat_HEVC).iter().any(|c| c.2) }

/// A D3D11 (DXVA) AV1 decoder: Microsoft's "AV1 Video Extension" on a GPU that decodes AV1 in
/// hardware.
/// Found once by the same background check as HEVC; AV1 is offered only when it's there.
static AV1_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn check_av1() { AV1_OK.store(candidates(MFVideoFormat_AV1).iter().any(|c| c.2), std::sync::atomic::Ordering::Relaxed); }
pub fn av1_ok() -> bool { AV1_OK.load(std::sync::atomic::Ordering::Relaxed) }

pub struct Decoder {
    mft: IMFTransform,
    _manager: IMFDXGIDeviceManager,
    pub name: String,
    pub ten_bit: bool,
    pub width: u32,
    pub height: u32,
    /// Picture size the host was asked for.
    want: (u32, u32),
    time: i64,
    duration: i64,
}

// The MFT is used from moonlight-common-c's decoder thread only (created there too).
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new(device: &ID3D11Device, format: c_int, width: u32, height: u32, fps: u32) -> Result<Decoder, String> {
        let ten_bit = format & VIDEO_FORMAT_MASK_10BIT != 0;
        let list = candidates(subtype(format));
        if list.is_empty() {
            return Err(if format & VIDEO_FORMAT_MASK_AV1 != 0 {
                "No AV1 decoder is installed (install \"AV1 Video Extension\" from the Microsoft Store, or pick HEVC in the stream settings).".into()
            } else if format & VIDEO_FORMAT_MASK_H265 != 0 {
                "No HEVC decoder is installed (install \"HEVC Video Extensions\" from the Microsoft Store, or pick H.264 in the stream settings).".into()
            } else { "No H.264 decoder found.".into() });
        }
        let mut last = String::new();
        for (act, name, d3d11) in list {
            if !d3d11 { last = format!("{name}: no hardware (D3D11) support"); continue; }
            match unsafe { Self::open(&act, device, format, width, height, fps, ten_bit) } {
                Ok(mut d) => { d.name = if name.is_empty() { "Media Foundation decoder".into() } else { name }; return Ok(d); }
                Err(e) => last = format!("{name}: {e}"),
            }
        }
        Err(format!("The hardware decoder couldn't start: {last}"))
    }

    unsafe fn open(act: &IMFActivate, device: &ID3D11Device, format: c_int, w: u32, h: u32, fps: u32, ten_bit: bool) -> Result<Decoder, String> {
        unsafe {
            let mft: IMFTransform = act.ActivateObject().map_err(err)?;
            if let Ok(a) = mft.GetAttributes() {
                // low-latency decoding: no reorder buffering (Microsoft's decoders also read the
                // CODECAPI_AVLowLatencyMode codec property from the MFT's attributes)
                let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
                let _ = a.SetUINT32(&CODECAPI_AVLowLatencyMode, 1);
            }
            let mut token = 0u32;
            let mut m = None;
            MFCreateDXGIDeviceManager(&mut token, &mut m).map_err(err)?;
            let manager = m.ok_or("no DXGI device manager")?;
            manager.ResetDevice(device, token).map_err(err)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).map_err(|e| format!("D3D11 refused: {}", err(e)))?;
            let t = MFCreateMediaType().map_err(err)?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(err)?;
            t.SetGUID(&MF_MT_SUBTYPE, &subtype(format)).map_err(err)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(err)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, ((fps.max(1) as u64) << 32) | 1).map_err(err)?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1).map_err(err)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(err)?;
            mft.SetInputType(0, &t, 0).map_err(|e| format!("input type: {}", err(e)))?;
            // sampleable decoder textures → the renderer reads them directly (zero-copy)
            if let Ok(oa) = mft.GetOutputStreamAttributes(0) {
                let _ = oa.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_DECODER.0) as u32);
                let _ = oa.SetUINT32(&MF_SA_MINIMUM_OUTPUT_SAMPLE_COUNT, 4);
            }
            let mut d = Decoder { mft, _manager: manager, name: String::new(), ten_bit, width: w, height: h, want: (w, h), time: 0,
                duration: 10_000_000 / fps.max(1) as i64 };
            let _ = d.set_output(); // may only be possible after the first frame (see drain)
            let _ = d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            Ok(d)
        }
    }

    fn set_output(&mut self) -> Result<(), String> {
        let want = if self.ten_bit { MFVideoFormat_P010 } else { MFVideoFormat_NV12 };
        unsafe {
            let mut i = 0;
            while let Ok(t) = self.mft.GetOutputAvailableType(0, i) {
                if t.GetGUID(&MF_MT_SUBTYPE).ok() == Some(want) {
                    self.mft.SetOutputType(0, &t, 0).map_err(err)?;
                    if let Ok(fs) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                        let mut area = [0u8; 16];
                        let area = t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None).is_ok().then_some(area);
                        (self.width, self.height) = visible_size(((fs >> 32) as u32, fs as u32), area, self.want);
                    }
                    return Ok(());
                }
                i += 1;
            }
        }
        Err("the decoder offers no NV12/P010 output".into())
    }

    /// Feed one access unit; returns the frames that came out (normally exactly one).
    pub fn decode(&mut self, data: &[u8], idr: bool) -> Result<Vec<IMFSample>, String> {
        let mut out = Vec::new();
        unsafe {
            let buf = MFCreateMemoryBuffer(data.len() as u32).map_err(err)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None).map_err(err)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            let _ = buf.Unlock();
            buf.SetCurrentLength(data.len() as u32).map_err(err)?;
            let s = MFCreateSample().map_err(err)?;
            s.AddBuffer(&buf).map_err(err)?;
            let _ = s.SetSampleTime(self.time);
            let _ = s.SetSampleDuration(self.duration);
            if idr { let _ = s.SetUINT32(&MFSampleExtension_CleanPoint, 1); }
            self.time += self.duration;
            let mut r = self.mft.ProcessInput(0, &s, 0);
            if r.as_ref().is_err_and(|e| e.code() == MF_E_NOTACCEPTING) {
                self.drain(&mut out)?;
                r = self.mft.ProcessInput(0, &s, 0);
            }
            r.map_err(err)?;
        }
        self.drain(&mut out)?;
        Ok(out)
    }

    fn drain(&mut self, out: &mut Vec<IMFSample>) -> Result<(), String> {
        for _ in 0..8 {
            unsafe {
                let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(None), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
                let mut status = 0u32;
                let r = self.mft.ProcessOutput(0, &mut b, &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut b[0].pSample);
                drop(std::mem::ManuallyDrop::take(&mut b[0].pEvents));
                match r {
                    Ok(()) => if let Some(s) = sample { out.push(s) },
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE || e.code() == MF_E_TRANSFORM_TYPE_NOT_SET => {
                        self.set_output()?;
                    }
                    Err(e) => return Err(err(e)),
                }
            }
        }
        Ok(())
    }
}

/// The part of a decoded frame that is picture. Codecs work in blocks, so a 1080p frame can come out as
/// 1920×1088; the 8 rows of padding at the bottom must not be shown. `area` is the decoder's
/// MFVideoArea (offsets, then width and height); without one, the size asked for from the host counts.
fn visible_size(frame: (u32, u32), area: Option<[u8; 16]>, want: (u32, u32)) -> (u32, u32) {
    let le = |a: &[u8; 16], i: usize| u32::from_le_bytes([a[i], a[i + 1], a[i + 2], a[i + 3]]);
    if let Some((w, h)) = area.map(|a| (le(&a, 8), le(&a, 12))) {
        if w > 0 && h > 0 && w <= frame.0 && h <= frame.1 { return (w, h); }
    }
    let pick = |f: u32, w: u32| if w <= f && f - w < 64 { w } else { f };
    (pick(frame.0, want.0), pick(frame.1, want.1))
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
        }
    }
}

/// The D3D11 texture (and array slice) holding a decoded frame.
pub fn texture(s: &IMFSample) -> Option<(ID3D11Texture2D, u32)> {
    unsafe {
        let b = s.GetBufferByIndex(0).ok()?;
        let dx = b.cast::<IMFDXGIBuffer>().ok()?;
        let mut raw = std::ptr::null_mut();
        dx.GetResource(&ID3D11Texture2D::IID, &mut raw).ok()?;
        Some((ID3D11Texture2D::from_raw(raw), dx.GetSubresourceIndex().unwrap_or(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::visible_size;

    #[test]
    fn padding_is_cut_off() {
        let area = |w: u32, h: u32| { let mut a = [0u8; 16]; a[8..12].copy_from_slice(&w.to_le_bytes()); a[12..].copy_from_slice(&h.to_le_bytes()); Some(a) };
        assert_eq!(visible_size((1920, 1088), area(1920, 1080), (1920, 1080)), (1920, 1080));
        assert_eq!(visible_size((1920, 1088), None, (1920, 1080)), (1920, 1080));
        assert_eq!(visible_size((1280, 720), None, (1920, 1080)), (1280, 720)); // the host chose another size
        assert_eq!(visible_size((1920, 1088), area(0, 0), (1920, 1080)), (1920, 1080));
    }
}
