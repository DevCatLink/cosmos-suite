//! egui renderer on Direct3D 11.
//! All meshes of a frame go into one dynamic vertex/index buffer pair; user textures (video frames,
//! thumbnails, the program monitor) are plain shader resource views, so nothing is copied.

use std::collections::HashMap;
use std::mem::{offset_of, size_of};
use std::sync::OnceLock;

use egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use egui::{TextureFilter, TextureId, TexturesDelta};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::compile_named;

/// Pictures that an app's windows share, by the number in their `TextureId::User`.
pub type UserTextures = HashMap<u64, ID3D11ShaderResourceView>;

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

struct Tex {
    /// None for a texture that someone else owns or that never changes.
    tex: Option<ID3D11Texture2D>,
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
    vb: Grow,
    ib: Grow,
    textures: HashMap<TextureId, Tex>,
    verts: Vec<Vertex>,
    idx: Vec<u32>,
}

/// A vertex or index buffer that is made bigger when a frame needs more.
#[derive(Default)]
struct Grow { buffer: Option<ID3D11Buffer>, bytes: usize }

/// Put `data` into the buffer. False when there is no buffer for it: then nothing can be drawn.
fn fill<T: Copy>(device: &ID3D11Device, ctx: &ID3D11DeviceContext, b: &mut Grow, data: &[T], bind: D3D11_BIND_FLAG) -> bool {
    let need = size_of_val(data);
    if b.bytes < need {
        let bytes = need.next_power_of_two().max(1 << 16);
        b.buffer = dyn_buffer(device, bytes, bind);
        b.bytes = if b.buffer.is_some() { bytes } else { 0 };
    }
    b.buffer.as_ref().is_some_and(|b| write(ctx, b, data))
}

/// Replace what is in a dynamic buffer, which has room for `data`.
fn write<T: Copy>(ctx: &ID3D11DeviceContext, buffer: &ID3D11Buffer, data: &[T]) -> bool {
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        if ctx.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_err() { return false; }
        std::ptr::copy_nonoverlapping(data.as_ptr() as *const u8, m.pData as *mut u8, size_of_val(data));
        ctx.Unmap(buffer, 0);
    }
    true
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
    s.ok_or_else(|| "sampler".into())
}

