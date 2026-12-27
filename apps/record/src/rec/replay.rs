//! Instant replay: the last 30–120 s kept as *encoded* packets in RAM (H.264 from the hardware
//! encoder, AAC from the Windows AAC encoder), so the buffer costs about bitrate × length of memory
//! and almost no CPU. Saving muxes the packets into an MP4 without re-encoding.
//!
//! The sink writer cannot hand out encoded packets, so here the encoder MFTs are driven directly:
//! the hardware H.264 MFT is asynchronous (it asks for input and announces output through events,
//! polled from the record loop without blocking), the AAC MFT is synchronous.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, HSTRING, Interface};

use super::file_sink::{Encoding, aac_type, attrs, codec_set_u32, encoded_type, mft_name, pcm_type, nv12_type, subtype, tune};

#[derive(Clone)]
pub struct Packet {
    pub data: Arc<Vec<u8>>,
    pub t: i64,
    /// When it has to be decoded; earlier than `t` with B-frames.
    pub dts: i64,
    pub dur: i64,
    pub key: bool,
}

fn err(r: windows::core::Error) -> String { format!("{} (0x{:08X})", r.message(), r.code().0) }

/// First MFT of a category for input → output subtypes (hardware first when asked).
pub fn find_mft(category: GUID, major: GUID, input: GUID, output: GUID, hardware: bool) -> Option<IMFTransform> {
    unsafe {
        let i = MFT_REGISTER_TYPE_INFO { guidMajorType: major, guidSubtype: input };
        let o = MFT_REGISTER_TYPE_INFO { guidMajorType: major, guidSubtype: output };
        let flags = if hardware { MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER } else { MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER };
        let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        MFTEnumEx(category, flags, Some(&i as *const _), Some(&o as *const _), &mut arr, &mut n).ok()?;
        let mut acts = Vec::new();
        for k in 0..n as usize { if let Some(a) = std::ptr::read(arr.add(k)) { acts.push(a); } }
        if !arr.is_null() { CoTaskMemFree(Some(arr as _)); }
        acts.iter().find_map(|a| a.ActivateObject::<IMFTransform>().ok())
    }
}

// ---------- hardware video encoder (async MFT) ----------

pub struct VideoEncoder {
    mft: IMFTransform,
    events: IMFMediaEventGenerator,
    api: Option<ICodecAPI>,
    need: u32,
    queue: VecDeque<IMFSample>,
    provides: bool,
    out_size: u32,
    pub out_type: IMFMediaType,
    pub name: String,
    last_key: i64,
    key_every: i64,
    /// Times of the frames the encoder took, in order: pictures come out in decoding order, so the
    /// n-th one out is decoded when the n-th one went in (earlier by the B-frames it may wait for).
    taken: VecDeque<i64>,
    delay: i64,
    drained: bool,
    /// Frames dropped because the encoder had not asked for more yet.
    pub dropped: u64,
}

