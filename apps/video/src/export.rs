//! Export: render frames on the GPU, read back through a small staging ring (no pipeline stalls),
//! and encode with Media Foundation's sink writer using the hardware H.264/HEVC encoder.

use std::path::PathBuf;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, Interface};

use crate::audio::{self, RATE};
use crate::gfx::RenderTarget;
use crate::media::Library;
use crate::media::decoder::DecoderPool;
use crate::model::Project;
use crate::render::Compositor;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Codec { H264, Hevc, Av1 }

/// Is there a hardware encoder for `subtype`? Media Foundation lists the GPU's encoders as
/// hardware MFTs (AMD's AMF-backed ones on the desktop's Radeon RX 7900 GRE, Qualcomm's on the
/// laptop), and the sink writer picks the same ones when hardware transforms are on.
pub fn has_hw_encoder(subtype: &windows::core::GUID) -> bool {
    unsafe {
        let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: *subtype };
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        let flags = MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&out), &mut list, &mut n).is_err() || list.is_null() { return false; }
        for a in std::slice::from_raw_parts_mut(list, n as usize) { drop(a.take()); }
        windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
        n > 0
    }
}

/// AV1 export is offered only with a hardware AV1 encoder (Windows has no software one): RDNA3
/// Radeons, RTX 40, Arc. Checked once per run.
pub fn av1_available() -> bool {
    static AV1: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AV1.get_or_init(|| has_hw_encoder(&MFVideoFormat_AV1))
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub path: PathBuf,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    /// Frames per second of the video (may differ from the project's).
    pub fps: f64,
    pub bitrate_kbps: u32,
    pub audio_kbps: u32,
    pub hardware: bool,
}

/// A frame rate as the exact fraction video files use: 29.97 is 30000/1001.
fn fraction(fps: f64) -> (u32, u32) {
    let fps = if fps.is_finite() { fps.clamp(1.0, 240.0) } else { 30.0 };
    let ntsc = (fps * 1.001).round();
    if (fps - fps.round()).abs() > 1e-3 && (fps * 1.001 - ntsc).abs() < 2e-3 { return (ntsc as u32 * 1000, 1001); }
    ((fps * 1000.0).round() as u32, 1000)
}

/// Pictures every decoder reads ahead during an export. One in 4K takes 32 MB, so PCs with little memory get fewer.
fn read_ahead(codec: Codec) -> usize {
    #[cfg(feature = "selftest")]
    if let Some(v) = std::env::var("GX_AHEAD").ok().and_then(|v| v.parse().ok()) { return v; }
    // measured on the Snapdragon X: AV1 gains nothing from it
    if codec == Codec::Av1 { return 0; }
    if crate::tune::tier() == crate::tune::Tier::Small { 1 } else { 3 }
}

const RING: usize = 3;

/// RGB → NV12 (BT.709, limited range) on the GPU so the encoder gets its native format straight
/// from video memory: no 15 MB-per-frame readback through the CPU.
const NV12_HLSL: &str = r#"
Texture2D src : register(t0); SamplerState smp : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs(uint id : SV_VertexID) { VO o; float2 p = float2((id << 1) & 2, id & 2); o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o; }
float ps_y(VO i) : SV_Target { float3 c = saturate(src.SampleLevel(smp, i.uv, 0).rgb); return (16.0 + dot(c, float3(46.559, 156.629, 15.812))) / 255.0; }
float2 ps_uv(VO i) : SV_Target {
    float3 c = saturate(src.SampleLevel(smp, i.uv, 0).rgb); // bilinear at the 2x2 centre = box filter
    float u = 128.0 + dot(c, float3(-25.664, -86.336, 112.0));
    float v = 128.0 + dot(c, float3(112.0, -101.730, -10.270));
    return float2(u, v) / 255.0;
}
"#;

/// More pictures than this never wait for the encoder at once (24 in 4K are about 300 MB).
const MAX_SURFACES: usize = 24;

