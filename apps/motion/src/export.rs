//! Render queue output: MP4 (H.264/HEVC through Media Foundation's sink writer — the GPU converts
//! to NV12 so the hardware encoder reads frames straight from video memory) and PNG sequences
//! (with or without alpha; encoding runs on an EcoQoS worker so the UI stays fluid).

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, IUnknown, Interface};

use galaxy_gfx::RenderTarget;

use crate::sound::{Piece, RATE};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format { H264, Hevc, Av1, Png, PngAlpha }

impl Format {
    pub const ALL: [Format; 5] = [Format::H264, Format::Hevc, Format::Av1, Format::Png, Format::PngAlpha];
    pub fn name(self) -> &'static str {
        match self { Format::H264 => "MP4 · H.264", Format::Hevc => "MP4 · H.265 (HEVC)", Format::Av1 => "MP4 · AV1", Format::Png => "PNG sequence", Format::PngAlpha => "PNG sequence + alpha" }
    }
    pub fn is_video(self) -> bool { matches!(self, Format::H264 | Format::Hevc | Format::Av1) }
    /// What this PC can render to: AV1 only with a hardware AV1 encoder (Windows has no software
    /// one), e.g. the desktop's Radeon RX 7900 GRE; the laptop's list stays as it was.
    pub fn offered(self) -> bool { self != Format::Av1 || av1_available() }
}

/// Is there a hardware AV1 encoder (a hardware MFT: AMD AMF, NVENC, Quick Sync)? Checked once.
pub fn av1_available() -> bool {
    static AV1: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AV1.get_or_init(|| unsafe {
        let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_AV1 };
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        let flags = MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&out), &mut list, &mut n).is_err() || list.is_null() { return false; }
        for a in std::slice::from_raw_parts_mut(list, n as usize) { drop(a.take()); }
        windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
        n > 0
    })
}

#[derive(Clone)]
pub struct Settings {
    /// MP4: the file. PNG: the folder (frames are `<prefix>_00000.png`).
    pub path: PathBuf,
    pub prefix: String,
    pub format: Format,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub bitrate_kbps: u32,
    pub hardware: bool,
    /// Composition time range [t0, t1).
    pub t0: f64,
    pub t1: f64,
    /// What is heard, in composition time.
    pub sound: Vec<Piece>,
}

enum Writer { Mp4(Mp4), Png(Png) }

pub struct Job {
    pub settings: Settings,
    writer: Writer,
    /// The caller renders each frame into this target, then calls `submit`.
    pub rt: RenderTarget,
    frame: u64,
    pub total: u64,
    /// There is a sound, but Windows can't encode it.
    pub silent: bool,
    started: Instant,
}

impl Job {
    pub fn begin(device: &ID3D11Device, manager: Option<&IMFDXGIDeviceManager>, mut s: Settings) -> Result<Job, String> {
        if s.format.is_video() { s.w &= !1; s.h &= !1; }
        s.w = s.w.max(2);
        s.h = s.h.max(2);
        let total = ((s.t1 - s.t0) * s.fps).round().max(1.0) as u64;
        let mut silent = false;
        let writer = if s.format.is_video() {
            // GPU NV12 path first; some drivers refuse it, then read back through the CPU
            let open = |s: &Settings| match manager.filter(|_| s.hardware) {
                Some(m) => Mp4::new(device, Some(m), s).or_else(|e| { crate::media::log(&format!("export: GPU path unavailable ({e})")); Mp4::new(device, None, s) }),
                None => Mp4::new(device, None, s),
            };
            let mut w = open(&s);
            // no AAC encoder (Windows N): better a silent film than none
            if w.is_err() && !s.sound.is_empty() {
                let sound = std::mem::take(&mut s.sound);
                let quiet = open(&s);
                if quiet.is_ok() { silent = true; w = quiet; } else { s.sound = sound; }
            }
            Writer::Mp4(w?)
        } else {
            std::fs::create_dir_all(&s.path).map_err(|e| e.to_string())?;
            Writer::Png(Png::new(device, &s)?)
        };
        let mut rt = RenderTarget::default();
        rt.ensure(device, s.w, s.h);
        if rt.rtv.is_none() || rt.srv.is_none() { return Err("not enough graphics memory for this size".into()); }
        Ok(Job { settings: s, writer, rt, frame: 0, total, silent, started: Instant::now() })
    }

    /// Composition time of the next frame to render, or None when all frames were submitted.
    pub fn next_time(&self) -> Option<f64> {
        (self.frame < self.total).then(|| self.settings.t0 + self.frame as f64 / self.settings.fps)
    }

