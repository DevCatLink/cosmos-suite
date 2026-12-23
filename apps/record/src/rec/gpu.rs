//! The GPU half of a recording: one shader pass turns the captured BGRA frame into the encoder's
//! NV12, cropping/scaling the region, letterboxing a resized window, and drawing the webcam bubble
//! and tap ripples on the way (no intermediate full-size texture, no CPU copy). Adapted from
//! Cosmos Video's export path (BT.709 limited-range RGB → NV12 render targets that are reused once the encoder is done with them).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::core::Interface;

use crate::imaging::Bgra;

/// NV12 surfaces for the hardware encoder: this many at first, more while it still holds all of them.
const RING: usize = 8;
const RING_MAX: usize = 24;
/// How long to wait for the encoder when it holds all of them.
const RING_WAIT: Duration = Duration::from_millis(250);
/// Camera bubble preview texture (shared with the UI device), square.
pub const PREVIEW: u32 = 256;
pub const MAX_RIPPLES: usize = 8;

const HLSL: &str = r#"
cbuffer C : register(b0) { float4 src; float4 dst; float4 cam; float4 cam2; float4 osz; float4 rip[8]; };
Texture2D cap : register(t0);
Texture2D<float> camY : register(t1);
Texture2D<float2> camUV : register(t2);
SamplerState lin : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs(uint id : SV_VertexID) { VO o; float2 p = float2((id << 1) & 2, id & 2); o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o; }

// webcam (NV12, BT.601 limited): q = position in the square bubble, 0..1
float3 camera(float2 q) {
    float2 c = float2(0.5 + (q.x - 0.5) * cam2.x, q.y);
    if (cam2.y > 0.5) c.x = 1.0 - c.x;
    float y = (camY.SampleLevel(lin, c, 0) - 0.0625) * 1.164;
    float2 uv = camUV.SampleLevel(lin, c, 0) - 0.5;
    return saturate(float3(y + 1.596 * uv.y, y - 0.392 * uv.x - 0.813 * uv.y, y + 2.017 * uv.x));
}

float3 compose(float2 uv) {
    float3 c = float3(0, 0, 0);
    float2 q = (uv - dst.xy) / (dst.zw - dst.xy);
    if (all(q >= 0) && all(q <= 1)) c = cap.SampleLevel(lin, lerp(src.xy, src.zw, q), 0).rgb;
    float2 px = uv * osz.xy;
    if (cam.w > 0.5) {
        float r = length(px - cam.xy);
        if (r < cam.z + 2) {
            float a = saturate(cam.z - r + 0.5);
            c = lerp(c, camera((px - cam.xy) / (2 * cam.z) + 0.5), a);
            c = lerp(c, float3(1, 1, 1), saturate(1.25 - abs(r - cam.z + 1.0)) * 0.9);
        }
    }
    [unroll] for (int i = 0; i < 8; i++) {
        float4 rp = rip[i];
        if (rp.w > 0) {
            float d = length(px - rp.xy);
            float rad = osz.y * (0.014 + 0.028 * rp.z);
            float fade = 1 - rp.z;
            float fill = saturate(rad - d) * 0.22 * fade;
            float ring = saturate(1 - abs(d - rad) / (osz.y * 0.0035)) * 0.9 * fade;
            float3 col = rp.w > 1.5 ? float3(0.243, 0.569, 1.0) : float3(1, 1, 1);
            c = lerp(c, col, saturate(fill + ring));
        }
    }
    return c;
}