impl VideoEncoder {
    pub fn new(manager: &IMFDXGIDeviceManager, enc: &Encoding, w: u32, h: u32, fps: u32) -> Result<Self, String> {
        let sub = subtype(enc.codec);
        let mft = find_mft(MFT_CATEGORY_VIDEO_ENCODER, MFMediaType_Video, MFVideoFormat_NV12, sub, true)
            .ok_or_else(|| "no hardware video encoder".to_string())?;
        unsafe {
            let a = mft.GetAttributes().map_err(err)?;
            if a.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 1 { a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).map_err(err)?; }
            if enc.b_frames() == 0 { let _ = a.SetUINT32(&MF_LOW_LATENCY, 1); }
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).map_err(err)?;
            let api = mft.cast::<ICodecAPI>().ok();
            // rate control and B-frames have to be known before the types are set
            let mut delay = 0;
            if let Some(api) = &api {
                for (k, v) in enc.properties(fps) {
                    let ok = codec_set_u32(api, &k, v);
                    if ok && k == CODECAPI_AVEncMPVDefaultBPictureCount { delay = v as i64 * 10_000_000 / fps.max(1) as i64; }
                }
            }
            // encoders want the output type first
            mft.SetOutputType(0, &encoded_type(enc.codec, w, h, fps, enc.kbps).map_err(err)?, 0).map_err(err)?;
            mft.SetInputType(0, &nv12_type(w, h, fps).map_err(err)?, 0).map_err(err)?;
            if enc.tuned.is_none() { tune(&mft, fps); }
            let key_every = enc.tuned.map(|t| t.keyframe_secs.max(1) as i64).unwrap_or(2) * 10_000_000;
            let info = mft.GetOutputStreamInfo(0).map_err(err)?;
            let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
            let events: IMFMediaEventGenerator = mft.cast().map_err(|_| "the encoder is not asynchronous".to_string())?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).map_err(err)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).map_err(err)?;
            let out_type = mft.GetOutputCurrentType(0).map_err(err)?;
            let (name, _) = mft_name(&mft);
            Ok(VideoEncoder { mft, events, api, need: 0, queue: VecDeque::new(), provides, out_size: info.cbSize.max(1 << 20), out_type, name, last_key: i64::MIN / 2, key_every, taken: VecDeque::new(), delay, drained: false, dropped: 0 })
        }
    }

    /// Room for another picture without dropping one.
    pub fn ready(&self) -> bool { self.queue.len() < 2 }

    /// The sequence header, when the encoder keeps it apart from the pictures.
    pub fn header(&self) -> Option<Vec<u8>> {
        let t = &self.out_type;
        unsafe {
            let mut b = vec![0u8; t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).ok()? as usize];
            t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut b, None).ok().map(|_| b)
        }
    }

    /// No more pictures: let the encoder finish the ones it has.
    pub fn drain(&mut self, out: &mut impl FnMut(Packet)) -> Result<(), String> {
        let since = std::time::Instant::now();
        let mut asked = false;
        loop {
            self.pump(out)?;
            if self.drained { return Ok(()); }
            if self.queue.is_empty() && !asked {
                asked = true;
                unsafe {
                    let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                    self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0).map_err(err)?;
                }
            }
            if since.elapsed().as_secs() >= 4 { return Err("the encoder didn't finish".into()); }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Make the next picture a keyframe.
    pub fn want_key(&mut self) { self.last_key = i64::MIN / 2; }

    pub fn submit(&mut self, tex: &ID3D11Texture2D, t: i64, dur: i64) -> Result<(), String> {
        unsafe {
            let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false).map_err(err)?;
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() { let _ = buf.SetCurrentLength(b2.GetContiguousLength().unwrap_or(0)); }
            let s = MFCreateSample().map_err(err)?;
            s.AddBuffer(&buf).map_err(err)?;
            s.SetSampleTime(t).map_err(err)?;
            s.SetSampleDuration(dur).map_err(err)?;
            // a keyframe at least every 2 s of *time* (a still screen sends 1 frame/s), so the
            // buffer can always be cut close to its start
            if t - self.last_key >= self.key_every {
                if let Some(api) = &self.api { codec_set_u32(api, &CODECAPI_AVEncVideoForceKeyFrame, 1); }
                self.last_key = t;
            }
            if self.queue.len() >= 2 { self.queue.pop_front(); self.dropped += 1; }
            self.queue.push_back(s);
        }
        Ok(())
    }

    /// Handle pending encoder events without blocking; finished packets go to `out`.
    pub fn pump(&mut self, out: &mut impl FnMut(Packet)) -> Result<(), String> {
        unsafe {
            loop {
                while self.need > 0 {
                    let Some(s) = self.queue.pop_front() else { break };
                    self.mft.ProcessInput(0, &s, 0).map_err(err)?;
                    self.taken.push_back(s.GetSampleTime().unwrap_or(0));
                    self.need -= 1;
                }
                let ev = match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Ok(ev) => ev,
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                    Err(e) => return Err(err(e)),
                };
                match ev.GetType().map_err(err)? {
                    x if x == METransformNeedInput.0 as u32 => self.need += 1,
                    x if x == METransformHaveOutput.0 as u32 => self.output(out)?,
                    x if x == METransformDrainComplete.0 as u32 => self.drained = true,
                    _ => {}
                }
            }
        }
    }

    fn output(&mut self, out: &mut impl FnMut(Packet)) -> Result<(), String> {
        unsafe {
            let given = if self.provides { None } else {
                let s = MFCreateSample().map_err(err)?;
                s.AddBuffer(&MFCreateMemoryBuffer(self.out_size).map_err(err)?).map_err(err)?;
                Some(s)
            };
            let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(given), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut b, &mut status);
            let sample = std::mem::ManuallyDrop::take(&mut b[0].pSample);
            drop(std::mem::ManuallyDrop::take(&mut b[0].pEvents));
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = self.mft.GetOutputAvailableType(0, 0).map_err(err)?;
                    self.mft.SetOutputType(0, &t, 0).map_err(err)?;
                    self.out_type = self.mft.GetOutputCurrentType(0).map_err(err)?;
                    return Ok(());
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) => return Err(err(e)),
            }
            if let Some(s) = sample && let Some(mut p) = to_packet(&s) {
                p.dts = self.taken.pop_front().map(|t| t - self.delay).unwrap_or(p.t).min(p.t);
                out(p);
            }
            // the sequence header may only appear on the output type after the first frame
            if self.out_type.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).is_err()
                && let Ok(t) = self.mft.GetOutputCurrentType(0) { self.out_type = t; }
        }
        Ok(())
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.events.cast::<IMFShutdown>() { let _ = s.Shutdown(); }
        }
    }
}