    pub fn submit(&mut self, ctx: &ID3D11DeviceContext) -> Result<(), String> {
        let i = self.frame;
        let r = match &mut self.writer {
            Writer::Mp4(m) => m.write(ctx, &self.rt, i, self.settings.fps).and_then(|_| m.write_sound(&self.settings, i + 1).map_err(hr)),
            Writer::Png(p) => p.write(ctx, &self.rt, i),
        };
        self.frame += 1;
        r
    }

    /// Flush and close the output (call once `next_time` returned None).
    pub fn finish(&mut self, ctx: &ID3D11DeviceContext) -> Result<(), String> {
        match &mut self.writer {
            Writer::Mp4(m) => m.finish(ctx, self.settings.fps),
            Writer::Png(p) => p.finish(ctx),
        }
    }

    pub fn progress(&self) -> f32 { self.frame as f32 / self.total.max(1) as f32 }
    pub fn eta_secs(&self) -> f64 {
        let p = self.progress() as f64;
        if p < 0.02 { return f64::NAN; }
        self.started.elapsed().as_secs_f64() * (1.0 - p) / p
    }
    pub fn fps(&self) -> f64 { self.frame as f64 / self.started.elapsed().as_secs_f64().max(0.001) }
}

// ---------------------------------------------------------------------------------------- MP4

/// RGB → NV12 (BT.709, limited range) on the GPU.
const NV12_HLSL: &str = r#"
Texture2D src : register(t0); SamplerState smp : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs_nv12(uint id : SV_VertexID) { VO o; float2 p = float2((id << 1) & 2, id & 2); o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o; }
float ps_y(VO i) : SV_Target { float3 c = saturate(src.SampleLevel(smp, i.uv, 0).rgb); return (16.0 + dot(c, float3(46.559, 156.629, 15.812))) / 255.0; }
float2 ps_uv(VO i) : SV_Target {
    float3 c = saturate(src.SampleLevel(smp, i.uv, 0).rgb);
    float u = 128.0 + dot(c, float3(-25.664, -86.336, 112.0));
    float v = 128.0 + dot(c, float3(112.0, -101.730, -10.270));
    return float2(u, v) / 255.0;
}
"#;

const RING: usize = 3;

struct Nv12 {
    device: ID3D11Device,
    vs: ID3D11VertexShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    smp: ID3D11SamplerState,
}

impl Nv12 {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let e = |r: windows::core::Error| r.message().to_string();
        unsafe {
            let sup = device.CheckFormatSupport(DXGI_FORMAT_NV12).map_err(e)?;
            if sup & D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32 == 0 { return Err("NV12 render targets not supported".into()); }
            let vsb = galaxy_gfx::compile(NV12_HLSL, "vs_nv12", "vs_5_0")?;
            let yb = galaxy_gfx::compile(NV12_HLSL, "ps_y", "ps_5_0")?;
            let uvb = galaxy_gfx::compile(NV12_HLSL, "ps_uv", "ps_5_0")?;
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
            Ok(Nv12 { device: device.clone(), vs: vs.unwrap(), ps_y: ps_y.unwrap(), ps_uv: ps_uv.unwrap(), smp: smp.unwrap() })
        }
    }

    /// The picture as a new NV12 texture. A new one for every frame: the encoder reads them later,
    /// and nothing says when it is done with one (reused textures put pictures in the wrong order).
    /// `Mp4::wait_for_encoder` limits how many exist at a time.
    fn convert(&self, ctx: &ID3D11DeviceContext, src: &ID3D11ShaderResourceView, w: u32, h: u32) -> windows::core::Result<ID3D11Texture2D> {
        let td = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default()
        };
        unsafe {
            let mut tex = None;
            self.device.CreateTexture2D(&td, None, Some(&mut tex))?;
            let tex: ID3D11Texture2D = tex.unwrap();
            ctx.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShaderResources(0, Some(&[Some(src.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.RSSetState(None);
            for (fmt, ps, vw, vh) in [(DXGI_FORMAT_R8_UNORM, &self.ps_y, w, h), (DXGI_FORMAT_R8G8_UNORM, &self.ps_uv, w / 2, h / 2)] {
                let rd = D3D11_RENDER_TARGET_VIEW_DESC { Format: fmt, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
                let mut rtv = None;
                self.device.CreateRenderTargetView(&tex, Some(&rd), Some(&mut rtv))?;
                ctx.OMSetRenderTargets(Some(&[rtv]), None);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: vw as f32, Height: vh as f32, MaxDepth: 1.0, ..Default::default() }]));
                ctx.PSSetShader(ps, None);
                ctx.Draw(3, 0);
            }
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
            Ok(tex)
        }
    }
}

