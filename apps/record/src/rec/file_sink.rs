//! Recording to an MP4 file with Media Foundation's sink writer, as in Cosmos Video's export: NV12
//! surfaces from the GPU go straight to the hardware H.264/HEVC encoder through the DXGI device
//! manager, throttling stays on (WriteSample waits when the encoder is behind, so frames never pile
//! up in RAM). Audio goes in as 16-bit PCM and the sink writer encodes AAC.
//!
//! The file is a *fragmented* MP4 when Windows allows it: written in self-contained pieces (one per
//! 2-second keyframe interval), so if the engine process dies mid-recording everything up to the
//! last piece still plays. Plain MP4 (index written at the end) is the fallback. HEVC and AV1 go
//! through our own writer (`fmp4`), because Windows' takes neither in fragments.
//!
//! Every frame says when it is shown. The small recorder passes on the real capture time (variable
//! frame rate): a still screen produces no frames, and its loop re-sends the last frame about once a
//! second so players and editors see the right duration. The big window keeps a steady beat.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::Foundation::E_FAIL;
use windows::core::{GUID, HSTRING, Interface, PWSTR};

use super::audio::RATE;
use super::device::RecDevice;
use super::fmp4::{Mp4, VideoInfo};
use super::parts::Parts;
use super::replay::{AacEncoder, VideoEncoder};
use crate::config::Codec;

/// AAC rates the Windows encoder accepts (kbit/s); the small recorder uses 160.
pub const AAC_KBPS: [u32; 4] = [96, 128, 160, 192];

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Rate { Constant, Variable, Quality }

/// How to encode. `basic` is what the small recorder uses; the big window's Advanced section can
/// set everything. An encoder that doesn't know a setting ignores it.
#[derive(Clone, PartialEq, Debug)]
pub struct Encoding {
    pub codec: Codec,
    pub kbps: u32,
    pub tuned: Option<Tuning>,
    pub audio_kbps: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tuning {
    pub rate: Rate,
    /// Peak for a variable rate.
    pub max_kbps: u32,
    /// 1..100, for `Rate::Quality`.
    pub quality: u32,
    pub keyframe_secs: u32,
    pub b_frames: u32,
    /// 0 = fastest, 100 = best picture.
    pub effort: u32,
}

impl Encoding {
    pub fn basic(codec: Codec, kbps: u32) -> Encoding { Encoding { codec, kbps, tuned: None, audio_kbps: 160 } }