/// Pictures the graphics chip may be behind with. D3D11 lets the queue grow without a limit and keeps
/// every texture in it alive, so big pictures with effects would fill the memory of a laptop. The
/// limit is about memory: 6 pictures in 4K, up to 24 smaller ones, so the chip never runs dry.
fn max_behind(w: u32, h: u32) -> usize { (6 * 3840 * 2160 / (w as usize * h as usize).max(1)).clamp(6, 24) }

/// An NV12 texture with views of its brightness and colour planes.
struct Surface {
    tex: ID3D11Texture2D,
    views: [ID3D11RenderTargetView; 2],
    /// References while nobody but us holds it.
    own_refs: u32,
}

impl Surface {
    /// The encoder holds a reference (through the sample) until it has read the picture.
    fn free(&self) -> bool { refs(&self.tex) <= self.own_refs }
}

fn refs(tex: &ID3D11Texture2D) -> u32 {
    let raw = tex.as_raw();
    unsafe {
        let Some(u) = windows::core::IUnknown::from_raw_borrowed(&raw) else { return 0 };
        (u.vtable().AddRef)(raw);
        (u.vtable().Release)(raw)
    }
}

/// GPU path: shaders that draw a picture into an NV12 surface.
struct GpuNv12 {
    device: ID3D11Device,
    desc: D3D11_TEXTURE2D_DESC,
    vs: ID3D11VertexShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    smp: ID3D11SamplerState,
    /// Pictures the encoder may still hold.
    waiting: Vec<Surface>,
    /// The encoder never lets go of any: waiting for it is pointless.
    keeps: bool,
    /// It has let go of one before.
    lets_go: bool,
    /// One per picture the graphics chip hasn't finished yet, oldest first.
    queue: std::collections::VecDeque<ID3D11Query>,
}