fn to_packet(s: &IMFSample) -> Option<Packet> {
    unsafe {
        let t = s.GetSampleTime().ok()?;
        let dur = s.GetSampleDuration().unwrap_or(0);
        let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1;
        let buf = s.ConvertToContiguousBuffer().ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        buf.Lock(&mut p, None, Some(&mut len)).ok()?;
        let data = std::slice::from_raw_parts(p, len as usize).to_vec();
        let _ = buf.Unlock();
        Some(Packet { data: Arc::new(data), t, dts: t, dur, key })
    }
}

// ---------- AAC (sync MFT) ----------

pub struct AacEncoder { mft: IMFTransform, pub out_type: IMFMediaType, out_size: u32, provides: bool }

impl AacEncoder {
    pub fn new(kbps: u32) -> Result<Self, String> {
        let mft = find_mft(MFT_CATEGORY_AUDIO_ENCODER, MFMediaType_Audio, MFAudioFormat_PCM, MFAudioFormat_AAC, false)
            .ok_or_else(|| "no AAC encoder".to_string())?;
        unsafe {
            // the AAC encoder wants the input type first
            mft.SetInputType(0, &pcm_type().map_err(err)?, 0).map_err(err)?;
            mft.SetOutputType(0, &aac_type(kbps).map_err(err)?, 0).map_err(err)?;
            let out_type = mft.GetOutputCurrentType(0).map_err(err)?;
            let info = mft.GetOutputStreamInfo(0).map_err(err)?;
            let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            Ok(AacEncoder { mft, out_type, out_size: info.cbSize.max(8192), provides })
        }
    }

    pub fn encode(&mut self, pcm: &[i16], t: i64, out: &mut impl FnMut(Packet)) -> Result<(), String> {
        let bytes = (pcm.len() * 2) as u32;
        if bytes == 0 { return Ok(()); }
        unsafe {
            let buf = MFCreateMemoryBuffer(bytes).map_err(err)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None).map_err(err)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, dst, bytes as usize);
            let _ = buf.Unlock();
            buf.SetCurrentLength(bytes).map_err(err)?;
            let s = MFCreateSample().map_err(err)?;
            s.AddBuffer(&buf).map_err(err)?;
            s.SetSampleTime(t).map_err(err)?;
            s.SetSampleDuration(super::audio::frames_to_100ns((pcm.len() / 2) as i64)).map_err(err)?;
            self.mft.ProcessInput(0, &s, 0).map_err(err)?;
        }
        self.output(out)
    }

    /// No more sound: the last packet, filled up with silence.
    pub fn drain(&mut self, out: &mut impl FnMut(Packet)) -> Result<(), String> {
        unsafe { self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0).map_err(err)?; }
        self.output(out)
    }

    fn output(&mut self, out: &mut impl FnMut(Packet)) -> Result<(), String> {
        unsafe {
            loop {
                let given = if self.provides { None } else {
                    let o = MFCreateSample().map_err(err)?;
                    o.AddBuffer(&MFCreateMemoryBuffer(self.out_size).map_err(err)?).map_err(err)?;
                    Some(o)
                };
                let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(given), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
                let mut status = 0u32;
                let r = self.mft.ProcessOutput(0, &mut b, &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut b[0].pSample);
                drop(std::mem::ManuallyDrop::take(&mut b[0].pEvents));
                match r {
                    Ok(()) => { if let Some(p) = sample.as_ref().and_then(to_packet) { out(Packet { key: true, ..p }); } }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) => return Err(err(e)),
                }
            }
        }
    }
}

// ---------- the ring ----------

#[derive(Default)]
pub struct Ring { video: VecDeque<Packet>, audio: VecDeque<Packet>, pub bytes: usize, window: i64 }

impl Ring {
    pub fn new(secs: u32) -> Self { Ring { window: secs as i64 * 10_000_000, ..Default::default() } }

    /// Keep more or less from now on.
    pub fn set_secs(&mut self, secs: u32) { self.window = secs as i64 * 10_000_000; }

    pub fn push_video(&mut self, p: Packet) {
        self.bytes += p.data.len();
        self.video.push_back(p);
        // drop whole GOPs from the front while the rest still covers the window
        let newest = self.video.back().map(|p| p.t).unwrap_or(0);
        let cut = self.video.iter().enumerate().skip(1).filter(|(_, p)| p.key && newest - p.t >= self.window).map(|(i, _)| i).next_back();
        if let Some(k) = cut {
            for p in self.video.drain(..k) { self.bytes -= p.data.len(); }
        }
        let start = self.video.front().map(|p| p.t).unwrap_or(0);
        while self.audio.front().is_some_and(|a| a.t < start - 5_000_000) {
            let a = self.audio.pop_front().unwrap();
            self.bytes -= a.data.len();
        }
    }