    /// The settings as codec properties (unsigned numbers all of them).
    pub fn properties(&self, fps: u32) -> Vec<(GUID, u32)> {
        let Some(t) = &self.tuned else { return Vec::new() };
        let mode = match t.rate { Rate::Constant => eAVEncCommonRateControlMode_CBR, Rate::Variable => eAVEncCommonRateControlMode_PeakConstrainedVBR, Rate::Quality => eAVEncCommonRateControlMode_Quality };
        let mut v = vec![(CODECAPI_AVEncCommonRateControlMode, mode.0 as u32)];
        match t.rate {
            Rate::Quality => v.push((CODECAPI_AVEncCommonQuality, t.quality.clamp(1, 100))),
            _ => v.push((CODECAPI_AVEncCommonMeanBitRate, self.kbps * 1000)),
        }
        if t.rate == Rate::Variable { v.push((CODECAPI_AVEncCommonMaxBitRate, t.max_kbps.max(self.kbps) * 1000)); }
        v.push((CODECAPI_AVEncMPVGOPSize, fps * t.keyframe_secs.max(1)));
        v.push((CODECAPI_AVEncMPVDefaultBPictureCount, t.b_frames));
        v.push((CODECAPI_AVEncCommonQualityVsSpeed, t.effort.min(100)));
        v
    }
    /// What to try in turn: all settings, without B-frames (the Adreno 680 offers them for HEVC and
    /// then refuses the type), and nothing but codec and bitrate.
    pub fn attempts(&self) -> Vec<Encoding> {
        let mut v = vec![self.clone()];
        if let Some(t) = self.tuned {
            if t.b_frames > 0 { v.push(Encoding { tuned: Some(Tuning { b_frames: 0, ..t }), ..self.clone() }); }
            v.push(Encoding { tuned: None, ..self.clone() });
        }
        v
    }
    pub fn b_frames(&self) -> u32 { self.tuned.map(|t| t.b_frames).unwrap_or(0) }
}

enum Way {
    /// Windows' sink writer encodes and writes.
    Writer { writer: IMFSinkWriter, v: u32, a: Vec<u32> },
    Own(Box<Own<std::fs::File>>),
}

/// More files of the same recording.
#[derive(Default)]
struct More {
    /// Asked for, not begun yet.
    next: Option<PathBuf>,
    files: Vec<PathBuf>,
    /// Files that get their index while the recording goes on.
    closing: Vec<std::thread::JoinHandle<std::io::Result<()>>>,
}

pub struct FileSink {
    way: Way,
    more: More,
    pub gpu: bool,
    pub encoder: String,
    w: u32,
    h: u32,
}

fn failed(e: impl std::fmt::Display) -> windows::core::Error { windows::core::Error::new(E_FAIL, e.to_string()) }

/// The encoders driven directly, their packets into our own MP4 writer.
struct Own<W: std::io::Write + std::io::Seek> {
    enc: VideoEncoder,
    aac: Vec<AacEncoder>,
    info: VideoInfo,
    audio_kbps: u32,
    out: Parts<W>,
    /// The encoder has taken nothing since then.
    stuck: Option<Instant>,
}

impl<W: std::io::Write + std::io::Seek> Own<W> {
    fn new(dev: &RecDevice, mp4: Mp4<W>, w: u32, h: u32, fps: u32, enc: &Encoding, tracks: usize) -> Result<Self, String> {
        let m = dev.manager.as_ref().ok_or("no shared graphics device")?;
        let aac = (0..tracks).map(|_| AacEncoder::new(enc.audio_kbps)).collect::<Result<_, _>>()?;
        Ok(Own { enc: VideoEncoder::new(m, enc, w, h, fps)?, aac, info: VideoInfo { codec: enc.codec, w, h }, audio_kbps: enc.audio_kbps, out: Parts::new(mp4, tracks), stuck: None })
    }

    fn pump(&mut self) -> Result<(), String> {
        let mut done = Vec::new();
        self.enc.pump(&mut |p| done.push(p))?;
        self.write(done)
    }

    fn write(&mut self, done: Vec<super::replay::Packet>) -> Result<(), String> {
        if done.is_empty() { return Ok(()); }
        let header = self.enc.header();
        for p in done { self.out.video(&p.data, header.as_deref(), p.t, p.dts, p.dur, p.key).map_err(|e| format!("the file can't be written: {e}"))?; }
        Ok(())
    }

    fn video(&mut self, tex: &ID3D11Texture2D, t: i64, dur: i64) -> Result<(), String> {
        // wait while the encoder is behind instead of losing pictures, but not for ever
        let since = Instant::now();
        loop {
            self.pump()?;
            if self.enc.ready() || since.elapsed() > Duration::from_millis(250) { break; }
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.enc.ready() { self.stuck = None; } else if self.stuck.get_or_insert(since).elapsed() > Duration::from_secs(5) {
            return Err("it no longer answers".into());
        }
        self.enc.submit(tex, t, dur)?;
        self.pump()
    }

    fn audio(&mut self, track: usize, pcm: &[i16], t: i64) -> Result<(), String> {
        if let Some(a) = self.aac.get_mut(track) { let out = &mut self.out; a.encode(pcm, t, &mut |p| out.audio(track, &p.data, p.t))?; }
        self.pump()
    }

    fn finish(mut self) -> Result<Mp4<W>, String> {
        let mut done = Vec::new();
        // even when the encoder gives up at the end, what it made so far becomes a proper file
        let end = self.enc.drain(&mut |p| done.push(p));
        let out = &mut self.out;
        for (i, a) in self.aac.iter_mut().enumerate() { let _ = a.drain(&mut |p| out.audio(i, &p.data, p.t)); }
        self.write(done)?;
        let last = self.out.finish().map_err(|e| e.to_string())?;
        end.map(|_| last)
    }
}

/// Something that takes pictures, for the short try before a recording.
trait Taker: Sized {
    type Done;
    fn take(&mut self, tex: &ID3D11Texture2D, t: i64, dur: i64) -> Result<(), String>;
    fn end(self) -> Result<Self::Done, String>;
}
impl<W: std::io::Write + std::io::Seek> Taker for Own<W> {
    type Done = Mp4<W>;
    fn take(&mut self, tex: &ID3D11Texture2D, t: i64, dur: i64) -> Result<(), String> { self.video(tex, t, dur) }
    fn end(self) -> Result<Mp4<W>, String> { self.finish() }
}
impl Taker for FileSink {
    type Done = ();
    fn take(&mut self, tex: &ID3D11Texture2D, t: i64, dur: i64) -> Result<(), String> { self.video_gpu(tex, t, dur).map_err(|r| format!("{} (0x{:08X})", r.message(), r.code().0)) }
    fn end(self) -> Result<(), String> { self.finish().map(|_| ()).map_err(|r| format!("{} (0x{:08X})", r.message(), r.code().0)) }
}

fn empty_picture(dev: &RecDevice, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default()
    };
    let mut t = None;
    unsafe { dev.device.CreateTexture2D(&d, None, Some(&mut t)).map_err(|e| e.message().to_string())?; }
    t.ok_or_else(|| "no texture".into())
}

fn try_pictures<T: Taker>(dev: &RecDevice, w: u32, h: u32, fps: u32, mut to: T) -> Result<T::Done, String> {
    let t = empty_picture(dev, w, h)?;
    let dur = 10_000_000 / fps.max(1) as i64;
    for i in 0..5 { to.take(&t, i * dur, dur).map_err(|e| format!("picture {i}: {e}"))?; }
    to.end().map_err(|e| format!("end of file: {e}"))
}

fn video_type(sub: &GUID, w: u32, h: u32, fps: u32) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        Ok(t)
    }
}

