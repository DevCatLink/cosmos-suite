//! egui renderer on Direct3D 11 (from Splice).
//! All meshes of a frame go into one dynamic vertex/index buffer; user textures (video frames,
//! thumbnails, the program monitor) are plain shader resource views, so nothing is copied.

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

struct Tex {
    _tex: Option<ID3D11Texture2D>,
    srv: ID3D11ShaderResourceView,
    size: [usize; 2],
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
    unsafe { device.CreateSamplerState(&d, Some(&mut s)).map_err(|e| e.to_string())? };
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
                vb: None,
                vb_cap: 0,
                ib: None,
                ib_cap: 0,
                textures: HashMap::new(),
                verts: Vec::new(),
                idx: Vec::new(),
            })
        }
    }

    /// Register (or replace) an externally owned texture, e.g. a decoded video frame.
    pub fn set_user_texture(&mut self, id: u64, srv: &ID3D11ShaderResourceView, size: [usize; 2]) -> TextureId {
        let tid = TextureId::User(id);
        self.textures.insert(tid, Tex { _tex: None, srv: srv.clone(), size, nearest: false });
        tid
    }

    pub fn free_user_texture(&mut self, id: u64) { self.textures.remove(&TextureId::User(id)); }

    /// Upload premultiplied BGRA pixels (thumbnails, photos) as an immutable texture under `id`.
    pub fn upload_bgra(&mut self, id: u64, w: u32, h: u32, px: &[u8]) -> Option<TextureId> {
        if w == 0 || h == 0 || px.len() < (w * h * 4) as usize { return None; }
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
            self.textures.insert(tid, Tex { _tex: None, srv: srv?, size: [w as usize, h as usize], nearest: false });
            Some(tid)
        }
    }

    fn apply_delta(&mut self, ctx: &ID3D11DeviceContext, delta: &TexturesDelta) {
        for (id, list) in &delta.set {
            for d in list {
                let egui::ImageData::Color(img) = &d.image;
                let [w, h] = img.resolution();
                let nearest = d.options.magnification == TextureFilter::Nearest;
                if let Some(pos) = d.pos {
                    if let Some(t) = self.textures.get(id) {
                        if let Some(tex) = &t._tex {
                            let b = D3D11_BOX { left: pos[0] as u32, top: pos[1] as u32, front: 0, right: (pos[0] + w) as u32, bottom: (pos[1] + h) as u32, back: 1 };
                            unsafe { ctx.UpdateSubresource(tex, 0, Some(&b), img.pixels().as_ptr() as _, (w * 4) as u32, 0) };
                        }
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
                    self.textures.insert(*id, Tex { _tex: Some(tex), srv: srv.unwrap(), size: [w, h], nearest });
                }
            }
        }
    }

    pub fn paint(&mut self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size_px: (u32, u32),
                 ppp: f32, prims: &[ClippedPrimitive], delta: &TexturesDelta) {
        self.apply_delta(ctx, delta);
        self.draw(ctx, rtv, size_px, ppp, prims);
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn draw(&mut self, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, size_px: (u32, u32), ppp: f32, prims: &[ClippedPrimitive]) {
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
            ctx.ClearRenderTargetView(rtv, &self.clear);
            if draws.is_empty() { return; }
            let vbytes = self.verts.len() * size_of::<Vertex>();
            let ibytes = self.idx.len() * 4;
            if self.vb_cap < vbytes {
                // the size counts only once the buffer exists, so a failure is tried again
                let cap = vbytes.next_power_of_two().max(1 << 16);
                self.vb = dyn_buffer(&self.device, cap, D3D11_BIND_VERTEX_BUFFER);
                self.vb_cap = if self.vb.is_some() { cap } else { 0 };
            }
            if self.ib_cap < ibytes {
                let cap = ibytes.next_power_of_two().max(1 << 16);
                self.ib = dyn_buffer(&self.device, cap, D3D11_BIND_INDEX_BUFFER);
                self.ib_cap = if self.ib.is_some() { cap } else { 0 };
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
            let screen = [size_px.0 as f32 / ppp, size_px.1 as f32 / ppp, 0.0, 0.0];
            if ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(screen.as_ptr() as *const u8, m.pData as *mut u8, 16);
                ctx.Unmap(&self.cb, 0);
            }

            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size_px.0 as f32, Height: size_px.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            ctx.RSSetViewports(Some(&[vp]));
            ctx.RSSetState(&self.rast);
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<Vertex>() as u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(0, 1, Some(&Some(vb)), Some(&stride), Some(&offset));
            ctx.IASetIndexBuffer(&ib, DXGI_FORMAT_R32_UINT, 0);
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
                    let Some(t) = self.textures.get(&tid) else { continue };
                    ctx.PSSetShaderResources(0, Some(&[Some(t.srv.clone())]));
                    let s = if t.nearest { &self.smp_nearest } else { &self.smp_linear };
                    ctx.PSSetSamplers(0, Some(&[Some(s.clone())]));
                    last_tex = Some(tid);
                }
                ctx.DrawIndexed(count, start, base);
            }
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
    }

    #[allow(dead_code)]
    pub fn texture_size(&self, id: TextureId) -> Option<[usize; 2]> { self.textures.get(&id).map(|t| t.size) }
}