float ps_y(VO i) : SV_Target { float3 c = saturate(compose(i.uv)); return (16.0 + dot(c, float3(46.559, 156.629, 15.812))) / 255.0; }
float2 ps_uv(VO i) : SV_Target {
    float2 h = 0.5 * osz.zw; // half an output pixel: the four luma pixels of this chroma sample
    float3 c = 0.25 * (compose(i.uv + float2(-h.x, -h.y)) + compose(i.uv + float2(h.x, -h.y)) + compose(i.uv + float2(-h.x, h.y)) + compose(i.uv + h));
    c = saturate(c);
    return float2(128.0 + dot(c, float3(-25.664, -86.336, 112.0)), 128.0 + dot(c, float3(112.0, -101.730, -10.270))) / 255.0;
}
float4 ps_rgb(VO i) : SV_Target { return float4(saturate(compose(i.uv)), 1); }
float4 ps_cam(VO i) : SV_Target {
    float r = length(i.uv - 0.5) * 2;
    float a = saturate((1 - r) * 96);
    return float4(camera(i.uv) * a, a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Params {
    /// Source rectangle in capture-texture uv (x0, y0, x1, y1).
    pub src: [f32; 4],
    /// Where the source lands in the output, output uv (letterbox).
    pub dst: [f32; 4],
    /// Webcam bubble: centre x, y and radius in output pixels, on (1/0).
    pub cam: [f32; 4],
    /// Webcam: horizontal crop factor (h / w of the camera), mirror (1/0).
    pub cam2: [f32; 4],
    pub out: [f32; 4],
    /// Ripples: x, y (output px), age 0..1, kind (0 none, 1 mouse, 2 touch).
    pub rip: [[f32; 4]; MAX_RIPPLES],
}

struct Slot {
    tex: ID3D11Texture2D,
    rtv_y: ID3D11RenderTargetView,
    rtv_uv: ID3D11RenderTargetView,
    /// References when nobody else uses the texture.
    own_refs: u32,
    /// Number of the picture last drawn into it.
    drawn: u64,
}

impl Slot {
    fn new(dev: &ID3D11Device, w: u32, h: u32) -> windows::core::Result<Slot> {
        let tex = tex2d(dev, w, h, DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, 0)?;
        let rtv_y = rtv(dev, &tex, DXGI_FORMAT_R8_UNORM)?;
        let rtv_uv = rtv(dev, &tex, DXGI_FORMAT_R8G8_UNORM)?;
        let own_refs = refs(&tex);
        Ok(Slot { tex, rtv_y, rtv_uv, own_refs, drawn: 0 })
    }
    /// The encoder keeps a reference (through the sample) until it has read the picture.
    fn free(&self) -> bool { refs(&self.tex) <= self.own_refs }
}

fn refs(tex: &ID3D11Texture2D) -> u32 {
    let raw = tex.as_raw();
    unsafe {
        let Some(u) = windows::core::IUnknown::from_raw_borrowed(&raw) else { return 0 };
        (Interface::vtable(u).AddRef)(raw);
        (Interface::vtable(u).Release)(raw)
    }
}

/// The surface drawn longest ago, from (free, number of its picture).
fn oldest(slots: &[(bool, u64)], only_free: bool) -> Option<usize> {
    (0..slots.len()).filter(|&i| slots[i].0 || !only_free).min_by_key(|&i| slots[i].1)
}

/// GetData without flushing; true only when the result is ready (S_OK, not S_FALSE, which the
/// generated wrapper would report as success).
unsafe fn get_data(ctx: &ID3D11DeviceContext, q: &ID3D11Query, p: *mut std::ffi::c_void, n: u32) -> bool {
    let hr = unsafe { (Interface::vtable(ctx).GetData)(Interface::as_raw(ctx), q.as_raw(), p, n, D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32) };
    hr == windows::Win32::Foundation::S_OK
}

/// D3D11 timestamp queries in a small ring, read back without stalling.
struct GpuTimer { q: Vec<(ID3D11Query, ID3D11Query, ID3D11Query)>, busy: VecDeque<usize>, next: usize }

impl GpuTimer {
    fn new(dev: &ID3D11Device) -> Option<Self> {
        let mk = |kind| unsafe {
            let mut q = None;
            dev.CreateQuery(&D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 }, Some(&mut q)).ok()?;
            q
        };
        let mut q = Vec::new();
        for _ in 0..4 { q.push((mk(D3D11_QUERY_TIMESTAMP_DISJOINT)?, mk(D3D11_QUERY_TIMESTAMP)?, mk(D3D11_QUERY_TIMESTAMP)?)); }
        Some(GpuTimer { q, busy: VecDeque::new(), next: 0 })
    }
    fn begin(&mut self, ctx: &ID3D11DeviceContext) -> Option<usize> {
        if self.busy.len() >= self.q.len() { return None; }
        let i = self.next;
        self.next = (self.next + 1) % self.q.len();
        unsafe { ctx.Begin(&self.q[i].0); ctx.End(&self.q[i].1); }
        Some(i)
    }
    fn end(&mut self, ctx: &ID3D11DeviceContext, i: usize) {
        unsafe { ctx.End(&self.q[i].2); ctx.End(&self.q[i].0); }
        self.busy.push_back(i);
    }
    /// Finished measurements (ms), oldest first.
    fn poll(&mut self, ctx: &ID3D11DeviceContext, out: &mut Vec<f32>) {
        while let Some(&i) = self.busy.front() {
            let (dj, a, b) = &self.q[i];
            let mut d = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
            let (mut t0, mut t1) = (0u64, 0u64);
            unsafe {
                if !get_data(ctx, dj, &mut d as *mut _ as _, std::mem::size_of_val(&d) as u32) { return; }
                let _ = get_data(ctx, a, &mut t0 as *mut _ as _, 8);
                let _ = get_data(ctx, b, &mut t1 as *mut _ as _, 8);
            }
            self.busy.pop_front();
            if !d.Disjoint.as_bool() && d.Frequency > 0 && t1 >= t0 { out.push(((t1 - t0) as f64 * 1000.0 / d.Frequency as f64) as f32); }
        }
    }
}

pub struct Compositor {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    ps_rgb: ID3D11PixelShader,
    ps_cam: ID3D11PixelShader,
    smp: ID3D11SamplerState,
    cb: ID3D11Buffer,
    ring: Vec<Slot>,
    drawn: u64,
    /// The encoder never gave a surface back in time: don't wait for it again.
    keeps: bool,
    pub out_w: u32,
    pub out_h: u32,
    pub params: Params,
    /// SRVs of the capture pool's textures (the pool reuses 2–3 textures).
    srv_cache: HashMap<usize, ID3D11ShaderResourceView>,
    /// Copy target for capture textures that cannot be sampled directly.
    copy: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, u32, u32)>,
    cam: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11ShaderResourceView, u32, u32)>,
    preview: Option<(ID3D11Texture2D, ID3D11RenderTargetView, isize)>,
    /// BGRA output + staging (CPU-encoder fallback).
    rgb: Option<(ID3D11Texture2D, ID3D11RenderTargetView, ID3D11Texture2D)>,
    timer: Option<GpuTimer>,
    pub gpu_ms: Vec<f32>,
}

