//! egui renderer on Direct3D 11 (shared by the Cosmos Studio apps, trimmed).
//! All meshes of a frame go into one dynamic vertex/index buffer. App icons are shared shader
//! resource views (`TextureId::User`) looked up in the icon cache, so every window can draw them
//! without copies.

use std::collections::HashMap;
use std::mem::{offset_of, size_of};

use egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use egui::{TextureFilter, TextureId, TexturesDelta};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::compile;

const SHADER: &str = r#"
cbuffer CB : register(b0) { float2 screen; float2 pad; };
struct VSIn { float2 pos : POSITION; float2 uv : TEXCOORD; float4 col : COLOR; };
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD; float4 col : COLOR; };
VSOut vs(VSIn i) {
    VSOut o;
    o.pos = float4(i.pos.x / screen.x * 2 - 1, 1 - i.pos.y / screen.y * 2, 0, 1);
    o.uv = i.uv; o.col = i.col; return o;
}
Texture2D t0 : register(t0);
SamplerState s0 : register(s0);
float4 ps(VSOut i) : SV_Target { return i.col * t0.Sample(s0, i.uv); }
"#;

/// Full-screen passes for blurring what is behind a popup card (see `BlurMark`).
/// p = (step x, step y, sigma in texels, mix).
const BLUR_SHADER: &str = r#"
cbuffer CB : register(b0) { float4 p; };
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD; };
VSOut vs(uint id : SV_VertexID) {
    VSOut o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}
Texture2D t0 : register(t0);
Texture2D t1 : register(t1);
SamplerState s0 : register(s0);
// 4x smaller: four bilinear taps cover the 4x4 source texels
float4 ps_down(VSOut i) : SV_Target {
    return (t0.Sample(s0, i.uv + p.xy * float2(-1, -1)) + t0.Sample(s0, i.uv + p.xy * float2(1, -1))
          + t0.Sample(s0, i.uv + p.xy * float2(-1, 1)) + t0.Sample(s0, i.uv + p.xy * float2(1, 1))) * 0.25;
}
float4 ps_gauss(VSOut i) : SV_Target {
    float4 sum = 0; float ws = 0;
    [unroll] for (int k = -16; k <= 16; k++) {
        float w = exp(-(k * k) / (2 * p.z * p.z));
        sum += t0.Sample(s0, i.uv + p.xy * k) * w; ws += w;
    }
    return sum / ws;
}
float4 ps_mix(VSOut i) : SV_Target { return lerp(t0.Sample(s0, i.uv), t1.Sample(s0, i.uv), p.w); }
"#;

/// Marks (as egui paint callbacks) around the content that a popup card blurs: everything painted
/// between `Begin` and `End` is drawn into a texture, blurred, and put back at `End`.
/// `amount` 0 (sharp) .. 1 (fully blurred); `sigma` in points. Without an `End` nothing changes.
pub enum BlurMark { Begin, End { amount: f32, sigma: f32 } }

impl BlurMark {
    /// The mark as a shape; `rect` = the area to put back (the panel's card).
    pub fn shape(self, rect: egui::Rect) -> egui::Shape {
        egui::Shape::Callback(egui::PaintCallback { rect, callback: std::sync::Arc::new(self) })
    }
}

struct Target { rtv: ID3D11RenderTargetView, srv: ID3D11ShaderResourceView }

/// Textures for one window size (`full` = the content, `a`/`b` = a quarter of it each way).
struct BlurTargets { size: (u32, u32), full: Target, a: Target, b: Target }
struct BlurShaders { vs: ID3D11VertexShader, down: ID3D11PixelShader, gauss: ID3D11PixelShader, mix: ID3D11PixelShader }

fn target(device: &ID3D11Device, w: u32, h: u32) -> Option<Target> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        ..Default::default()
    };
    unsafe {
        let (mut t, mut rtv, mut srv) = (None, None, None);
        device.CreateTexture2D(&desc, None, Some(&mut t)).ok()?;
        let t = t?;
        device.CreateRenderTargetView(&t, None, Some(&mut rtv)).ok()?;
        device.CreateShaderResourceView(&t, None, Some(&mut srv)).ok()?;
        Some(Target { rtv: rtv?, srv: srv? })
    }
}