    pub fn push_audio(&mut self, p: Packet) {
        self.bytes += p.data.len();
        self.audio.push_back(p);
    }

    pub fn seconds(&self) -> f64 {
        match (self.video.front(), self.video.back()) { (Some(a), Some(b)) => (b.t - a.t) as f64 / 1e7, _ => 0.0 }
    }

    /// The buffer as it is now, starting at a keyframe.
    pub fn snapshot(&self) -> (Vec<Packet>, Vec<Packet>) {
        let first_key = self.video.iter().position(|p| p.key).unwrap_or(0);
        let v: Vec<Packet> = self.video.iter().skip(first_key).cloned().collect();
        let start = v.first().map(|p| p.t).unwrap_or(0);
        let a = self.audio.iter().filter(|p| p.t >= start).cloned().collect();
        (v, a)
    }
}

// ---------- saving ----------

/// A media type flattened to bytes, so the save thread can rebuild it (COM objects stay on the
/// record thread).
pub fn type_blob(t: &IMFMediaType) -> Option<Vec<u8>> {
    unsafe {
        let n = MFGetAttributesAsBlobSize(t).ok()?;
        let mut b = vec![0u8; n as usize];
        MFGetAttributesAsBlob(t, &mut b).ok()?;
        Some(b)
    }
}

fn type_from_blob(b: &[u8]) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        MFInitAttributesFromBlob(&t, b)?;
        Ok(t)
    }
}

/// SPS/PPS (and VPS for HEVC) of an Annex-B keyframe, as the MP4 sink wants them in
/// MF_MT_MPEG_SEQUENCE_HEADER (start codes kept).
fn parameter_sets(frame: &[u8], hevc: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= frame.len() {
        if frame[i] == 0 && frame[i + 1] == 0 && frame[i + 2] == 1 { starts.push(i + 3); i += 3; } else { i += 1; }
    }
    for (k, &s) in starts.iter().enumerate() {
        let mut end = starts.get(k + 1).map(|&n| n - 3).unwrap_or(frame.len());
        while end > s && frame[end - 1] == 0 { end -= 1; }
        if s >= frame.len() { continue; }
        let ps = if hevc { matches!((frame[s] >> 1) & 0x3f, 32..=34) } else { matches!(frame[s] & 0x1f, 7 | 8) };
        if ps { out.extend_from_slice(&[0, 0, 0, 1]); out.extend_from_slice(&frame[s..end]); }
    }
    out
}

/// Write the packets to `path` (no re-encoding).
pub fn save(path: &Path, vtype: &[u8], atype: Option<&[u8]>, video: &[Packet], audio: &[Packet]) -> Result<PathBuf, String> {
    let first = video.first().ok_or_else(|| "The replay buffer is still empty.".to_string())?;
    let base = first.t;
    unsafe {
        let vt = type_from_blob(vtype).map_err(err)?;
        if vt.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).is_err() {
            let hevc = vt.GetGUID(&MF_MT_SUBTYPE).map(|g| g == MFVideoFormat_HEVC).unwrap_or(false);
            let ps = parameter_sets(&first.data, hevc);
            if !ps.is_empty() { let _ = vt.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &ps); }
        }
        let a = attrs(1).map_err(err)?;
        a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4).map_err(err)?;
        let w = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &a).map_err(err)?;
        let vs = w.AddStream(&vt).map_err(err)?;
        w.SetInputMediaType(vs, &vt, None).map_err(err)?;
        let mut as_ = None;
        if let Some(b) = atype.filter(|_| !audio.is_empty()) {
            let at = type_from_blob(b).map_err(err)?;
            let s = w.AddStream(&at).map_err(err)?;
            w.SetInputMediaType(s, &at, None).map_err(err)?;
            as_ = Some(s);
        }
        w.BeginWriting().map_err(err)?;
        let write = |stream: u32, p: &Packet| -> windows::core::Result<()> {
            let buf = MFCreateMemoryBuffer(p.data.len() as u32)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(p.data.as_ptr(), dst, p.data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(p.data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(p.t - base)?;
            s.SetSampleDuration(p.dur.max(1))?;
            if p.key { s.SetUINT32(&MFSampleExtension_CleanPoint, 1)?; }
            w.WriteSample(stream, &s)
        };
        // interleave by time
        let (mut i, mut j) = (0, 0);
        while i < video.len() || j < audio.len() {
            let take_video = j >= audio.len() || as_.is_none() || (i < video.len() && video[i].t <= audio[j].t);
            if take_video {
                if i >= video.len() { break; }
                write(vs, &video[i]).map_err(err)?;
                i += 1;
            } else {
                if let Some(s) = as_ { write(s, &audio[j]).map_err(err)?; }
                j += 1;
            }
        }
        w.Finalize().map_err(err)?;
    }
    Ok(path.to_path_buf())
}