impl Painter {
    pub fn new(device: &ID3D11Device) -> Result<Self, String> {
        // once per process: an app's other windows, each opened menu too, have painters of their own
        type Code = (Vec<u8>, Vec<u8>);
        static CODE: OnceLock<Result<Code, String>> = OnceLock::new();
        let part = |entry, target| compile_named("egui", SHADER, entry, target);
        let (vsb, psb) = CODE.get_or_init(|| Ok((part("vs", "vs_4_0")?, part("ps", "ps_4_0")?))).as_ref().map_err(String::clone)?;
        unsafe {
            let mut vs = None;
            let mut ps = None;
            device.CreateVertexShader(vsb, None, Some(&mut vs)).map_err(|e| e.to_string())?;
            device.CreatePixelShader(psb, None, Some(&mut ps)).map_err(|e| e.to_string())?;
            let elems = [
                D3D11_INPUT_ELEMENT_DESC { SemanticName: s!("POSITION"), SemanticIndex: 0, Format: DXGI_FORMAT_R32G32_FLOAT, InputSlot: 0, AlignedByteOffset: offset_of!(Vertex, pos) as u32, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 },
                D3D11_INPUT_ELEMENT_DESC { SemanticName: s!("TEXCOORD"), SemanticIndex: 0, Format: DXGI_FORMAT_R32G32_FLOAT, InputSlot: 0, AlignedByteOffset: offset_of!(Vertex, uv) as u32, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 },
                D3D11_INPUT_ELEMENT_DESC { SemanticName: s!("COLOR"), SemanticIndex: 0, Format: DXGI_FORMAT_R8G8B8A8_UNORM, InputSlot: 0, AlignedByteOffset: offset_of!(Vertex, color) as u32, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 },
            ];
            let mut layout = None;
            device.CreateInputLayout(&elems, vsb, Some(&mut layout)).map_err(|e| e.to_string())?;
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
                clear: [0.07, 0.07, 0.082, 1.0],
                device: device.clone(),
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                layout: layout.unwrap(),
                cb,
                smp_linear: sampler(device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?,
                smp_nearest: sampler(device, D3D11_FILTER_MIN_MAG_MIP_POINT)?,
                blend: blend.unwrap(),
                rast: rast.unwrap(),
                vb: Grow::default(),
                ib: Grow::default(),
                textures: HashMap::new(),
                verts: Vec::new(),
                idx: Vec::new(),
            })
        }
    }

    /// A painter whose frames start fully transparent, for windows that show what is behind them.
    pub fn see_through(device: &ID3D11Device) -> Result<Self, String> { Ok(Painter { clear: [0.0; 4], ..Painter::new(device)? }) }

    /// Register (or replace) an externally owned texture, e.g. a decoded video frame.
    pub fn set_user_texture(&mut self, id: u64, srv: &ID3D11ShaderResourceView) -> TextureId {
        let tid = TextureId::User(id);
        self.textures.insert(tid, Tex { tex: None, srv: srv.clone(), nearest: false });
        tid
    }

    pub fn free_user_texture(&mut self, id: u64) { self.textures.remove(&TextureId::User(id)); }

    /// Upload premultiplied BGRA pixels (thumbnails, photos) as an immutable texture under `id`.
    pub fn upload_bgra(&mut self, id: u64, w: u32, h: u32, px: &[u8]) -> Option<TextureId> {
        if w == 0 || h == 0 || px.len() < w as usize * h as usize * 4 { return None; }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        unsafe {
            let mut tex = None;
            self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).ok()?;
            let tex: ID3D11Texture2D = tex?;
            let mut srv = None;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).ok()?;
            let tid = TextureId::User(id);
            self.textures.insert(tid, Tex { tex: None, srv: srv?, nearest: false });
            Some(tid)
        }
    }

    /// Create or update one of egui's own textures.
    pub fn set_texture(&mut self, ctx: &ID3D11DeviceContext, id: TextureId, d: &egui::epaint::ImageDelta) {
        let egui::ImageData::Color(img) = &d.image;
        let [w, h] = img.resolution();
        let nearest = d.options.magnification == TextureFilter::Nearest;
        if let Some(pos) = d.pos {
            if let Some(t) = self.textures.get(&id) {
                if let Some(tex) = &t.tex {
                    let b = D3D11_BOX { left: pos[0] as u32, top: pos[1] as u32, front: 0, right: (pos[0] + w) as u32, bottom: (pos[1] + h) as u32, back: 1 };
                    unsafe { ctx.UpdateSubresource(tex, 0, Some(&b), img.pixels().as_ptr() as _, (w * 4) as u32, 0) };
                }
            }
            return;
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
            if self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).is_err() { return; }
            let tex: ID3D11Texture2D = tex.unwrap();
            let mut srv = None;
            if self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_err() { return; }
            self.textures.insert(id, Tex { tex: Some(tex), srv: srv.unwrap(), nearest });
        }
    }

    /// Draw one frame. egui reports each texture change only once, so they are taken over even when
    /// there is nothing to draw on just now (`rtv` is None).
    pub fn paint(&mut self, ctx: &ID3D11DeviceContext, rtv: Option<&ID3D11RenderTargetView>, size_px: (u32, u32),
                 ppp: f32, prims: &[ClippedPrimitive], delta: &mut TexturesDelta) {
        self.frame(ctx, rtv, size_px, ppp, prims, delta, None, true);
    }

    /// The same on top of what is in the back buffer already, such as a picture of a video.
    pub fn paint_over(&mut self, ctx: &ID3D11DeviceContext, rtv: Option<&ID3D11RenderTargetView>, size_px: (u32, u32),
                      ppp: f32, prims: &[ClippedPrimitive], delta: &mut TexturesDelta) {
        self.frame(ctx, rtv, size_px, ppp, prims, delta, None, false);
    }

    /// `paint` for an app with several windows: `user` holds the pictures (`TextureId::User`) that all
    /// of them draw, without a copy in each window's painter.
    pub fn paint_shared(&mut self, ctx: &ID3D11DeviceContext, rtv: Option<&ID3D11RenderTargetView>, size_px: (u32, u32),
                        ppp: f32, prims: &[ClippedPrimitive], delta: &mut TexturesDelta, user: &UserTextures) {
        self.frame(ctx, rtv, size_px, ppp, prims, delta, Some(user), true);
    }

    fn frame(&mut self, ctx: &ID3D11DeviceContext, rtv: Option<&ID3D11RenderTargetView>, size_px: (u32, u32),
             ppp: f32, prims: &[ClippedPrimitive], delta: &mut TexturesDelta, user: Option<&UserTextures>, clear: bool) {
        for (id, list) in &delta.set { for d in list { self.set_texture(ctx, *id, d); } }
        if let Some(rtv) = rtv {
            if clear { unsafe { ctx.ClearRenderTargetView(rtv, &self.clear) }; }
            self.draw(ctx, rtv, size_px, ppp, prims, user);
        }
        for id in &delta.free { self.textures.remove(id); }
        delta.clear(); // egui insists that someone takes them
    }

    /// Take over texture changes without drawing.
    pub fn skip(&mut self, ctx: &ID3D11DeviceContext, delta: &mut TexturesDelta) { self.paint(ctx, None, (0, 0), 1.0, &[], delta); }

    fn draw(&mut self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size_px: (u32, u32), ppp: f32, prims: &[ClippedPrimitive], user: Option<&UserTextures>) {
        // Pack every mesh into one buffer pair.
        self.verts.clear();
        self.idx.clear();
        let mut draws: Vec<(egui::Rect, TextureId, u32, u32, i32)> = Vec::with_capacity(prims.len());
        for p in prims {
            if let Primitive::Mesh(m) = &p.primitive {
                if m.indices.is_empty() { continue; }
                let base = self.verts.len() as i32;
                let start = self.idx.len() as u32;
                self.verts.extend_from_slice(&m.vertices);
                self.idx.extend_from_slice(&m.indices);
                draws.push((p.clip_rect, m.texture_id, start, m.indices.len() as u32, base));
            }
        }
        unsafe {
            if draws.is_empty() { return; }
            if !fill(&self.device, ctx, &mut self.vb, &self.verts, D3D11_BIND_VERTEX_BUFFER) || !fill(&self.device, ctx, &mut self.ib, &self.idx, D3D11_BIND_INDEX_BUFFER) { return; }
            let screen = [size_px.0 as f32 / ppp, size_px.1 as f32 / ppp, 0.0, 0.0];
            if !write(ctx, &self.cb, &screen) { return; }

            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size_px.0 as f32, Height: size_px.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            ctx.RSSetViewports(Some(&[vp]));
            ctx.RSSetState(&self.rast);
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<Vertex>() as u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(0, 1, Some(&self.vb.buffer), Some(&stride), Some(&offset));
            ctx.IASetIndexBuffer(self.ib.buffer.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
            ctx.OMSetDepthStencilState(None, 0);

            let mut last_tex: Option<TextureId> = None;
            for (clip, tid, start, count, base) in draws {
                let r = RECT {
                    left: (clip.min.x * ppp).round().clamp(0.0, size_px.0 as f32) as i32,
                    top: (clip.min.y * ppp).round().clamp(0.0, size_px.1 as f32) as i32,
                    right: (clip.max.x * ppp).round().clamp(0.0, size_px.0 as f32) as i32,
                    bottom: (clip.max.y * ppp).round().clamp(0.0, size_px.1 as f32) as i32,
                };
                if r.right <= r.left || r.bottom <= r.top { continue; }
                ctx.RSSetScissorRects(Some(&[r]));
                if last_tex != Some(tid) {
                    let shared = if let (Some(user), TextureId::User(id)) = (user, tid) { user.get(&id) } else { None };
                    let (srv, nearest) = match (shared, self.textures.get(&tid)) {
                        (Some(s), _) => (s, false),
                        (None, Some(t)) => (&t.srv, t.nearest),
                        (None, None) => continue,
                    };
                    ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    let s = if nearest { &self.smp_nearest } else { &self.smp_linear };
                    ctx.PSSetSamplers(0, Some(&[Some(s.clone())]));
                    last_tex = Some(tid);
                }
                ctx.DrawIndexed(count, start, base);
            }
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
    }
}