/// BT.709, limited range: what the colour conversion on the graphics chip makes. Without these
/// tags players guess, and guess wrong for small pictures.
fn tag_colours(t: &IMFMediaType) -> windows::core::Result<()> {
    unsafe {
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
    }
}

/// The pictures as the encoder gets them from the graphics chip.
pub fn nv12_type(w: u32, h: u32, fps: u32) -> windows::core::Result<IMFMediaType> {
    let t = video_type(&MFVideoFormat_NV12, w, h, fps)?;
    tag_colours(&t)?;
    Ok(t)
}

pub fn subtype(codec: Codec) -> GUID { match codec { Codec::H264 => MFVideoFormat_H264, Codec::Hevc => MFVideoFormat_HEVC, Codec::Av1 => MFVideoFormat_AV1 } }

pub fn encoded_type(codec: Codec, w: u32, h: u32, fps: u32, kbps: u32) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let sub = subtype(codec);
        let t = video_type(&sub, w, h, fps)?;
        tag_colours(&t)?;
        t.SetUINT32(&MF_MT_AVG_BITRATE, kbps * 1000)?;
        let profile = match codec { Codec::Hevc => Some(eAVEncH265VProfile_Main_420_8.0 as u32), Codec::H264 => Some(eAVEncH264VProfile_High.0 as u32), Codec::Av1 => None };
        if let Some(p) = profile { let _ = t.SetUINT32(&MF_MT_MPEG2_PROFILE, p); }
        Ok(t)
    }
}

pub fn pcm_type() -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
        Ok(t)
    }
}

pub fn aac_type(kbps: u32) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 125)?;
        Ok(t)
    }
}

pub fn attrs(n: u32) -> windows::core::Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    Ok(a.unwrap())
}

/// Name of an MFT ("Qualcomm H.264 Encoder", …) and whether it is a hardware encoder.
pub fn mft_name(t: &IMFTransform) -> (String, bool) {
    unsafe {
        let Ok(a) = t.GetAttributes() else { return ("encoder".into(), false) };
        let mut p = PWSTR::null();
        let mut n = 0u32;
        let name = if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut n).is_ok() {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        } else { String::new() };
        let hw = a.GetBlobSize(&MFT_ENUM_HARDWARE_URL_Attribute).is_ok() || a.GetStringLength(&MFT_ENUM_HARDWARE_URL_Attribute).is_ok()
            || a.GetStringLength(&MFT_ENUM_HARDWARE_VENDOR_ID_Attribute).is_ok();
        (if name.is_empty() { if hw { "hardware encoder".into() } else { "software encoder".into() } } else { name }, hw)
    }
}