fn blur_shaders(device: &ID3D11Device) -> Result<BlurShaders, String> {
    let ps = |entry: &str| -> Result<ID3D11PixelShader, String> {
        let mut p = None;
        unsafe { device.CreatePixelShader(&compile(BLUR_SHADER, entry, "ps_4_0")?, None, Some(&mut p)) }.map_err(|e| e.to_string())?;
        p.ok_or("pixel shader".into())
    };
    let mut vs = None;
    unsafe { device.CreateVertexShader(&compile(BLUR_SHADER, "vs", "vs_4_0")?, None, Some(&mut vs)) }.map_err(|e| e.to_string())?;
    Ok(BlurShaders { vs: vs.ok_or("vertex shader")?, down: ps("ps_down")?, gauss: ps("ps_gauss")?, mix: ps("ps_mix")? })
}

enum Cmd {
    Draw(egui::Rect, TextureId, u32, u32, i32),
    BlurBegin,
    BlurEnd { rect: egui::Rect, amount: f32, sigma: f32 },
}

struct Tex {
    _tex: Option<ID3D11Texture2D>,
    srv: ID3D11ShaderResourceView,
    nearest: bool,
}

pub struct Painter {
    /// Back buffer clear colour (premultiplied). Transparent for Mica/Acrylic.
    pub clear: [f32; 4],
    device: ID3D11Device,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cb: ID3D11Buffer,
    smp_linear: ID3D11SamplerState,
    smp_nearest: ID3D11SamplerState,
    blend: ID3D11BlendState,
    rast: ID3D11RasterizerState,
    vb: Option<ID3D11Buffer>,
    vb_cap: usize,
    ib: Option<ID3D11Buffer>,
    ib_cap: usize,
    textures: HashMap<TextureId, Tex>,
    verts: Vec<Vertex>,
    idx: Vec<u32>,
    /// Compiled on the first popup; Some(None) = not available, popups then lie on sharp content.
    blur_sh: Option<Option<BlurShaders>>,
    blur: Option<BlurTargets>,
}