impl GpuNv12 {
    fn new(device: &ID3D11Device, w: u32, h: u32) -> Result<Self, String> {
        let e = |r: windows::core::Error| r.message().to_string();
        unsafe {
            let sup = device.CheckFormatSupport(DXGI_FORMAT_NV12).map_err(e)?;
            if sup & D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32 == 0 { return Err("NV12 render targets not supported".into()); }
            let td = D3D11_TEXTURE2D_DESC {
                Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default()
            };
            let vsb = crate::gfx::compile_cached("nv12", NV12_HLSL, "vs", "vs_5_0")?;
            let yb = crate::gfx::compile_cached("nv12", NV12_HLSL, "ps_y", "ps_5_0")?;
            let uvb = crate::gfx::compile_cached("nv12", NV12_HLSL, "ps_uv", "ps_5_0")?;
            let (mut vs, mut ps_y, mut ps_uv) = (None, None, None);
            device.CreateVertexShader(&vsb, None, Some(&mut vs)).map_err(e)?;
            device.CreatePixelShader(&yb, None, Some(&mut ps_y)).map_err(e)?;
            device.CreatePixelShader(&uvb, None, Some(&mut ps_uv)).map_err(e)?;
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default()
            };
            let mut smp = None;
            device.CreateSamplerState(&sd, Some(&mut smp)).map_err(e)?;
            let g = GpuNv12 { device: device.clone(), desc: td, vs: vs.unwrap(), ps_y: ps_y.unwrap(), ps_uv: ps_uv.unwrap(), smp: smp.unwrap(), waiting: Vec::new(), keeps: false, lets_go: false, queue: Default::default() };
            g.surface().map_err(e)?; // can this driver do it at all?
            Ok(g)
        }
    }

    fn surface(&self) -> windows::core::Result<Surface> {
        unsafe {
            let mut t = None;
            self.device.CreateTexture2D(&self.desc, None, Some(&mut t))?;
            let t: ID3D11Texture2D = t.unwrap();
            let view = |fmt| -> windows::core::Result<ID3D11RenderTargetView> {
                let rd = D3D11_RENDER_TARGET_VIEW_DESC { Format: fmt, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
                let mut v = None;
                self.device.CreateRenderTargetView(&t, Some(&rd), Some(&mut v))?;
                Ok(v.unwrap())
            };
            let views = [view(DXGI_FORMAT_R8_UNORM)?, view(DXGI_FORMAT_R8G8_UNORM)?];
            let own_refs = refs(&t);
            Ok(Surface { tex: t, views, own_refs })
        }
    }

    /// Wait while the encoder still holds too many pictures, so a long export can't fill the memory.
    fn make_room(&mut self, ctx: &ID3D11DeviceContext) {
        let mut since = Instant::now();
        while !self.keeps {
            let before = self.waiting.len();
            self.waiting.retain(|s| !s.free());
            if self.waiting.len() < before { since = Instant::now(); self.lets_go = true; }
            if self.waiting.len() < MAX_SURFACES { return; }
            if since.elapsed().as_secs() >= 5 {
                // an encoder that is only slow keeps its limit: count again from here
                self.keeps = !self.lets_go;
                break;
            }
            unsafe { ctx.Flush(); }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.waiting.clear();
    }

    /// Wait until the graphics chip is at most `max_behind` pictures behind.
    fn pace(&mut self, ctx: &ID3D11DeviceContext) -> windows::core::Result<()> {
        #[cfg(feature = "selftest")]
        if std::env::var_os("GX_NOPACE").is_some() { return Ok(()); }
        unsafe {
            let mut q = None;
            self.device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q))?;
            if let Some(q) = q { ctx.End(&q); self.queue.push_back(q); }
            let limit = max_behind(self.desc.Width, self.desc.Height);
            #[cfg(feature = "selftest")]
            let limit = std::env::var("GX_BEHIND").ok().and_then(|v| v.parse().ok()).unwrap_or(limit);
            let since = Instant::now();
            while self.queue.len() > limit {
                let mut done = 0i32; // stays 0 while the chip is still working (S_FALSE)
                ctx.GetData(&self.queue[0], Some(&mut done as *mut i32 as _), 4, 0)?; // fails if the device is lost
                if done != 0 || since.elapsed().as_secs() >= 5 { self.queue.pop_front(); continue; }
                std::thread::sleep(std::time::Duration::from_micros(200)); // a high-resolution timer in std
            }
        }
        Ok(())
    }

    /// `src` as a picture for the encoder, which reads it some time after WriteSample has returned; how
    /// much later is up to the driver. So every picture gets a new surface: reusing eight in turn put later
    /// pictures into earlier frames, and the Adreno's encoder can let go of one before it has read it.
    fn convert(&mut self, ctx: &ID3D11DeviceContext, src: &ID3D11ShaderResourceView) -> windows::core::Result<ID3D11Texture2D> {
        let (w, h) = (self.desc.Width, self.desc.Height);
        self.make_room(ctx);
        let s = self.surface()?;
        let [y, uv] = &s.views;
        unsafe {
            ctx.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShaderResources(0, Some(&[Some(src.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.RSSetState(None);
            for (rtv, ps, vw, vh) in [(y, &self.ps_y, w, h), (uv, &self.ps_uv, w / 2, h / 2)] {
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: vw as f32, Height: vh as f32, MaxDepth: 1.0, ..Default::default() }]));
                ctx.PSSetShader(ps, None);
                ctx.Draw(3, 0);
            }
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
        self.pace(ctx)?;
        let tex = s.tex.clone();
        if !self.keeps { self.waiting.push(s); }
        Ok(tex)
    }
}

pub struct Export {
    writer: IMFSinkWriter,
    vstream: u32,
    astream: u32,
    pub settings: Settings,
    /// The timeline as it was when Render was pressed: edits made meanwhile don't end up in the file.
    pub proj: std::rc::Rc<Project>,
    rt: RenderTarget,
    staging: Vec<ID3D11Texture2D>,
    pending: std::collections::VecDeque<(usize, u64)>, // (ring slot, frame index)
    frame: u64,
    pub total: u64,
    fps: f64,
    fps_num: u32,
    fps_den: u32,
    started: Instant,
    mixbuf: Vec<f32>,
    pcm: Vec<i16>,
    done: bool,
    /// Seconds spent on pictures, conversion, sound, handing over to the encoder.
    #[cfg(feature = "selftest")]
    pub spent: [f64; 4],
    /// Zero-copy GPU path (None = CPU readback path).
    gpu: Option<GpuNv12>,
}