/// A VT_UI4 VARIANT (the windows crate only offers VARIANT, and ICodecAPI::SetValue, together
/// with its large Ole module).
#[repr(C)]
struct VariantU32 { vt: u16, reserved: [u16; 3], value: u64, pad: u64 }

/// ICodecAPI::SetValue(key, VT_UI4 value), called through the vtable (slot 9: IUnknown's three,
/// then IsSupported, IsModifiable, GetParameterRange, GetParameterValues, GetDefaultValue, GetValue).
pub fn codec_set_u32(api: &ICodecAPI, key: &GUID, value: u32) -> bool {
    const VT_UI4: u16 = 19;
    let v = VariantU32 { vt: VT_UI4, reserved: [0; 3], value: value as u64, pad: 0 };
    unsafe {
        let this = api.as_raw();
        let vtbl = *(this as *const *const usize);
        let set: unsafe extern "system" fn(*mut std::ffi::c_void, *const GUID, *const VariantU32) -> windows::core::HRESULT = std::mem::transmute(*vtbl.add(9));
        set(this, key, &v).is_ok()
    }
}

/// Encoder tuning through ICodecAPI: a keyframe every 2 s (quick seeking in Cosmos Video).
pub fn tune(t: &IMFTransform, fps: u32) {
    if let Ok(api) = t.cast::<ICodecAPI>() { codec_set_u32(&api, &CODECAPI_AVEncMPVGOPSize, fps * 2); }
}

impl FileSink {
    /// Open the file. Returns the sink, one sentence for the user when something they chose can't
    /// be used, and the technical details for the log.
    ///
    /// Order: the chosen codec on the graphics chip, the older ones there, H.264 from main memory;
    /// each first with all settings, then without the tuning an encoder may refuse. Every file
    /// survives a crash: H.264 through Windows' writer, HEVC and AV1 through ours, because Windows'
    /// refuses them in such a file (0xC00D36B4, seen on the Adreno 680 with 26H2).
    ///
    /// `split`: the recording may go on in another file (`cut`). Only our own writer can do that.
    #[allow(clippy::too_many_arguments)]
    pub fn open(dev: &RecDevice, path: &Path, w: u32, h: u32, fps: u32, enc: &Encoding, tracks: usize, split: bool) -> Result<(Self, Option<String>, Vec<String>), String> {
        let mut log = Vec::new();
        let order: &[Codec] = match enc.codec { Codec::Av1 => &[Codec::Av1, Codec::Hevc, Codec::H264], Codec::Hevc => &[Codec::Hevc, Codec::H264], Codec::H264 => &[Codec::H264] };
        for &codec in order.iter().filter(|_| dev.manager.is_some()) {
            for e2 in (Encoding { codec, ..enc.clone() }).attempts() {
                let own = || Self::trial(dev, w, h, fps, &e2).and_then(|_| Self::own(dev, path, w, h, fps, &e2, tracks));
                let first = if codec == Codec::H264 && split { own().map_err(|e| log.push(format!("{} in our own file: {e}", codec.name()))).ok() } else { None };
                let made = if let Some(s) = first { Ok(s) } else if codec == Codec::H264 {
                    Self::create(dev, path, w, h, fps, &e2, tracks, true, &MFTranscodeContainerType_FMPEG4).or_else(|e| {
                        log.push(format!("{} in a fragmented file: {e}", codec.name()));
                        Self::create(dev, path, w, h, fps, &e2, tracks, true, &MFTranscodeContainerType_MPEG4)
                    })
                } else {
                    // some drivers only fail on the first picture: try before the recording counts on it
                    own()
                };
                match made {
                    Ok(s) => {
                        let tell = if codec != enc.codec { Some(format!("{} can't be used here, so this recording is {}.", enc.codec.name(), codec.name())) }
                            else if e2.tuned.is_some() && e2.tuned != enc.tuned { Some("This encoder can't use B-frames here, so this recording has none.".to_string()) }
                            else if e2.tuned != enc.tuned { Some("The encoder refused the advanced settings and uses its own.".to_string()) }
                            else { None };
                        log.push(format!("recording {} with {}", codec.name(), s.encoder));
                        return Ok((s, tell, log));
                    }
                    Err(e) => log.push(format!("{}{}: {e}", codec.name(), match e2.tuned { Some(t) if t.b_frames > 0 => " with B-frames", Some(_) => " with settings", None => "" })),
                }
            }
        }
        let e2 = Encoding { codec: Codec::H264, tuned: None, ..enc.clone() };
        for (container, name) in [(&MFTranscodeContainerType_FMPEG4, "fragmented"), (&MFTranscodeContainerType_MPEG4, "plain")] {
            match Self::create(dev, path, w, h, fps, &e2, tracks, false, container) {
                Ok(s) => {
                    log.push(format!("recording H.264 from main memory with {} ({name} MP4)", s.encoder));
                    return Ok((s, Some("The hardware encoder can't be used right now, so this recording needs more of the processor.".to_string()), log));
                }
                Err(e) => log.push(format!("H.264 on the processor, {name} MP4: {e}")),
            }
        }
        Err(log.join("; "))
    }