fn dyn_buffer(device: &ID3D11Device, bytes: usize, bind: D3D11_BIND_FLAG) -> Option<ID3D11Buffer> {
    let d = D3D11_BUFFER_DESC {
        ByteWidth: bytes as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let mut b = None;
    unsafe { device.CreateBuffer(&d, None, Some(&mut b)).ok()? };
    b
}

fn sampler(device: &ID3D11Device, filter: D3D11_FILTER) -> Result<ID3D11SamplerState, String> {
    let d = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut s = None;
    unsafe { device.CreateSamplerState(&d, Some(&mut s)) }.map_err(|e| e.to_string())?;
    s.ok_or("sampler".into())
}

impl Painter {
    pub fn new(device: &ID3D11Device) -> Result<Self, String> {
        let vsb = compile(SHADER, "vs", "vs_4_0")?;
        let psb = compile(SHADER, "ps", "ps_4_0")?;
        unsafe {
            let mut vs = None;
            let mut ps = None;
            device.CreateVertexShader(&vsb, None, Some(&mut vs)).map_err(|e| e.to_string())?;
            device.CreatePixelShader(&psb, None, Some(&mut ps)).map_err(|e| e.to_string())?;
            let elems = [
                D3D11_INPUT_ELEMENT_DESC { SemanticName: PCSTR(b"POSITION\0".as_ptr()), SemanticIndex: 0, Format: DXGI_FORMAT_R32G32_FLOAT, InputSlot: 0, AlignedByteOffset: offset_of!(Vertex, pos) as u32, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 },
                D3D11_INPUT_ELEMENT_DESC { SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()), SemanticIndex: 0, Format: DXGI_FORMAT_R32G32_FLOAT, InputSlot: 0, AlignedByteOffset: offset_of!(Vertex, uv) as u32, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 },
                D3D11_INPUT_ELEMENT_DESC { SemanticName: PCSTR(b"COLOR\0".as_ptr()), SemanticIndex: 0, Format: DXGI_FORMAT_R8G8B8A8_UNORM, InputSlot: 0, AlignedByteOffset: offset_of!(Vertex, color) as u32, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 },
            ];
            let mut layout = None;
            device.CreateInputLayout(&elems, &vsb, Some(&mut layout)).map_err(|e| e.to_string())?;
            let cb = dyn_buffer(device, 16, D3D11_BIND_CONSTANT_BUFFER).ok_or("cb")?;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&bd, Some(&mut blend)).map_err(|e| e.to_string())?;
            let rd = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                ScissorEnable: true.into(),
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            let mut rast = None;
            device.CreateRasterizerState(&rd, Some(&mut rast)).map_err(|e| e.to_string())?;
            Ok(Painter {
                clear: [0.0; 4],
                device: device.clone(),
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                layout: layout.unwrap(),
                cb,
                smp_linear: sampler(device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?,
                smp_nearest: sampler(device, D3D11_FILTER_MIN_MAG_MIP_POINT)?,
                blend: blend.unwrap(),
                rast: rast.unwrap(),
                vb: None,
                vb_cap: 0,
                ib: None,
                ib_cap: 0,
                textures: HashMap::new(),
                verts: Vec::new(),
                idx: Vec::new(),
                blur_sh: None,
                blur: None,
            })
        }
    }

    fn apply_delta(&mut self, ctx: &ID3D11DeviceContext, delta: &TexturesDelta) {
        for (id, list) in &delta.set {
            for d in list {
                let egui::ImageData::Color(img) = &d.image;
                let [w, h] = img.resolution();
                let nearest = d.options.magnification == TextureFilter::Nearest;
                if let Some(pos) = d.pos {
                    if let Some(t) = self.textures.get(id)
                        && let Some(tex) = &t._tex {
                            let b = D3D11_BOX { left: pos[0] as u32, top: pos[1] as u32, front: 0, right: (pos[0] + w) as u32, bottom: (pos[1] + h) as u32, back: 1 };
                            unsafe { ctx.UpdateSubresource(tex, 0, Some(&b), img.pixels().as_ptr() as _, (w * 4) as u32, 0) };
                        }
                    continue;
                }
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: w as u32,
                    Height: h as u32,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                };
                let init = D3D11_SUBRESOURCE_DATA { pSysMem: img.pixels().as_ptr() as _, SysMemPitch: (w * 4) as u32, SysMemSlicePitch: 0 };
                unsafe {
                    let mut tex = None;
                    if self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).is_err() { continue; }
                    let tex: ID3D11Texture2D = tex.unwrap();
                    let mut srv = None;
                    if self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_err() { continue; }
                    self.textures.insert(*id, Tex { _tex: Some(tex), srv: srv.unwrap(), nearest });
                }
            }
        }
    }

    pub fn paint(&mut self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size_px: (u32, u32),
                 ppp: f32, prims: &[ClippedPrimitive], delta: &TexturesDelta,
                 user: &HashMap<u64, ID3D11ShaderResourceView>) {
        self.apply_delta(ctx, delta);
        self.draw(ctx, rtv, size_px, ppp, prims, user);
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn draw(&mut self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size_px: (u32, u32),
            ppp: f32, prims: &[ClippedPrimitive], user: &HashMap<u64, ID3D11ShaderResourceView>) {
        // Pack every mesh into one buffer pair.
        self.verts.clear();
        self.idx.clear();
        let mut cmds: Vec<Cmd> = Vec::with_capacity(prims.len());
        let mut blur = false;
        for p in prims {
            match &p.primitive {
                Primitive::Mesh(m) => {
                    if m.indices.is_empty() { continue; }
                    let base = self.verts.len() as i32;
                    let start = self.idx.len() as u32;
                    self.verts.extend_from_slice(&m.vertices);
                    self.idx.extend_from_slice(&m.indices);
                    cmds.push(Cmd::Draw(p.clip_rect, m.texture_id, start, m.indices.len() as u32, base));
                }
                Primitive::Callback(c) => match c.callback.downcast_ref::<BlurMark>() {
                    Some(BlurMark::Begin) => cmds.push(Cmd::BlurBegin),
                    Some(&BlurMark::End { amount, sigma }) => { blur = true; cmds.push(Cmd::BlurEnd { rect: c.rect, amount, sigma }); }
                    None => {}
                },
                _ => {}
            }
        }
        // the textures only exist while a popup is open
        let blur = if blur { self.prepare_blur(size_px) } else { self.blur = None; false };
        unsafe {
            ctx.ClearRenderTargetView(rtv, &self.clear);
            if self.idx.is_empty() { return; }
            let vbytes = self.verts.len() * size_of::<Vertex>();
            let ibytes = self.idx.len() * 4;
            if self.vb.is_none() || self.vb_cap < vbytes {
                self.vb_cap = vbytes.next_power_of_two().max(1 << 16);
                self.vb = dyn_buffer(&self.device, self.vb_cap, D3D11_BIND_VERTEX_BUFFER);
            }
            if self.ib.is_none() || self.ib_cap < ibytes {
                self.ib_cap = ibytes.next_power_of_two().max(1 << 16);
                self.ib = dyn_buffer(&self.device, self.ib_cap, D3D11_BIND_INDEX_BUFFER);
            }
            let (Some(vb), Some(ib)) = (self.vb.clone(), self.ib.clone()) else { return };
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if ctx.Map(&vb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(self.verts.as_ptr() as *const u8, m.pData as *mut u8, vbytes);
                ctx.Unmap(&vb, 0);
            }
            if ctx.Map(&ib, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(self.idx.as_ptr() as *const u8, m.pData as *mut u8, ibytes);
                ctx.Unmap(&ib, 0);
            }
            self.bind(ctx, rtv, size_px, ppp, &vb, &ib);

            let mut last_tex: Option<TextureId> = None;
            let mut content = false; // between Begin and End: drawing into the content texture
            for cmd in cmds {
                let (clip, tid, start, count, base) = match cmd {
                    Cmd::Draw(clip, tid, start, count, base) => (clip, tid, start, count, base),
                    Cmd::BlurBegin => {
                        if blur && let Some(t) = &self.blur {
                            ctx.ClearRenderTargetView(&t.full.rtv, &[0.0; 4]);
                            ctx.OMSetRenderTargets(Some(&[Some(t.full.rtv.clone())]), None);
                            content = true;
                        }
                        continue;
                    }
                    Cmd::BlurEnd { rect, amount, sigma } => {
                        if std::mem::take(&mut content) {
                            self.blur_back(ctx, rtv, size_px, ppp, rect, amount, sigma);
                            self.bind(ctx, rtv, size_px, ppp, &vb, &ib);
                            last_tex = None;
                        }
                        continue;
                    }
                };
                let r = RECT {
                    left: (clip.min.x * ppp).round().clamp(0.0, size_px.0 as f32) as i32,
                    top: (clip.min.y * ppp).round().clamp(0.0, size_px.1 as f32) as i32,
                    right: (clip.max.x * ppp).round().clamp(0.0, size_px.0 as f32) as i32,
                    bottom: (clip.max.y * ppp).round().clamp(0.0, size_px.1 as f32) as i32,
                };
                if r.right <= r.left || r.bottom <= r.top { continue; }
                ctx.RSSetScissorRects(Some(&[r]));
                if last_tex != Some(tid) {
                    let (srv, nearest) = match tid {
                        TextureId::User(u) => match user.get(&u) { Some(s) => (s.clone(), false), None => continue },
                        _ => match self.textures.get(&tid) { Some(t) => (t.srv.clone(), t.nearest), None => continue },
                    };
                    ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
                    let s = if nearest { &self.smp_nearest } else { &self.smp_linear };
                    ctx.PSSetSamplers(0, Some(&[Some(s.clone())]));
                    last_tex = Some(tid);
                }
                ctx.DrawIndexed(count, start, base);
            }
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
    }

    /// Everything the egui meshes need, drawing into `rtv`.
    unsafe fn bind(&self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size_px: (u32, u32), ppp: f32, vb: &ID3D11Buffer, ib: &ID3D11Buffer) {
        unsafe {
            self.constants(ctx, [size_px.0 as f32 / ppp, size_px.1 as f32 / ppp, 0.0, 0.0]);
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size_px.0 as f32, Height: size_px.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            ctx.RSSetViewports(Some(&[vp]));
            ctx.RSSetState(&self.rast);
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<Vertex>() as u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(0, 1, Some(&Some(vb.clone())), Some(&stride), Some(&offset));
            ctx.IASetIndexBuffer(ib, DXGI_FORMAT_R32_UINT, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
            ctx.OMSetDepthStencilState(None, 0);
        }
    }

    unsafe fn constants(&self, ctx: &ID3D11DeviceContext, v: [f32; 4]) {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(v.as_ptr() as *const u8, m.pData as *mut u8, 16);
                ctx.Unmap(&self.cb, 0);
            }
        }
    }

    /// Shaders and textures for the blur; false = not available (content stays sharp).
    fn prepare_blur(&mut self, size: (u32, u32)) -> bool {
        if self.blur_sh.is_none() {
            self.blur_sh = Some(match blur_shaders(&self.device) {
                Ok(s) => Some(s),
                Err(e) => { crate::modules::log(&format!("popup blur: {e}; popups open without it")); None }
            });
        }
        if !matches!(self.blur_sh, Some(Some(_))) { return false; }
        if self.blur.as_ref().is_none_or(|b| b.size != size) {
            let (qw, qh) = (size.0.div_ceil(4), size.1.div_ceil(4));
            let d = &self.device;
            self.blur = (|| Some(BlurTargets { size, full: target(d, size.0, size.1)?, a: target(d, qw, qh)?, b: target(d, qw, qh)? }))();
        }
        self.blur.is_some()
    }

    /// Blur the content texture and draw it into `rtv` inside `rect`.
    unsafe fn blur_back(&self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size: (u32, u32), ppp: f32, rect: egui::Rect, amount: f32, sigma: f32) {
        let (Some(t), Some(Some(sh))) = (&self.blur, &self.blur_sh) else { return };
        let (qw, qh) = (size.0.div_ceil(4), size.1.div_ceil(4));
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&sh.vs, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp_linear.clone())]));
            let pass = |out: &ID3D11RenderTargetView, (w, h): (u32, u32), scissor: RECT, ps: &ID3D11PixelShader, src: [Option<ID3D11ShaderResourceView>; 2], c: [f32; 4]| {
                // a texture can't be read while it is still bound as the target, or the reverse
                ctx.PSSetShaderResources(0, Some(&[None, None]));
                ctx.OMSetRenderTargets(Some(&[Some(out.clone())]), None);
                ctx.PSSetShaderResources(0, Some(&src));
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
                ctx.RSSetScissorRects(Some(&[scissor]));
                ctx.PSSetShader(ps, None);
                self.constants(ctx, c);
                ctx.Draw(3, 0);
            };
            let quarter = RECT { left: 0, top: 0, right: qw as i32, bottom: qh as i32 };
            let s = (sigma * ppp / 4.0).max(0.5);
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            pass(&t.a.rtv, (qw, qh), quarter, &sh.down, [Some(t.full.srv.clone()), None], [1.0 / size.0 as f32, 1.0 / size.1 as f32, 0.0, 0.0]);
            pass(&t.b.rtv, (qw, qh), quarter, &sh.gauss, [Some(t.a.srv.clone()), None], [1.0 / qw as f32, 0.0, s, 0.0]);
            pass(&t.a.rtv, (qw, qh), quarter, &sh.gauss, [Some(t.b.srv.clone()), None], [0.0, 1.0 / qh as f32, s, 0.0]);
            ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
            let px = |v: f32, max: u32| (v * ppp).round().clamp(0.0, max as f32) as i32;
            let r = RECT { left: px(rect.min.x, size.0), top: px(rect.min.y, size.1), right: px(rect.max.x, size.0), bottom: px(rect.max.y, size.1) };
            pass(rtv, size, r, &sh.mix, [Some(t.full.srv.clone()), Some(t.a.srv.clone())], [0.0, 0.0, 0.0, amount.clamp(0.0, 1.0)]);
            ctx.PSSetShaderResources(0, Some(&[None, None]));
        }
    }
}