struct Mp4 {
    writer: IMFSinkWriter,
    stream: u32,
    w: u32,
    h: u32,
    gpu: Option<Nv12>,
    /// Its stream, and the samples (from the start of the film) that are written.
    sound: Option<(u32, u64)>,
    staging: Vec<ID3D11Texture2D>,
    pending: std::collections::VecDeque<(usize, u64)>,
    /// Pictures (textures or memory) handed to the encoder and not released by it yet.
    given: Vec<IUnknown>,
    /// How many of them there may be.
    limit: usize,
}

/// COM reference count: 1 means that only we still hold it.
fn refs(o: &IUnknown) -> u32 {
    unsafe {
        let v = Interface::vtable(o);
        (v.AddRef)(o.as_raw());
        (v.Release)(o.as_raw())
    }
}

fn video_type(sub: &windows::core::GUID, w: u32, h: u32, fps: f64) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (((fps * 1000.0).round() as u64) << 32) | 1000)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        // say which colours these are, otherwise small videos are read as old TV (BT.601)
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        if *sub != MFVideoFormat_RGB32 { t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?; }
        Ok(t)
    }
}

fn frame_time(i: u64, fps: f64) -> i64 { (i as f64 * 1e7 / fps).round() as i64 }

fn hr(r: windows::core::Error) -> String { format!("{} (0x{:08X})", r.message(), r.code().0) }