/// How the graphics chip's encoder is set up: 0 as the driver likes it, 1 must not leave out pictures, and with
/// that 2 a peak above the average bit rate, 3 no limit but the average, 4 an even bit rate. Only 3 keeps every picture
/// after black on the Snapdragon X, in H.264 and in H.265 (0, 1 and 4 leave some out, 2 makes H.264 files far too small).
/// AV1 needs more: its encoder there codes pictures ahead and shows them later with a tiny sample, and those samples
/// never reach the file. 5 is 3 without reordered pictures, 6 is 3 with low delay, 7 is 3 with both.
fn encoder_mode(codec: Codec) -> u32 {
    #[cfg(feature = "selftest")]
    if let Some(v) = std::env::var("GX_ENC").ok().and_then(|v| v.parse().ok()) { return v; }
    if codec == Codec::Av1 { 7 } else { 3 }
}

fn rate_control(mode: u32, kbps: u32) -> Option<IMFAttributes> {
    let how = match mode { 2 => eAVEncCommonRateControlMode_PeakConstrainedVBR, 3 | 5..=7 => eAVEncCommonRateControlMode_UnconstrainedVBR, 4 => eAVEncCommonRateControlMode_CBR, _ => return None };
    let a = crate::media::probe::attrs(5).ok()?;
    unsafe {
        a.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, how.0 as u32).ok()?;
        a.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, kbps * 1000).ok()?;
        if mode == 6 || mode == 7 { a.SetUINT32(&CODECAPI_AVLowLatencyMode, 1).ok()?; }
        if mode == 5 || mode == 7 { a.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0).ok()?; }
        if mode == 2 { a.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, kbps * 1500).ok()?; }
    }
    Some(a)
}

/// After black or very simple pictures some encoders leave out a few to keep their bit rate: forbid it.
fn keep_every_picture(writer: &IMFSinkWriter, stream: u32, mode: u32) {
    if mode == 0 { return; }
    let r = unsafe {
        let mut p = std::ptr::null_mut();
        writer.GetServiceForStream(stream, &windows::core::GUID::zeroed(), &ICodecAPI::IID, &mut p).and_then(|_| {
            let api = ICodecAPI::from_raw(p);
            api.SetValue(&CODECAPI_AVEncCommonAllowFrameDrops, &windows::Win32::System::Variant::VARIANT::from(false))
        })
    };
    #[cfg(feature = "selftest")]
    crate::media::log(&format!("encoder mode {mode}: no left out pictures {r:?}"));
    let _ = r;
}

fn video_type(sub: &windows::core::GUID, s: &Settings, num: u32, den: u32) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((s.width as u64) << 32) | s.height as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, ((num as u64) << 32) | den as u64)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        Ok(t)
    }
}

/// Say how NV12_HLSL turned the colours into YUV, so no player has to guess.
fn tag_colours(t: &IMFMediaType) {
    unsafe {
        let _ = t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
    }
}