pub fn rtv(dev: &ID3D11Device, tex: &ID3D11Texture2D, fmt: DXGI_FORMAT) -> windows::core::Result<ID3D11RenderTargetView> {
    let rd = D3D11_RENDER_TARGET_VIEW_DESC { Format: fmt, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
    let mut v = None;
    unsafe { dev.CreateRenderTargetView(tex, Some(&rd), Some(&mut v))?; }
    Ok(v.unwrap())
}

#[allow(clippy::too_many_arguments)]
pub fn tex2d(dev: &ID3D11Device, w: u32, h: u32, fmt: DXGI_FORMAT, usage: D3D11_USAGE, bind: u32, cpu: u32, misc: u32) -> windows::core::Result<ID3D11Texture2D> {
    let td = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: fmt, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: misc,
    };
    let mut t = None;
    unsafe { dev.CreateTexture2D(&td, None, Some(&mut t))?; }
    Ok(t.unwrap())
}

pub fn srv(dev: &ID3D11Device, tex: &ID3D11Texture2D) -> windows::core::Result<ID3D11ShaderResourceView> {
    let mut v = None;
    unsafe { dev.CreateShaderResourceView(tex, None, Some(&mut v))?; }
    Ok(v.unwrap())
}

impl Compositor {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext, out_w: u32, out_h: u32, nv12: bool) -> Result<Self, String> {
        let e = |r: windows::core::Error| format!("GPU: {} (0x{:08X})", r.message(), r.code().0);
        unsafe {
            let compile = |entry: &str, target: &str| crate::gfx::compile(HLSL, entry, target);
            let vsb = compile("vs", "vs_5_0")?;
            let (mut vs, mut ps_y, mut ps_uv, mut ps_rgb, mut ps_cam) = (None, None, None, None, None);
            device.CreateVertexShader(&vsb, None, Some(&mut vs)).map_err(e)?;
            for (entry, slot) in [("ps_y", &mut ps_y), ("ps_uv", &mut ps_uv), ("ps_rgb", &mut ps_rgb), ("ps_cam", &mut ps_cam)] {
                let b = compile(entry, "ps_5_0")?;
                device.CreatePixelShader(&b, None, Some(slot)).map_err(e)?;
            }
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default()
            };
            let mut smp = None;
            device.CreateSamplerState(&sd, Some(&mut smp)).map_err(e)?;
            let bd = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Params>() as u32, Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default()
            };
            let mut cb = None;
            device.CreateBuffer(&bd, None, Some(&mut cb)).map_err(e)?;
            let mut ring = Vec::new();
            if nv12 {
                let sup = device.CheckFormatSupport(DXGI_FORMAT_NV12).map_err(e)?;
                if sup & D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32 == 0 { return Err("NV12 render targets are not supported".into()); }
                for _ in 0..RING { ring.push(Slot::new(device, out_w, out_h).map_err(e)?); }
            }
            let params = Params {
                out: [out_w as f32, out_h as f32, 1.0 / out_w as f32, 1.0 / out_h as f32],
                src: [0.0, 0.0, 1.0, 1.0], dst: [0.0, 0.0, 1.0, 1.0], ..Default::default()
            };
            Ok(Compositor {
                device: device.clone(), ctx: ctx.clone(), vs: vs.unwrap(), ps_y: ps_y.unwrap(), ps_uv: ps_uv.unwrap(),
                ps_rgb: ps_rgb.unwrap(), ps_cam: ps_cam.unwrap(), smp: smp.unwrap(), cb: cb.unwrap(), ring, drawn: 0, keeps: false, out_w, out_h, params,
                srv_cache: HashMap::new(), copy: None, cam: None, preview: None, rgb: None, timer: GpuTimer::new(device), gpu_ms: Vec::new(),
            })
        }
    }

    pub fn slot_texture(&self, slot: usize) -> &ID3D11Texture2D { &self.ring[slot].tex }

    /// Forget cached views (the capture pool was recreated).
    pub fn reset_sources(&mut self) { self.srv_cache.clear(); }

    /// A shader view of a capture texture: directly when the pool allows it, else via a copy.
    pub fn source_view(&mut self, tex: &ID3D11Texture2D) -> Option<ID3D11ShaderResourceView> {
        let key = tex.as_raw() as usize;
        if let Some(v) = self.srv_cache.get(&key) { return Some(v.clone()); }
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut d); }
        if d.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0 {
            let v = srv(&self.device, tex).ok()?;
            if self.srv_cache.len() > 8 { self.srv_cache.clear(); }
            self.srv_cache.insert(key, v.clone());
            return Some(v);
        }
        if self.copy.as_ref().is_none_or(|c| (c.2, c.3) != (d.Width, d.Height)) {
            let t = tex2d(&self.device, d.Width, d.Height, d.Format, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, 0).ok()?;
            let v = srv(&self.device, &t).ok()?;
            self.copy = Some((t, v, d.Width, d.Height));
        }
        let c = self.copy.as_ref()?;
        unsafe { self.ctx.CopyResource(&c.0, tex); }
        Some(c.1.clone())
    }

    /// Upload a webcam frame (NV12, rows packed: Y then interleaved UV).
    pub fn set_camera(&mut self, w: u32, h: u32, data: &[u8]) {
        if w < 2 || h < 2 || data.len() < (w * h * 3 / 2) as usize { return; }
        if self.cam.as_ref().is_none_or(|c| (c.4, c.5) != (w, h)) {
            let mk = |fmt, cw, ch| -> Option<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
                let t = tex2d(&self.device, cw, ch, fmt, D3D11_USAGE_DYNAMIC, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_CPU_ACCESS_WRITE.0 as u32, 0).ok()?;
                let v = srv(&self.device, &t).ok()?;
                Some((t, v))
            };
            let (Some(y), Some(uv)) = (mk(DXGI_FORMAT_R8_UNORM, w, h), mk(DXGI_FORMAT_R8G8_UNORM, w / 2, h / 2)) else { return };
            self.cam = Some((y.0, y.1, uv.0, uv.1, w, h));
        }
        let c = self.cam.as_ref().unwrap();
        let upload = |tex: &ID3D11Texture2D, rows: u32, row_bytes: usize, src: &[u8]| unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                for r in 0..rows as usize {
                    std::ptr::copy_nonoverlapping(src.as_ptr().add(r * row_bytes), (m.pData as *mut u8).add(r * m.RowPitch as usize), row_bytes);
                }
                self.ctx.Unmap(tex, 0);
            }
        };
        let ysz = (w * h) as usize;
        upload(&c.0, h, w as usize, &data[..ysz]);
        upload(&c.2, h / 2, w as usize, &data[ysz..ysz + ysz / 2]);
        self.params.cam2[0] = h as f32 / w as f32;
    }

    pub fn has_camera(&self) -> bool { self.cam.is_some() }

    fn bind(&self, src: Option<&ID3D11ShaderResourceView>) {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(&self.params as *const Params as *const u8, m.pData as *mut u8, std::mem::size_of::<Params>());
                self.ctx.Unmap(&self.cb, 0);
            }
            let ctx = &self.ctx;
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            let (cy, cuv) = match &self.cam { Some(c) => (Some(c.1.clone()), Some(c.3.clone())), None => (None, None) };
            ctx.PSSetShaderResources(0, Some(&[src.cloned(), cy, cuv]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.RSSetState(None);
        }
    }

    fn pass(&self, rtv: &ID3D11RenderTargetView, ps: &ID3D11PixelShader, w: u32, h: u32) {
        unsafe {
            self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            self.ctx.PSSetShader(ps, None);
            self.ctx.Draw(3, 0);
        }
    }

    fn unbind(&self) {
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None]));
        }
    }

    /// How many NV12 surfaces there are.
    pub fn slots(&self) -> usize { self.ring.len() }

    fn next_slot(&mut self) -> usize {
        let since = Instant::now();
        loop {
            let now: Vec<(bool, u64)> = self.ring.iter().map(|s| (s.free(), s.drawn)).collect();
            if let Some(i) = oldest(&now, true) { return i; }
            if now.len() < RING_MAX && let Ok(s) = Slot::new(&self.device, self.out_w, self.out_h) {
                self.ring.push(s);
                return now.len();
            }
            if self.keeps || since.elapsed() > RING_WAIT {
                self.keeps = true;
                return oldest(&now, false).unwrap_or(0);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Compose a frame into an NV12 surface the hardware encoder doesn't need any more. Returns
    /// its number for `slot_texture`.
    pub fn convert(&mut self, src: &ID3D11ShaderResourceView) -> usize {
        let slot = self.next_slot();
        self.drawn += 1;
        self.ring[slot].drawn = self.drawn;
        let t = self.timer.as_mut().and_then(|t| t.begin(&self.ctx));
        self.bind(Some(src));
        let s = &self.ring[slot];
        self.pass(&s.rtv_y, &self.ps_y, self.out_w, self.out_h);
        self.pass(&s.rtv_uv, &self.ps_uv, self.out_w / 2, self.out_h / 2);
        self.unbind();
        if let (Some(timer), Some(i)) = (self.timer.as_mut(), t) { timer.end(&self.ctx, i); }
        if let Some(timer) = self.timer.as_mut() { timer.poll(&self.ctx, &mut self.gpu_ms); }
        slot
    }

    /// Compose a frame into BGRA and read it back (the CPU-encoder fallback; stalls, rarely used).
    pub fn convert_rgb(&mut self, src: &ID3D11ShaderResourceView, out: &mut Vec<u8>) -> bool {
        let (w, h) = (self.out_w, self.out_h);
        if self.rgb.is_none() {
            let rt = tex2d(&self.device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, 0);
            let st = tex2d(&self.device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            let (Ok(rt), Ok(st)) = (rt, st) else { return false };
            let Ok(v) = rtv(&self.device, &rt, DXGI_FORMAT_B8G8R8A8_UNORM) else { return false };
            self.rgb = Some((rt, v, st));
        }
        self.bind(Some(src));
        let (rt, v, st) = self.rgb.as_ref().unwrap();
        self.pass(v, &self.ps_rgb, w, h);
        self.unbind();
        unsafe {
            self.ctx.CopyResource(st, rt);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m)).is_err() { return false; }
            out.resize((w * h * 4) as usize, 0);
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), out.as_mut_ptr().add(y * w as usize * 4), w as usize * 4);
            }
            self.ctx.Unmap(st, 0);
        }
        true
    }

    /// A small picture of the composed frame for the "saved" card.
    pub fn thumbnail(&mut self, src: &ID3D11ShaderResourceView, max_w: u32) -> Option<Bgra> {
        let w = max_w.min(self.out_w).max(2);
        let h = ((w as f32 * self.out_h as f32 / self.out_w as f32).round() as u32).max(2);
        let rt = tex2d(&self.device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, 0).ok()?;
        let st = tex2d(&self.device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0).ok()?;
        let v = rtv(&self.device, &rt, DXGI_FORMAT_B8G8R8A8_UNORM).ok()?;
        // pixel positions of the webcam/ripples are in output pixels: draw at output scale
        let saved = self.params;
        let k = w as f32 / self.out_w as f32;
        self.params.out = [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32];
        self.params.cam[0] *= k; self.params.cam[1] *= k; self.params.cam[2] *= k;
        for r in self.params.rip.iter_mut() { r[0] *= k; r[1] *= k; }
        self.bind(Some(src));
        self.pass(&v, &self.ps_rgb, w, h);
        self.unbind();
        self.params = saved;
        unsafe {
            self.ctx.CopyResource(&st, &rt);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            let mut px = vec![0u8; (w * h * 4) as usize];
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), px.as_mut_ptr().add(y * w as usize * 4), w as usize * 4);
            }
            self.ctx.Unmap(&st, 0);
            for p in px.chunks_exact_mut(4) { p[3] = 255; }
            Some(Bgra { w, h, px })
        }
    }

    /// Draw the webcam disc into the shared preview texture (the on-screen bubble shows it).
    /// Returns the shared handle the UI device opens (once).
    pub fn render_preview(&mut self) -> Option<isize> {
        self.cam.as_ref()?;
        if self.preview.is_none() {
            let t = tex2d(&self.device, PREVIEW, PREVIEW, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT,
                (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, 0, D3D11_RESOURCE_MISC_SHARED.0 as u32).ok()?;
            let v = rtv(&self.device, &t, DXGI_FORMAT_B8G8R8A8_UNORM).ok()?;
            let h = unsafe { t.cast::<IDXGIResource>().ok()?.GetSharedHandle().ok()? };
            self.preview = Some((t, v, h.0 as isize));
        }
        self.bind(None);
        let p = self.preview.as_ref().unwrap();
        self.pass(&p.1, &self.ps_cam, PREVIEW, PREVIEW);
        self.unbind();
        // the UI device reads it: make sure the commands reached the GPU
        unsafe { self.ctx.Flush(); }
        Some(p.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_in_use_are_left_alone() {
        // the free one that was drawn longest ago
        assert_eq!(oldest(&[(true, 3), (false, 1), (true, 2)], true), Some(2));
        // the encoder holds all of them
        assert_eq!(oldest(&[(false, 3), (false, 1)], true), None);
        assert_eq!(oldest(&[(false, 3), (false, 1)], false), Some(1));
    }
}