impl Mp4 {
    fn new(device: &ID3D11Device, manager: Option<&IMFDXGIDeviceManager>, s: &Settings) -> Result<Self, String> {
        unsafe {
            let gpu = match manager { Some(_) => Some(Nv12::new(device)?), None => None };
            let mut a = None;
            MFCreateAttributes(&mut a, 3).map_err(hr)?;
            let a = a.unwrap();
            // AV1 only exists as a hardware encoder
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, (s.hardware || s.format == Format::Av1) as u32).map_err(hr)?;
            if let Some(m) = manager { a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m).map_err(hr)?; }
            let _ = std::fs::remove_file(&s.path);
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(s.path.as_os_str()), None, &a).map_err(hr)?;
            let sub = match s.format { Format::Hevc => MFVideoFormat_HEVC, Format::Av1 => MFVideoFormat_AV1, _ => MFVideoFormat_H264 };
            let out = video_type(&sub, s.w, s.h, s.fps).map_err(hr)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate_kbps * 1000).map_err(hr)?;
            if s.format == Format::H264 { let _ = out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32); }
            let stream = writer.AddStream(&out).map_err(hr)?;
            let inp = if gpu.is_some() { video_type(&MFVideoFormat_NV12, s.w, s.h, s.fps).map_err(hr)? } else {
                let t = video_type(&MFVideoFormat_RGB32, s.w, s.h, s.fps).map_err(hr)?;
                t.SetUINT32(&MF_MT_DEFAULT_STRIDE, s.w * 4).map_err(hr)?;
                t
            };
            // Windows' own encoder reorders pictures (B-frames), which moves the whole video one frame later
            let mut tune = None;
            MFCreateAttributes(&mut tune, 1).map_err(hr)?;
            if let Some(t) = &tune { t.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0).map_err(hr)?; }
            if gpu.is_some() || writer.SetInputMediaType(stream, &inp, tune.as_ref()).is_err() {
                writer.SetInputMediaType(stream, &inp, None).map_err(hr)?;
            }
            let sound = if s.sound.is_empty() { None } else { Some((add_sound(&writer).map_err(hr)?, 0)) };
            writer.BeginWriting().map_err(hr)?;
            let mut staging = Vec::new();
            if gpu.is_none() { staging = staging_ring(device, s.w, s.h)?; }
            Ok(Mp4 { writer, stream, w: s.w, h: s.h, gpu, sound, staging, pending: Default::default(), given: Vec::new(), limit: 16 })
        }
    }

    /// The sound up to the start of picture `i`.
    fn write_sound(&mut self, s: &Settings, i: u64) -> windows::core::Result<()> {
        let Some((stream, at)) = self.sound else { return Ok(()) };
        let to = (i as f64 / s.fps * RATE as f64).round() as u64;
        let n = to.saturating_sub(at) as usize;
        if n == 0 { return Ok(()); }
        let (mut mixed, mut pcm) = (vec![0f32; n * 2], vec![0i16; n * 2]);
        crate::sound::mix(&s.sound, s.t0 + at as f64 / RATE as f64, n, &mut mixed);
        crate::sound::to_i16(&mixed, &mut pcm);
        unsafe {
            let bytes = (n * 4) as u32;
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, dst, bytes as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let smp = MFCreateSample()?;
            smp.AddBuffer(&buf)?;
            let time = |n: u64| (n as f64 * 1e7 / RATE as f64).round() as i64;
            smp.SetSampleTime(time(at))?;
            smp.SetSampleDuration(time(to) - time(at))?;
            self.writer.WriteSample(stream, &smp)?;
        }
        self.sound = Some((stream, to));
        Ok(())
    }

    /// Rendering is faster than encoding, and the sink writer takes every picture it is given: a long
    /// 4K render would fill the memory. So wait until the encoder has let go of enough of them.
    fn wait_for_encoder(&mut self) {
        let since = Instant::now();
        loop {
            self.given.retain(|o| refs(o) > 1);
            if self.given.len() < self.limit { return; }
            // an encoder that looks further ahead gets more instead of blocking forever
            if since.elapsed().as_secs() >= 2 { self.limit += 16; return; }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn sample(&self, buf: &IMFMediaBuffer, i: u64, fps: f64) -> windows::core::Result<()> {
        unsafe {
            let smp = MFCreateSample()?;
            smp.AddBuffer(buf)?;
            let t0 = frame_time(i, fps);
            smp.SetSampleTime(t0)?;
            smp.SetSampleDuration(frame_time(i + 1, fps) - t0)?;
            self.writer.WriteSample(self.stream, &smp)
        }
    }

    fn write(&mut self, ctx: &ID3D11DeviceContext, rt: &RenderTarget, i: u64, fps: f64) -> Result<(), String> {
        self.wait_for_encoder();
        if let Some(g) = &self.gpu {
            let Some(srv) = &rt.srv else { return Err("nothing was rendered".into()) };
            unsafe {
                let tex = g.convert(ctx, srv, self.w, self.h).map_err(hr)?;
                let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &tex, 0, false).map_err(hr)?;
                if let Ok(b2) = buf.cast::<IMF2DBuffer>() { buf.SetCurrentLength(b2.GetContiguousLength().map_err(hr)?).map_err(hr)?; }
                self.given.push(tex.cast().map_err(hr)?);
                return self.sample(&buf, i, fps).map_err(hr);
            }
        }
        let slot = i as usize % RING;
        if let Some(src) = &rt.tex { unsafe { ctx.CopyResource(&self.staging[slot], src) }; }
        self.pending.push_back((slot, i));
        // read back the oldest frame once the ring is full (the GPU had time to finish it)
        if self.pending.len() >= RING { self.drain_one(ctx, fps)?; }
        Ok(())
    }

    fn drain_one(&mut self, ctx: &ID3D11DeviceContext, fps: f64) -> Result<(), String> {
        let Some((slot, i)) = self.pending.pop_front() else { return Ok(()) };
        let (w, h) = (self.w, self.h);
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            let buf = MFCreateMemoryBuffer(w * h * 4).map_err(hr)?;
            ctx.Map(&self.staging[slot], 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(hr)?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None).map_err(hr)?;
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), dst.add(y * w as usize * 4), w as usize * 4);
            }
            let _ = buf.Unlock();
            ctx.Unmap(&self.staging[slot], 0);
            buf.SetCurrentLength(w * h * 4).map_err(hr)?;
            self.given.push(buf.cast().map_err(hr)?);
            self.sample(&buf, i, fps).map_err(hr)
        }
    }

    fn finish(&mut self, ctx: &ID3D11DeviceContext, fps: f64) -> Result<(), String> {
        while !self.pending.is_empty() { self.drain_one(ctx, fps)?; }
        unsafe { self.writer.Finalize().map_err(hr) }
    }
}

/// AAC, stereo, 192 kbit/s.
fn add_sound(writer: &IMFSinkWriter) -> windows::core::Result<u32> {
    unsafe {
        let kind = |sub: &windows::core::GUID, rate: u32| -> windows::core::Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate)?;
            Ok(t)
        };
        let stream = writer.AddStream(&kind(&MFAudioFormat_AAC, 24_000)?)?;
        let pcm = kind(&MFAudioFormat_PCM, RATE * 4)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        writer.SetInputMediaType(stream, &pcm, None)?;
        Ok(stream)
    }
}

fn staging_ring(device: &ID3D11Device, w: u32, h: u32) -> Result<Vec<ID3D11Texture2D>, String> {
    let sd = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
    };
    let mut v = Vec::new();
    for _ in 0..RING {
        let mut t = None;
        unsafe { device.CreateTexture2D(&sd, None, Some(&mut t)).map_err(hr)?; }
        v.push(t.unwrap());
    }
    Ok(v)
}

// ---------------------------------------------------------------------------------------- PNG