impl Export {
    pub fn begin(device: &ID3D11Device, manager: Option<&IMFDXGIDeviceManager>, proj: &Project, mut s: Settings) -> Result<Self, String> {
        // AV1 only exists as a hardware encoder
        if s.codec == Codec::Av1 { s.hardware = true; }
        // GPU NV12 path needs the hardware encoder and even dimensions; try it first
        if s.hardware && manager.is_some() && s.width.is_multiple_of(2) && s.height.is_multiple_of(2) {
            match Self::begin_with(device, manager, proj, s.clone()) {
                Ok(x) => return Ok(x),
                Err(err) => crate::media::log(&format!("export: GPU NV12 path unavailable ({err}); using CPU readback")),
            }
        }
        let (path, av1) = (s.path.clone(), s.codec == Codec::Av1);
        Self::begin_with(device, None, proj, s).map_err(|e| {
            // the writer had already made an empty file
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == 0) { let _ = std::fs::remove_file(&path); }
            if av1 && e.contains("0xC00D5212") { "this PC's graphics chip can't make AV1 videos. Choose H.265 or H.264.".into() } else { e }
        })
    }

    fn begin_with(device: &ID3D11Device, manager: Option<&IMFDXGIDeviceManager>, proj: &Project, s: Settings) -> Result<Self, String> {
        let e = |r: windows::core::Error| format!("{} (0x{:08X})", r.message(), r.code().0);
        let (fps_num, fps_den) = fraction(s.fps);
        let fps = fps_num as f64 / fps_den as f64;
        unsafe {
            let gpu = match manager { Some(_) => Some(GpuNv12::new(device, s.width, s.height)?), None => None };
            let a = crate::media::probe::attrs(3).map_err(e)?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, s.hardware as u32).map_err(e)?;
            // Throttling stays ON: WriteSample waits when the encoder is behind, so frames can't
            // pile up in RAM (that queue was what made long exports start fast and then crawl).
            if let Some(m) = manager { a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m).map_err(e)?; }
            let _ = std::fs::remove_file(&s.path);
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(s.path.as_os_str()), None, &a).map_err(e)?;
            let sub = match s.codec { Codec::Hevc => MFVideoFormat_HEVC, Codec::Av1 => MFVideoFormat_AV1, Codec::H264 => MFVideoFormat_H264 };
            let out = video_type(&sub, &s, fps_num, fps_den).map_err(e)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate_kbps * 1000).map_err(e)?;
            if s.codec == Codec::H264 { let _ = out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32); }
            if gpu.is_some() { tag_colours(&out); }
            let vstream = writer.AddStream(&out).map_err(e)?;
            if gpu.is_some() {
                let inp = video_type(&MFVideoFormat_NV12, &s, fps_num, fps_den).map_err(e)?;
                tag_colours(&inp);
                let mode = encoder_mode(s.codec);
                let tune = rate_control(mode, s.bitrate_kbps).filter(|t| writer.SetInputMediaType(vstream, &inp, t).is_ok());
                #[cfg(feature = "selftest")]
                if tune.is_none() { crate::media::log(&format!("encoder mode {mode}: not accepted")); }
                if tune.is_none() { writer.SetInputMediaType(vstream, &inp, None).map_err(e)?; }
                keep_every_picture(&writer, vstream, mode);
            } else {
                let inp = video_type(&MFVideoFormat_RGB32, &s, fps_num, fps_den).map_err(e)?;
                inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, s.width * 4).map_err(e)?;
                // Windows' own H.264 encoder reorders pictures (B-frames), which moves the whole video one frame later
                let mut tune = None;
                MFCreateAttributes(&mut tune, 1).map_err(e)?;
                if let Some(t) = &tune { t.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0).map_err(e)?; }
                if writer.SetInputMediaType(vstream, &inp, tune.as_ref()).is_err() { writer.SetInputMediaType(vstream, &inp, None).map_err(e)?; }
            }

            let aout = MFCreateMediaType().map_err(e)?;
            aout.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(e)?;
            aout.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).map_err(e)?;
            aout.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).map_err(e)?;
            aout.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).map_err(e)?;
            aout.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(e)?;
            aout.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, s.audio_kbps * 1000 / 8).map_err(e)?;
            let astream = writer.AddStream(&aout).map_err(e)?;
            let ain = MFCreateMediaType().map_err(e)?;
            ain.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(e)?;
            ain.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).map_err(e)?;
            ain.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).map_err(e)?;
            ain.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).map_err(e)?;
            ain.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(e)?;
            ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4).map_err(e)?;
            ain.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4).map_err(e)?;
            writer.SetInputMediaType(astream, &ain, None).map_err(e)?;
            writer.BeginWriting().map_err(e)?;

            let mut rt = RenderTarget::default();
            rt.ensure(device, s.width, s.height);
            let sd = D3D11_TEXTURE2D_DESC {
                Width: s.width, Height: s.height, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
            };
            let mut staging = Vec::new();
            for _ in 0..RING {
                let mut t = None;
                device.CreateTexture2D(&sd, None, Some(&mut t)).map_err(e)?;
                staging.push(t.unwrap());
            }
            let total = (proj.end() * fps - 1e-3).ceil().max(1.0) as u64;
            Ok(Export {
                writer, vstream, astream, settings: s, proj: std::rc::Rc::new(proj.clone()), rt, staging, pending: Default::default(), frame: 0, total, fps,
                fps_num, fps_den, started: Instant::now(), mixbuf: Vec::new(), pcm: Vec::new(), done: false, #[cfg(feature = "selftest")] spent: [0.0; 4], gpu,
            })
        }
    }

    fn frame_time(&self, i: u64) -> i64 { (i as f64 * 1e7 * self.fps_den as f64 / self.fps_num as f64).round() as i64 }

    fn write_video(&mut self, ctx: &ID3D11DeviceContext, slot: usize, idx: u64) -> windows::core::Result<()> {
        let (w, h) = (self.settings.width, self.settings.height);
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.staging[slot], 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let buf = MFCreateMemoryBuffer(w * h * 4)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), dst.add(y * w as usize * 4), w as usize * 4);
            }
            buf.Unlock()?;
            ctx.Unmap(&self.staging[slot], 0);
            buf.SetCurrentLength(w * h * 4)?;
            let smp = MFCreateSample()?;
            smp.AddBuffer(&buf)?;
            let t0 = self.frame_time(idx);
            smp.SetSampleTime(t0)?;
            smp.SetSampleDuration(self.frame_time(idx + 1) - t0)?;
            self.writer.WriteSample(self.vstream, &smp)
        }
    }

    fn write_gpu(&mut self, tex: &ID3D11Texture2D, idx: u64) -> windows::core::Result<()> {
        unsafe {
            let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() { buf.SetCurrentLength(b2.GetContiguousLength()?)?; }
            let smp = MFCreateSample()?;
            smp.AddBuffer(&buf)?;
            let t0 = self.frame_time(idx);
            smp.SetSampleTime(t0)?;
            smp.SetSampleDuration(self.frame_time(idx + 1) - t0)?;
            self.writer.WriteSample(self.vstream, &smp)
        }
    }

    fn write_audio(&mut self, proj: &Project, lib: &Library, idx: u64) -> windows::core::Result<()> {
        let s0 = (idx as f64 / self.fps * RATE as f64).round() as u64;
        let s1 = ((idx + 1) as f64 / self.fps * RATE as f64).round() as u64;
        let n = (s1 - s0) as usize;
        if n == 0 { return Ok(()); }
        self.mixbuf.resize(n * 2, 0.0);
        self.pcm.resize(n * 2, 0);
        audio::mix(proj, lib, s0 as f64 / RATE as f64, n, &mut self.mixbuf);
        audio::to_i16(&self.mixbuf, &mut self.pcm);
        unsafe {
            let bytes = (n * 4) as u32;
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(self.pcm.as_ptr() as *const u8, dst, bytes as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let smp = MFCreateSample()?;
            smp.AddBuffer(&buf)?;
            smp.SetSampleTime((s0 as f64 * 1e7 / RATE as f64) as i64)?;
            smp.SetSampleDuration((n as f64 * 1e7 / RATE as f64) as i64)?;
            self.writer.WriteSample(self.astream, &smp)
        }
    }

    /// Encode frames for up to `budget_ms`. Returns Ok(true) while more work remains.
    pub fn step(&mut self, ctx: &ID3D11DeviceContext, comp: &mut Compositor, dec: &mut DecoderPool,
                lib: &Library, budget_ms: f64) -> Result<bool, String> {
        if self.done { return Ok(false); }
        let proj = self.proj.clone();
        let proj = &*proj;
        let t_start = Instant::now();
        dec.deadline = None; // export needs exact frames
        comp.out_fps = Some(self.fps);
        dec.ahead = read_ahead(self.settings.codec);
        let r = self.encode(ctx, comp, dec, lib, budget_ms, t_start, proj);
        dec.ahead = 0;
        comp.out_fps = None;
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn encode(&mut self, ctx: &ID3D11DeviceContext, comp: &mut Compositor, dec: &mut DecoderPool, lib: &Library, budget_ms: f64,
              t_start: Instant, proj: &Project) -> Result<bool, String> {
        let e = |r: windows::core::Error| format!("{} (0x{:08X})", r.message(), r.code().0);
        while t_start.elapsed().as_secs_f64() * 1000.0 < budget_ms {
            if self.gpu.is_some() {
                if self.frame < self.total {
                    let t = self.frame as f64 / self.fps;
                    #[cfg(feature = "selftest")]
                    let mut at = vec![Instant::now()];
                    comp.render(proj, lib, dec, t, &self.rt, true, false);
                    #[cfg(feature = "selftest")]
                    at.push(Instant::now());
                    let (Some(g), Some(srv)) = (&mut self.gpu, &self.rt.srv) else { return Err("the graphics memory is full".into()) };
                    let tex = g.convert(ctx, srv).map_err(e)?;
                    #[cfg(feature = "selftest")]
                    at.push(Instant::now());
                    self.write_audio(proj, lib, self.frame).map_err(e)?;
                    #[cfg(feature = "selftest")]
                    at.push(Instant::now());
                    self.write_gpu(&tex, self.frame).map_err(e)?;
                    #[cfg(feature = "selftest")]
                    {
                        at.push(Instant::now());
                        for (sum, d) in self.spent.iter_mut().zip(at.windows(2)) { *sum += (d[1] - d[0]).as_secs_f64(); }
                    }
                    self.frame += 1;
                }
                if self.frame >= self.total {
                    unsafe { self.writer.Finalize().map_err(e)? };
                    self.done = true;
                    dec.clear();
                    return Ok(false);
                }
                continue;
            }
            if self.frame < self.total {
                let t = self.frame as f64 / self.fps;
                comp.render(proj, lib, dec, t, &self.rt, true, false);
                let slot = (self.frame as usize) % RING;
                if let Some(src) = &self.rt.tex { unsafe { ctx.CopyResource(&self.staging[slot], src) }; }
                self.pending.push_back((slot, self.frame));
                self.write_audio(proj, lib, self.frame).map_err(e)?;
                self.frame += 1;
            }
            // read back the oldest frame once the ring is full (GPU has had time to finish it)
            if self.pending.len() >= RING || (self.frame >= self.total && !self.pending.is_empty()) {
                let (slot, idx) = self.pending.pop_front().unwrap();
                self.write_video(ctx, slot, idx).map_err(e)?;
            }
            if self.frame >= self.total && self.pending.is_empty() {
                unsafe { self.writer.Finalize().map_err(e)? };
                self.done = true;
                dec.clear();
                return Ok(false);
            }
        }
        Ok(true)
    }

    #[cfg(feature = "selftest")]
    pub fn surfaces(&self) -> Option<(usize, bool)> { self.gpu.as_ref().map(|g| (g.waiting.len(), g.keeps)) }
    /// Pictures missing in the finished file.
    pub fn left_out(&self) -> u64 { crate::media::mp4::pictures(&self.settings.path).map_or(0, |n| self.total.saturating_sub(n as u64)) }
    pub fn progress(&self) -> f32 { self.frame as f32 / self.total.max(1) as f32 }
    pub fn eta_secs(&self) -> f64 {
        let p = self.progress() as f64;
        if p < 0.02 { return f64::NAN; }
        self.started.elapsed().as_secs_f64() * (1.0 - p) / p
    }
    pub fn speed(&self) -> f64 { self.frame as f64 / self.fps / self.started.elapsed().as_secs_f64().max(0.001) }
}