    /// Encode a few empty pictures into memory. An encoder that did it once is trusted from then on.
    fn trial(dev: &RecDevice, w: u32, h: u32, fps: u32, enc: &Encoding) -> Result<(), String> {
        static GOOD: Mutex<Vec<(Encoding, u32, u32, u32)>> = Mutex::new(Vec::new());
        let what = (enc.clone(), w, h, fps);
        if GOOD.lock().unwrap().contains(&what) { return Ok(()); }
        let m = Mp4::new(Cursor::new(Vec::new()), VideoInfo { codec: enc.codec, w, h }, 0, 0).map_err(|e| e.to_string())?;
        let n = try_pictures(dev, w, h, fps, Own::new(dev, m, w, h, fps, enc, 0)?)?.into_inner().into_inner().len();
        if n < 1000 { return Err("the encoder gave nothing back".into()); }
        GOOD.lock().unwrap().push(what);
        Ok(())
    }

    fn own(dev: &RecDevice, path: &Path, w: u32, h: u32, fps: u32, enc: &Encoding, tracks: usize) -> Result<Self, String> {
        // readable and writable: the size of the media is filled in at the front at the end
        let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let m = Mp4::new(f, VideoInfo { codec: enc.codec, w, h }, tracks, enc.audio_kbps).map_err(|e| e.to_string())?;
        let o = Own::new(dev, m, w, h, fps, enc, tracks)?;
        Ok(FileSink { encoder: format!("{} (hardware)", o.enc.name), way: Way::Own(Box::new(o)), more: More::default(), gpu: true, w, h })
    }

    /// A short file of empty pictures from the encoder as a stream uses it.
    pub fn stream_try(dev: &RecDevice, path: &Path, w: u32, h: u32, fps: u32, enc: &Encoding) -> Result<String, String> {
        let s = Self::own(dev, path, w, h, fps, enc, 0)?;
        let n = s.encoder.clone();
        try_pictures(dev, w, h, fps, s)?;
        Ok(n)
    }

    /// A file made in one certain way, for the encoder test: "own", "memory" (from main memory) or Windows' writer.
    pub fn by_way(dev: &RecDevice, path: &Path, w: u32, h: u32, fps: u32, enc: &Encoding, way: &str) -> Result<Self, String> {
        if way == "own" { Self::own(dev, path, w, h, fps, enc, 0) } else { Self::create(dev, path, w, h, fps, enc, 0, way != "memory", &MFTranscodeContainerType_FMPEG4) }
    }

    /// How many pictures a second the encoder makes, without anything else to do. Gives up as soon as
    /// it can't reach `spare` × `fps` any more.
    pub fn speed(dev: &RecDevice, w: u32, h: u32, fps: u32, enc: &Encoding, spare: f32) -> Result<f32, String> {
        const PICTURES: u32 = 90;
        let file = std::env::temp_dir().join(format!("galaxy-record-speed-{}.mp4", std::process::id()));
        let way = if enc.codec == Codec::H264 { "windows" } else { "own" };
        let r = (|| {
            let t = empty_picture(dev, w, h)?;
            let mut s = Self::by_way(dev, &file, w, h, fps, enc, way)?;
            let dur = 10_000_000 / fps.max(1) as i64;
            let text = |e: windows::core::Error| format!("{} (0x{:08X})", e.message(), e.code().0);
            // the first picture sets everything up
            s.video_gpu(&t, 0, dur).map_err(text)?;
            let since = Instant::now();
            let longest = Duration::from_secs_f32(if spare > 0.0 { PICTURES as f32 / (fps as f32 * spare) } else { 20.0 });
            for i in 1..PICTURES {
                s.video_gpu(&t, i as i64 * dur, dur).map_err(text)?;
                if since.elapsed() > longest { return Err(format!("too slow, {i} pictures in {} ms", since.elapsed().as_millis())); }
            }
            s.finish().map_err(text)?;
            Ok((PICTURES - 1) as f32 / since.elapsed().as_secs_f32())
        })();
        let _ = std::fs::remove_file(&file);
        r
    }