/// One picture for the PNG worker: file, width, height, BGRA pixels.
type Picture = (PathBuf, u32, u32, Vec<u8>);

struct Png {
    staging: Vec<ID3D11Texture2D>,
    pending: std::collections::VecDeque<(usize, u64)>,
    tx: Option<SyncSender<Picture>>,
    worker: Option<std::thread::JoinHandle<()>>,
    error: Arc<Mutex<Option<String>>>,
    w: u32,
    h: u32,
    alpha: bool,
    folder: PathBuf,
    prefix: String,
}

impl Png {
    fn new(device: &ID3D11Device, s: &Settings) -> Result<Self, String> {
        let (tx, rx) = sync_channel::<Picture>(3);
        let error = Arc::new(Mutex::new(None));
        let err2 = error.clone();
        let worker = std::thread::Builder::new().name("png".into()).spawn(move || png_worker(rx, err2)).map_err(|e| e.to_string())?;
        Ok(Png {
            staging: staging_ring(device, s.w, s.h)?, pending: Default::default(), tx: Some(tx), worker: Some(worker), error,
            w: s.w, h: s.h, alpha: s.format == Format::PngAlpha, folder: s.path.clone(), prefix: s.prefix.clone(),
        })
    }

    fn write(&mut self, ctx: &ID3D11DeviceContext, rt: &RenderTarget, i: u64) -> Result<(), String> {
        if let Some(e) = self.error.lock().ok().and_then(|g| g.clone()) { return Err(e); }
        let slot = i as usize % RING;
        if let Some(src) = &rt.tex { unsafe { ctx.CopyResource(&self.staging[slot], src) }; }
        self.pending.push_back((slot, i));
        if self.pending.len() >= RING { self.drain_one(ctx)?; }
        Ok(())
    }

    fn drain_one(&mut self, ctx: &ID3D11DeviceContext) -> Result<(), String> {
        let Some((slot, i)) = self.pending.pop_front() else { return Ok(()) };
        let (w, h) = (self.w as usize, self.h as usize);
        let mut px = vec![0u8; w * h * 4];
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.staging[slot], 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(hr)?;
            for y in 0..h {
                std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), px.as_mut_ptr().add(y * w * 4), w * 4);
            }
            ctx.Unmap(&self.staging[slot], 0);
        }
        // PNG stores straight alpha; the compositor works premultiplied
        for p in px.chunks_exact_mut(4) {
            if !self.alpha { p[3] = 255; continue; }
            let a = p[3] as u32;
            if a > 0 && a < 255 { for c in &mut p[..3] { *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8; } }
        }
        let path = self.folder.join(format!("{}_{:05}.png", self.prefix, i));
        self.tx.as_ref().ok_or("encoder stopped")?.send((path, self.w, self.h, px)).map_err(|_| "PNG encoder stopped".to_string())
    }

    fn finish(&mut self, ctx: &ID3D11DeviceContext) -> Result<(), String> {
        while !self.pending.is_empty() { self.drain_one(ctx)?; }
        self.tx = None; // closes the channel: the worker finishes the queue and exits
        if let Some(w) = self.worker.take() { let _ = w.join(); }
        match self.error.lock().ok().and_then(|g| g.clone()) { Some(e) => Err(e), None => Ok(()) }
    }
}

impl Drop for Png {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(w) = self.worker.take() { let _ = w.join(); }
    }
}

fn png_worker(rx: Receiver<Picture>, error: Arc<Mutex<Option<String>>>) {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    crate::power::background_thread();
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let Ok(f): windows::core::Result<IWICImagingFactory> = (unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }) else {
        if let Ok(mut g) = error.lock() { *g = Some("WIC is unavailable".into()); }
        return;
    };
    for (path, w, h, px) in rx {
        let r: windows::core::Result<()> = unsafe {
            (|| {
                let stream = f.CreateStream()?;
                stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
                let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
                enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
                let mut frame = None;
                let mut bag = None;
                enc.CreateNewFrame(&mut frame, &mut bag)?;
                let frame = frame.unwrap();
                frame.Initialize(bag.as_ref())?;
                frame.SetSize(w, h)?;
                let mut fmt = GUID_WICPixelFormat32bppBGRA;
                frame.SetPixelFormat(&mut fmt)?;
                frame.WritePixels(h, w * 4, &px)?;
                frame.Commit()?;
                enc.Commit()
            })()
        };
        if let Err(e) = r {
            let _ = std::fs::remove_file(&path); // half a picture
            if let Ok(mut g) = error.lock() { *g = Some(format!("Couldn't write {}: {}", path.display(), e.message())); }
            break;
        }
    }
}