    /// Which ways of writing work here, for the encoder check: Windows' two containers, and ours.
    pub fn check(dev: &RecDevice, w: u32, h: u32, fps: u32, enc: &Encoding, way: &str) -> Result<String, String> {
        if way == "own" { Self::trial(dev, w, h, fps, enc)?; return Ok("works".into()); }
        let file = std::env::temp_dir().join(format!("galaxy-record-test-{}.mp4", std::process::id()));
        let c = if way == "plain" { &MFTranscodeContainerType_MPEG4 } else { &MFTranscodeContainerType_FMPEG4 };
        let r = Self::create(dev, &file, w, h, fps, enc, 0, true, c).and_then(|s| { let n = s.encoder.clone(); try_pictures(dev, w, h, fps, s)?; Ok(n) });
        let _ = std::fs::remove_file(&file);
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn create(dev: &RecDevice, path: &Path, w: u32, h: u32, fps: u32, enc: &Encoding, tracks: usize, gpu: bool, container: &GUID) -> Result<Self, String> {
        let e = |r: windows::core::Error| format!("{} (0x{:08X})", r.message(), r.code().0);
        unsafe {
            let a = attrs(4).map_err(e)?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).map_err(e)?;
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, container).map_err(e)?;
            // screen content: no B-frame lookahead, less encoder memory and latency
            if enc.b_frames() == 0 { let _ = a.SetUINT32(&MF_LOW_LATENCY, 1); }
            if gpu && let Some(m) = &dev.manager { a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m).map_err(e)?; }
            let _ = std::fs::remove_file(path);
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &a).map_err(e)?;
            let v = writer.AddStream(&encoded_type(enc.codec, w, h, fps, enc.kbps).map_err(e)?).map_err(e)?;
            let input = if gpu {
                nv12_type(w, h, fps).map_err(e)?
            } else {
                let t = video_type(&MFVideoFormat_RGB32, w, h, fps).map_err(e)?;
                t.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4).map_err(e)?;
                t
            };
            let props = enc.properties(fps);
            let params = if props.is_empty() { None } else {
                let p = attrs(props.len() as u32).map_err(e)?;
                for (k, x) in &props { p.SetUINT32(k, *x).map_err(e)?; }
                Some(p)
            };
            writer.SetInputMediaType(v, &input, params.as_ref()).map_err(e)?;
            let mut aa = Vec::new();
            for _ in 0..tracks {
                let s = writer.AddStream(&aac_type(enc.audio_kbps).map_err(e)?).map_err(e)?;
                writer.SetInputMediaType(s, &pcm_type().map_err(e)?, None).map_err(e)?;
                aa.push(s);
            }
            let mut encoder = if gpu { "hardware encoder".to_string() } else { "encoder".to_string() };
            if let Ok(x) = writer.cast::<IMFSinkWriterEx>() {
                for i in 0..4 {
                    let mut cat = GUID::zeroed();
                    let mut t = None;
                    if x.GetTransformForStream(v, i, Some(&mut cat), &mut t).is_err() { break; }
                    if let (Some(t), true) = (t, cat == MFT_CATEGORY_VIDEO_ENCODER) {
                        if enc.tuned.is_none() { tune(&t, fps); }
                        let (name, hw) = mft_name(&t);
                        encoder = format!("{name}{}", if hw { " (hardware)" } else { "" });
                    }
                }
            }
            writer.BeginWriting().map_err(e)?;
            Ok(FileSink { way: Way::Writer { writer, v, a: aa }, more: More::default(), gpu, encoder, w, h })
        }
    }

    fn sample(buf: &IMFMediaBuffer, t: i64, dur: i64) -> windows::core::Result<IMFSample> {
        unsafe {
            let s = MFCreateSample()?;
            s.AddBuffer(buf)?;
            s.SetSampleTime(t)?;
            s.SetSampleDuration(dur)?;
            Ok(s)
        }
    }

    /// An NV12 ring texture (GPU path). Blocks while the encoder is behind.
    pub fn video_gpu(&mut self, tex: &ID3D11Texture2D, t: i64, dur: i64) -> windows::core::Result<()> {
        let (writer, v) = match &mut self.way { Way::Own(o) => { o.video(tex, t, dur).map_err(failed)?; self.settle(); return Ok(()); } Way::Writer { writer, v, .. } => (writer, *v) };
        unsafe {
            let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() { buf.SetCurrentLength(b2.GetContiguousLength()?)?; }
            writer.WriteSample(v, &Self::sample(&buf, t, dur)?)
        }
    }

    /// A BGRA frame in memory (CPU path).
    pub fn video_cpu(&mut self, bgra: &[u8], t: i64, dur: i64) -> windows::core::Result<()> {
        // our own writer only takes pictures from the graphics chip
        let Way::Writer { writer, v, .. } = &self.way else { return Ok(()) };
        let len = self.w * self.h * 4;
        unsafe {
            let buf = MFCreateMemoryBuffer(len)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), dst, (len as usize).min(bgra.len()));
            buf.Unlock()?;
            buf.SetCurrentLength(len)?;
            writer.WriteSample(*v, &Self::sample(&buf, t, dur)?)
        }
    }

    pub fn audio(&mut self, track: usize, pcm: &[i16], t: i64) -> windows::core::Result<()> {
        let (writer, a) = match &mut self.way { Way::Own(o) => { o.audio(track, pcm, t).map_err(failed)?; self.settle(); return Ok(()); } Way::Writer { writer, a, .. } => (writer, a) };
        let Some(&s) = a.get(track) else { return Ok(()) };
        let bytes = (pcm.len() * 2) as u32;
        if bytes == 0 { return Ok(()); }
        unsafe {
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, dst, bytes as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let dur = super::audio::frames_to_100ns((pcm.len() / 2) as i64);
            writer.WriteSample(s, &Self::sample(&buf, t, dur)?)
        }
    }

    /// Can go on in another file.
    pub fn splits(&self) -> bool { matches!(self.way, Way::Own(_)) }

    /// When the running file began (100 ns) and its size; None while a cut is on its way.
    pub fn part(&self) -> Option<(i64, u64)> { match &self.way { Way::Own(o) if !o.out.cutting() => Some(o.out.now()), _ => None } }

    /// Go on in the file `path` from the next picture after `t` on.
    pub fn cut(&mut self, path: PathBuf, t: i64) -> std::io::Result<()> {
        let Way::Own(o) = &mut self.way else { return Ok(()) };
        let m = std::fs::File::create(&path).and_then(|f| Mp4::new(f, o.info, o.aac.len(), o.audio_kbps)).inspect_err(|_| { let _ = std::fs::remove_file(&path); })?;
        o.out.cut(m, t);
        o.enc.want_key();
        self.more.next = Some(path);
        Ok(())
    }

    /// After a cut: note the new file, and give the old one its index without holding anything up.
    fn settle(&mut self) {
        let Way::Own(o) = &mut self.way else { return };
        if o.out.cuts as usize > self.more.files.len() && let Some(p) = self.more.next.take() { self.more.files.push(p); }
        for mut m in o.out.take_full() { self.more.closing.push(std::thread::spawn(move || m.finish())); }
    }

    /// Close everything. Returns the files after the first one.
    pub fn finish(self) -> windows::core::Result<Vec<PathBuf>> {
        let mut more = self.more;
        let r = match self.way { Way::Own(o) => o.finish().map(|_| ()).map_err(failed), Way::Writer { writer, .. } => unsafe { writer.Finalize() } };
        // asked for at the very end, nothing came any more
        if let Some(p) = more.next.take() {
            if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1000) { more.files.push(p); } else { let _ = std::fs::remove_file(&p); }
        }
        for c in more.closing { c.join().unwrap_or_else(|_| Err(std::io::Error::other("stopped"))).map_err(failed)?; }
        r.map(|_| more.files)
    }
}
