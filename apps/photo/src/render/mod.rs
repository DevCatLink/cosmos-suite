//! GPU photo pipeline on Direct3D 11.
//!
//! The source photo lives on the GPU once, at full resolution, as linear RGBA16F with a mip chain.
//! Every frame is rendered only for the pixels that are shown: a "pass" is a render target plus
//! the affine map from its pixels to source pixels. The screen preview, the histogram thumbnail
//! and full-resolution export bands all use the same passes, so what you see is what you export.
//!
//! Per pass: [clone/heal offset map] -> develop -> for each layer: [mask] [paint] blend -> output.

pub mod export;
mod texture;

use std::collections::HashMap;
use std::thread::JoinHandle;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use crate::color::{self, Aff, CamColor};
use crate::decode::{Decoded, Pixels};
use crate::doc::*;
use galaxy_gfx::compile;
use texture::{Target, texture};

const SHADERS: &str = include_str!("shaders.hlsl");

pub const F16: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

/// Source code for one compile unit: the shared section plus the named sections. Splitting keeps
/// each unit's register bindings unique (fxc rejects overlapping ones).
fn unit(sections: &[&str]) -> String {
    let mut out = String::new();
    let mut cur = String::new();
    for line in SHADERS.lines() {
        if let Some(name) = line.strip_prefix("//@@ ") { cur = name.trim().to_string(); continue; }
        if cur == "common" || sections.contains(&cur.as_str()) { out.push_str(line); out.push('\n'); }
    }
    out
}

/// The developed photo's source on the GPU.
pub struct Source {
    pub tex: Target,
    pub w: u32,
    pub h: u32,
    /// Raw colour science; None for JPEG/PNG/… (already sRGB).
    pub cam: Option<CamColor>,
    pub meta: crate::decode::Meta,
}

impl Source {
    pub fn is_raw(&self) -> bool { self.cam.is_some() }
}

/// One render: target size, the map from its pixels to source pixels and to output pixels.
#[derive(Clone, Copy, Debug)]
pub struct Pass {
    pub w: u32,
    pub h: u32,
    /// S px <- T px.
    pub s_from_t: Aff,
    /// O px <- T px.
    pub o_from_t: Aff,
    /// Size of the developed photo (O).
    pub out: (f64, f64),
}

/// Render targets for one kind of pass (view, histogram or export band).
#[derive(Default)]
pub struct Targets {
    pub comp: [Target; 2],
    pub before: Target,
    pub paint: Target,
    pub mask: Target,
    pub retouch: Target,
    pub out: Target,
}

impl Targets {
    pub fn bytes(&self) -> u64 {
        self.comp.iter().chain([&self.before, &self.paint, &self.mask, &self.retouch, &self.out]).map(|t| t.bytes()).sum()
    }
    pub fn release(&mut self) { *self = Targets::default(); }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Inst { shape: [f32; 4], prm: [f32; 4], col: [f32; 4], cshape: [f32; 4], cprm: [f32; 4] }

/// The pipeline's GPU programs. Compiling them takes a while, so it doesn't hold up the window.
struct Shaders {
    vs_full: ID3D11VertexShader,
    ps_demosaic: ID3D11PixelShader,
    ps_linearize: ID3D11PixelShader,
    ps_develop: ID3D11PixelShader,
    ps_layer: ID3D11PixelShader,
    ps_output: ID3D11PixelShader,
    vs_stamp: ID3D11VertexShader,
    ps_stamp: ID3D11PixelShader,
    stamp_layout: ID3D11InputLayout,
}

impl Shaders {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let imp = unit(&["import"]);
        let dev = unit(&["tone"]);
        let lay = unit(&["tone", "layer"]);
        let stm = unit(&["stamp"]);
        let out = unit(&["output"]);
        let e = |r: windows::core::Result<()>| r.map_err(|e| e.to_string());
        unsafe {
            let ps = |src: &str, name: &str| -> Result<ID3D11PixelShader, String> {
                let b = compile(src, name, "ps_5_0")?;
                let mut s = None;
                device.CreatePixelShader(&b, None, Some(&mut s)).map_err(|e| format!("{name}: {e}"))?;
                Ok(s.unwrap())
            };
            let vsb = compile(&imp, "vs_full", "vs_5_0")?;
            let mut vs_full = None;
            e(device.CreateVertexShader(&vsb, None, Some(&mut vs_full)))?;
            let vsb_st = compile(&stm, "vs_stamp", "vs_5_0")?;
            let mut vs_stamp = None;
            e(device.CreateVertexShader(&vsb_st, None, Some(&mut vs_stamp)))?;
            let names = [b"TEXCOORD\0"; 5];
            let elems: Vec<D3D11_INPUT_ELEMENT_DESC> = (0..5).map(|i| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(names[i].as_ptr()), SemanticIndex: i as u32, Format: DXGI_FORMAT_R32G32B32A32_FLOAT, InputSlot: 0,
                AlignedByteOffset: (i * 16) as u32, InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA, InstanceDataStepRate: 1,
            }).collect();
            let mut stamp_layout = None;
            e(device.CreateInputLayout(&elems, &vsb_st, Some(&mut stamp_layout)))?;
            Ok(Shaders {
                vs_full: vs_full.unwrap(),
                ps_demosaic: ps(&imp, "ps_demosaic")?, ps_linearize: ps(&imp, "ps_linearize")?,
                ps_develop: ps(&dev, "ps_develop")?, ps_layer: ps(&lay, "ps_layer")?, ps_output: ps(&out, "ps_output")?,
                vs_stamp: vs_stamp.unwrap(), ps_stamp: ps(&stm, "ps_stamp")?, stamp_layout: stamp_layout.unwrap(),
            })
        }
    }
}

pub struct Engine {
    pub device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    /// None until the first photo is loaded.
    sh: Option<Shaders>,
    /// The thread that prepares the shaders behind the open window.
    sh_job: Option<JoinHandle<Result<Shaders, String>>>,
    cb0: ID3D11Buffer,
    cb1: ID3D11Buffer,
    smp: [ID3D11SamplerState; 2],
    blend_off: ID3D11BlendState,
    blend_premul: ID3D11BlendState,
    rast: ID3D11RasterizerState,
    inst: Option<ID3D11Buffer>,
    inst_cap: usize,
    pub source: Option<Source>,
    /// Tone-curve LUTs per layer id (0 = Develop): (hash, texture).
    luts: HashMap<u32, (u64, ID3D11ShaderResourceView)>,
    identity_lut: ID3D11ShaderResourceView,
    retouch_format: DXGI_FORMAT,
    /// Placed images by path: (texture, width, height) or None when they failed to load.
    images: HashMap<String, Option<(ID3D11ShaderResourceView, u32, u32)>>,
    /// Text layers by layer id.
    texts: HashMap<u32, TextCache>,
}

/// The outline of a text layer and its picture, kept while the text and font stay the same.
struct TextCache {
    /// Same text, font and layout; position, size, colour and rotation don't matter.
    of: TextLayer,
    outline: Option<crate::text::Outline>,
    /// Font size in the picture.
    px: f32,
    pic: Target,
}

const CB0_SIZE: usize = 32 * 16;
const CB1_SIZE: usize = 5 * 16;

impl Engine {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self, String> {
        let e = |r: windows::core::Result<()>| r.map_err(|e| e.to_string());
        let dev = device.clone();
        let sh_job = std::thread::Builder::new().name("shaders".into()).spawn(move || {
            let t = Instant::now();
            let r = Shaders::new(&dev);
            crate::perf::op("start_shaders_ms", t.elapsed().as_secs_f32() * 1000.0);
            r
        }).map_err(|e| e.to_string())?;
        unsafe {
            let cbuf = |size: usize| -> Result<ID3D11Buffer, String> {
                let d = D3D11_BUFFER_DESC { ByteWidth: size as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
                let mut b = None;
                device.CreateBuffer(&d, None, Some(&mut b)).map_err(|e| e.to_string())?;
                Ok(b.unwrap())
            };
            let sampler = |f: D3D11_FILTER| -> Result<ID3D11SamplerState, String> {
                let d = D3D11_SAMPLER_DESC { Filter: f, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
                let mut s = None;
                device.CreateSamplerState(&d, Some(&mut s)).map_err(|e| e.to_string())?;
                Ok(s.unwrap())
            };
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let mut blend_off = None;
            e(device.CreateBlendState(&bd, Some(&mut blend_off)))?;
            // premultiplied "over": dest = src + dest * (1 - src.a), for colour and alpha
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend_premul = None;
            e(device.CreateBlendState(&bd, Some(&mut blend_premul)))?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            let mut rast = None;
            e(device.CreateRasterizerState(&rd, Some(&mut rast)))?;
            let ident: Vec<[u16; 4]> = (0..256).map(|i| { let x = to_half(i as f32 / 255.0); [x, x, x, to_half(1.0)] }).collect();
            let (_, identity_lut) = texture(device, 256, 1, F16, bytes_of(&ident), 256 * 8)?;
            // clone/heal offsets need 32-bit floats when the GPU can blend them, else half floats
            let blendable = device.CheckFormatSupport(DXGI_FORMAT_R32G32B32A32_FLOAT).map(|s| s & D3D11_FORMAT_SUPPORT_BLENDABLE.0 as u32 != 0).unwrap_or(false);
            let retouch_format = if blendable { DXGI_FORMAT_R32G32B32A32_FLOAT } else { F16 };
            Ok(Engine {
                device: device.clone(), ctx: ctx.clone(), sh: None, sh_job: Some(sh_job),
                cb0: cbuf(CB0_SIZE)?, cb1: cbuf(CB1_SIZE)?,
                smp: [sampler(D3D11_FILTER_MIN_MAG_MIP_LINEAR)?, sampler(D3D11_FILTER_MIN_MAG_MIP_POINT)?],
                blend_off: blend_off.unwrap(), blend_premul: blend_premul.unwrap(), rast: rast.unwrap(),
                inst: None, inst_cap: 0, source: None, luts: HashMap::new(), identity_lut, retouch_format, images: HashMap::new(), texts: HashMap::new(),
            })
        }
    }

    /// False while the shaders are still being prepared; loading a photo now would have to wait.
    pub fn ready(&self) -> bool { self.sh_job.as_ref().is_none_or(|j| j.is_finished()) }

    /// Take over the shaders from their thread, waiting for them if necessary.
    fn finish_shaders(&mut self) -> Result<(), String> {
        if self.sh.is_some() { return Ok(()); }
        let r = match self.sh_job.take() {
            Some(j) => j.join().unwrap_or_else(|_| Err("stopped unexpectedly".into())),
            None => Shaders::new(&self.device), // it failed before: try once more
        };
        self.sh = Some(r.map_err(|e| format!("The photo engine couldn't start. GPU shaders: {e}"))?);
        Ok(())
    }

    /// Only called with a photo loaded, and `load_source` gets the shaders first.
    fn sh(&self) -> &Shaders { self.sh.as_ref().expect("a photo is loaded") }

    // ------------------------------------------------------------------------------------------ source

    /// Upload a decoded photo: raw mosaics are demosaiced on the GPU; then a mip chain is built
    /// (the preview samples the level that matches the zoom; blurs for clarity/healing use coarser ones).
    pub fn load_source(&mut self, d: Decoded) -> Result<(), String> {
        self.source = None;
        self.finish_shaders()?;
        self.luts.clear();
        let (ow, oh) = d.oriented_size();
        let (w, h) = d.px.size();
        let map = crate::decode::orientation_map(d.orientation, w, h);
        let mut cb = [[0f32; 4]; 6];
        cb[0] = [map[0][0] as f32, map[0][1] as f32, map[0][2] as f32, 0.0];
        cb[1] = [map[1][0] as f32, map[1][1] as f32, map[1][2] as f32, 0.0];
        let (upload, ps) = match &d.px {
            Pixels::Cfa { data, w: mw, h: mh, crop, colors, black, mul } => {
                cb[2] = [crop[0] as f32, crop[1] as f32, (crop[2] - 1) as f32, (crop[3] - 1) as f32];
                cb[3] = colors.map(|c| c as f32);
                cb[4] = *black;
                cb[5] = *mul;
                (texture(&self.device, *mw, *mh, DXGI_FORMAT_R16_UNORM, bytes_of(data), mw * 2)?, &self.sh().ps_demosaic)
            }
            Pixels::Bgra8 { data, w, h } => (texture(&self.device, *w, *h, DXGI_FORMAT_B8G8R8A8_UNORM, data, w * 4)?, &self.sh().ps_linearize),
            Pixels::Rgba16 { data, w, h } => (texture(&self.device, *w, *h, DXGI_FORMAT_R16G16B16A16_UNORM, bytes_of(data), w * 8)?, &self.sh().ps_linearize),
        };
        let mips = 32 - ow.max(oh).leading_zeros();
        let mut tex = Target::default();
        if !tex.ensure(&self.device, ow, oh, F16, mips) { return Err(format!("Not enough graphics memory for a {ow}×{oh} photo.")); }
        let ps = ps.clone();
        // the mosaic is bound at t0, 8/16-bit sRGB pictures at t1 (separate registers for fxc)
        let srvs = if matches!(d.px, Pixels::Cfa { .. }) { [Some(upload.1.clone()), None] } else { [None, Some(upload.1.clone())] };
        drop(d.px);
        unsafe {
            self.write_cb(&self.cb0, bytes_of(&cb));
            self.full_pass(&tex, &ps, &srvs, std::slice::from_ref(&self.cb0));
            self.ctx.GenerateMips(tex.srv.as_ref().unwrap());
        }
        drop(upload);
        self.source = Some(Source { tex, w: ow, h: oh, cam: d.cam, meta: d.meta });
        Ok(())
    }

    // ------------------------------------------------------------------------------------------ helpers

    unsafe fn write_cb(&self, b: &ID3D11Buffer, data: &[u8]) {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(b, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), m.pData as *mut u8, data.len());
                self.ctx.Unmap(b, 0);
            }
        }
    }

    fn viewport(&self, w: u32, h: u32) {
        let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 };
        unsafe { self.ctx.RSSetViewports(Some(&[vp])); }
    }

    /// Fullscreen triangle into `dst` with the given shader resources (t0..) and constant buffers (b0..).
    unsafe fn full_pass(&self, dst: &Target, ps: &ID3D11PixelShader, srvs: &[Option<ID3D11ShaderResourceView>], cbs: &[ID3D11Buffer]) {
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(std::slice::from_ref(&dst.rtv)), None);
            self.viewport(dst.w, dst.h);
            c.RSSetState(&self.rast);
            c.OMSetBlendState(&self.blend_off, None, 0xffff_ffff);
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.sh().vs_full, None);
            c.PSSetShader(ps, None);
            let cbs: Vec<Option<ID3D11Buffer>> = cbs.iter().cloned().map(Some).collect();
            c.PSSetConstantBuffers(0, Some(&cbs));
            c.PSSetSamplers(0, Some(&[Some(self.smp[0].clone()), Some(self.smp[1].clone())]));
            c.PSSetShaderResources(0, Some(srvs));
            c.Draw(3, 0);
            let none: Vec<Option<ID3D11ShaderResourceView>> = vec![None; srvs.len()];
            c.PSSetShaderResources(0, Some(&none));
            c.OMSetRenderTargets(None, None);
        }
    }

    /// Instanced stamps (dabs/shapes) into `dst`, blended premultiplied.
    fn stamps(&mut self, dst: &Target, pass: &Pass, insts: &[Inst]) {
        if insts.is_empty() { return; }
        let t_from_s = pass.s_from_t.inverse();
        let ms = pass.s_from_t.rows(0.0, pass.s_from_t.scale_factor() as f32);
        let mi = t_from_s.rows(0.0, 0.0);
        let cb: [[f32; 4]; 5] = [ms[0], ms[1], mi[0], mi[1], [pass.w as f32, pass.h as f32, 1.0 / pass.w as f32, 1.0 / pass.h as f32]];
        const CHUNK: usize = 16384;
        let bytes = insts.len().min(CHUNK) * size_of::<Inst>();
        if self.inst_cap < bytes {
            self.inst_cap = bytes.next_power_of_two().max(64 * 1024);
            let d = D3D11_BUFFER_DESC { ByteWidth: self.inst_cap as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            let mut b = None;
            unsafe { let _ = self.device.CreateBuffer(&d, None, Some(&mut b)); }
            self.inst = b;
        }
        let Some(vb) = self.inst.clone() else { return };
        unsafe {
            self.write_cb(&self.cb0, bytes_of(&cb));
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(std::slice::from_ref(&dst.rtv)), None);
            self.viewport(dst.w, dst.h);
            c.RSSetState(&self.rast);
            c.OMSetBlendState(&self.blend_premul, None, 0xffff_ffff);
            c.IASetInputLayout(&self.sh().stamp_layout);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            let stride = size_of::<Inst>() as u32;
            let offset = 0u32;
            c.IASetVertexBuffers(0, 1, Some(&Some(vb.clone())), Some(&stride), Some(&offset));
            c.VSSetShader(&self.sh().vs_stamp, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.cb0.clone())]));
            c.PSSetShader(&self.sh().ps_stamp, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.cb0.clone())]));
            for chunk in insts.chunks(CHUNK) {
                self.write_cb(&vb, bytes_of(chunk));
                c.DrawInstanced(4, chunk.len() as u32, 0, 0);
            }
            c.OMSetRenderTargets(None, None);
        }
    }

    fn clear(&self, t: &Target, v: [f32; 4]) {
        if let Some(rtv) = &t.rtv { unsafe { self.ctx.ClearRenderTargetView(rtv, &v); } }
    }

    fn lut(&mut self, id: u32, curves: &Curves) -> ID3D11ShaderResourceView {
        if curves.is_identity() { return self.identity_lut.clone(); }
        use std::hash::{Hash, Hasher};
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        for ch in [&curves.master, &curves.r, &curves.g, &curves.b] { for p in ch { p[0].to_bits().hash(&mut hs); p[1].to_bits().hash(&mut hs); } 0xffu8.hash(&mut hs); }
        let h = hs.finish();
        if let Some((hh, srv)) = self.luts.get(&id) { if *hh == h { return srv.clone(); } }
        let data: Vec<[u16; 4]> = color::curve_lut(&curves.master, [&curves.r, &curves.g, &curves.b]).into_iter().map(|v| v.map(to_half)).collect();
        match texture(&self.device, 256, 1, F16, bytes_of(&data), 256 * 8) {
            Ok((_, srv)) => { self.luts.insert(id, (h, srv.clone())); srv }
            Err(_) => self.identity_lut.clone(),
        }
    }

    fn image(&mut self, path: &str) -> Option<(ID3D11ShaderResourceView, u32, u32)> {
        if let Some(v) = self.images.get(path) { return v.clone(); }
        let r = crate::decode::decode(std::path::Path::new(path), 4096).ok().and_then(|d| {
            let (data, w, h) = d.px.into_bgra8()?; // raw files can't be placed (develop and export them first)
            let (rgba, w, h) = crate::decode::orient_rgba_keep_alpha(&data, w, h, d.orientation);
            texture(&self.device, w, h, DXGI_FORMAT_R8G8B8A8_UNORM, &rgba, w * 4).ok().map(|(_, s)| (s, w, h))
        });
        self.images.insert(path.to_string(), r.clone());
        r
    }

    /// The outline of a text layer (laid out once per text).
    fn text(&mut self, id: u32, t: &TextLayer) -> &mut TextCache {
        let of = TextLayer { size: 0.0, color: [0.0; 3], center: [0.0; 2], angle: 0.0, ..t.clone() };
        if self.texts.get(&id).is_none_or(|c| c.of != of) {
            let outline = crate::text::outline(t);
            let pic = self.texts.remove(&id).map(|c| c.pic).unwrap_or_default();
            self.texts.insert(id, TextCache { of: of.clone(), outline, px: 0.0, pic });
        }
        self.texts.get_mut(&id).expect("just inserted")
    }

    /// Size of a text layer's box in source pixels.
    pub fn text_size(&mut self, id: u32, t: &TextLayer) -> (f32, f32) { self.text(id, t).outline.as_ref().map(|o| o.extent(t.size)).unwrap_or_default() }

    /// The picture of a text layer, sharp enough for its size: (texture, its width in pixels).
    fn text_picture(&mut self, id: u32, t: &TextLayer) -> Option<(ID3D11ShaderResourceView, u32)> {
        let (device, ctx) = (self.device.clone(), self.ctx.clone());
        let c = self.text(id, t);
        let o = c.outline.as_ref()?;
        let px = o.raster_size(t.size);
        if c.px != px || c.pic.srv.is_none() {
            let (w, h, rows) = o.raster(px);
            let mips = 32 - w.max(h).leading_zeros();
            if !c.pic.ensure(&device, w, h, DXGI_FORMAT_R8_UNORM, mips) { return None; }
            unsafe {
                ctx.UpdateSubresource(c.pic.tex.as_ref()?, 0, None, rows.as_ptr() as *const _, w, 0);
                ctx.GenerateMips(c.pic.srv.as_ref()?);
            }
            c.px = px;
        }
        Some((c.pic.srv.clone()?, c.pic.w))
    }

    /// File names of the visible placed images that couldn't be loaded (moved, deleted, damaged).
    pub fn missing_images(&self, doc: &Doc) -> Vec<String> {
        doc.layers.iter().filter(|l| l.visible).filter_map(|l| match &l.kind {
            LayerKind::Image { path, .. } if matches!(self.images.get(path), Some(None)) => Some(std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone())),
            _ => None,
        }).collect()
    }

    /// Size of a placed image (loads it).
    pub fn image_size(&mut self, path: &str) -> Option<(u32, u32)> { self.image(path).map(|(_, w, h)| (w, h)) }

    // ------------------------------------------------------------------------------------------ constants

    /// Constant buffer for develop (`develop` = true) or an adjustment layer's tone.
    fn tone_cb(&self, dev: &Develop, tone: &Tone, pass: &Pass, develop: bool, retouch: bool) -> [[f32; 4]; 32] {
        let mut c = [[0f32; 4]; 32];
        let Some(src) = &self.source else { return c };
        let (sw, sh) = (src.w as f64, src.h as f64);
        let scale = pass.s_from_t.scale_factor().max(1e-6);
        let lod = (scale.log2()).max(0.0) as f32;
        let m = pass.s_from_t.rows(lod, scale as f32);
        c[0] = m[0];
        c[1] = m[1];
        c[2] = [sw as f32, sh as f32, 1.0 / sw as f32, 1.0 / sh as f32];
        // lens
        let mut abc = [0f32; 3];
        let mut tca = [1f32, 1.0];
        let manual = dev.lens.distortion * 0.15;
        if develop {
            if let Some(p) = lens_profile(&dev.lens, &src.meta) {
                let f = if dev.lens.focal > 0.0 { dev.lens.focal } else { src.meta.focal };
                let (a, t) = color::lens_at(p, f);
                abc = a;
                tca = t;
            }
            tca[0] *= 1.0 + dev.lens.ca * 0.002;
            tca[1] *= 1.0 - dev.lens.ca * 0.002;
        }
        let auto = if develop { color::lens_autoscale(abc, if develop { manual } else { 0.0 }, sw as f32, sh as f32) } else { 1.0 };
        c[3] = [sw as f32 * 0.5, sh as f32 * 0.5, sw.min(sh) as f32 * 0.5, auto];
        c[4] = [abc[0], abc[1], abc[2], if develop { dev.lens.vignetting * 0.5 } else { 0.0 }];
        c[5] = [tca[0], tca[1], if develop { manual } else { 0.0 }, if retouch { 1.0 } else { 0.0 }];
        // colour matrix: camera (or linear sRGB) -> linear sRGB, white balance and exposure folded in
        let ev = 2f64.powf(tone.exposure as f64);
        let mat = match (&src.cam, develop) {
            (Some(cam), true) => {
                let user = cam.mul_for(tone.temp as f64, tone.tint as f64);
                let ratio = [user[0] / cam.as_shot[0], user[1] / cam.as_shot[1], user[2] / cam.as_shot[2]];
                color::m3_mul(&cam.rgb_cam, &color::diag(ratio.map(|r| r * ev)))
            }
            _ => color::diag(color::relative_wb(tone.temp as f64, tone.tint as f64).map(|g| g * ev)),
        };
        for i in 0..3 { c[6 + i] = [mat[i][0] as f32, mat[i][1] as f32, mat[i][2] as f32, 0.0]; }
        let luma = [0.2126, 0.7152, 0.0722];
        let lrow: [f64; 3] = [0, 1, 2].map(|j| (0..3).map(|i| luma[i] * mat[i][j]).sum());
        let raw_look = develop && src.is_raw();
        c[9] = [lrow[0] as f32, lrow[1] as f32, lrow[2] as f32, if raw_look { 1.0 } else { 0.0 }];
        c[10] = [tone.shadows, tone.highlights, tone.whites, tone.blacks];
        c[11] = [tone.contrast, tone.vibrance, tone.saturation, if develop { dev.detail.clarity } else { 0.0 }];
        let longest = sw.max(sh);
        if develop {
            let d = &dev.detail;
            c[12] = [d.nr_luma, d.nr_chroma, d.sharpen, d.sharpen_radius.clamp(0.5, 3.0)];
            c[13] = [d.sharpen_masking, (longest / 48.0).log2().max(lod as f64) as f32, (longest / 280.0).log2().max(lod as f64) as f32, if raw_look { 0.12 } else { 0.0 }];
            let e = &dev.effects;
            c[14] = [e.vignette, e.vignette_mid.clamp(0.0, 0.99), e.vignette_round, e.grain];
            c[15] = [e.grain_size.max(1.0), pass.out.0 as f32, pass.out.1 as f32, if tone.curves.is_identity() { 0.0 } else { 1.0 }];
        } else {
            c[13] = [0.0, lod, lod, 0.0];
            c[15] = [1.0, pass.out.0 as f32, pass.out.1 as f32, if tone.curves.is_identity() { 0.0 } else { 1.0 }];
        }
        let o = pass.o_from_t.rows(0.0, 0.0);
        c[16] = o[0];
        c[17] = o[1];
        for k in 0..8 { c[18 + k] = [tone.hsl[k][0], tone.hsl[k][1], tone.hsl[k][2], 0.0]; }
        let hsl_on = tone.hsl.iter().flatten().any(|v| *v != 0.0);
        c[26] = [if develop { 1.0 } else { 0.0 }, if hsl_on { 1.0 } else { 0.0 }, 0.0, 0.0];
        c
    }

    // ------------------------------------------------------------------------------------------ render

    /// Develop + layers into `tg.comp`; returns which of the two holds the result.
    pub fn render(&mut self, doc: &Doc, pass: &Pass, tg: &mut Targets, solo_mask: Option<u32>) -> Option<usize> {
        let src_srv = self.source.as_ref()?.tex.srv.clone()?;
        let dev = &self.device.clone();
        for t in &mut tg.comp { if !t.ensure(dev, pass.w, pass.h, F16, 1) { return None; } }
        // clone / heal offset map
        let retouch = !doc.retouch.is_empty();
        if retouch {
            if !tg.retouch.ensure(dev, pass.w, pass.h, self.retouch_format, 1) { return None; }
            self.clear(&tg.retouch, [0.0; 4]);
            let mut insts = Vec::new();
            for r in &doc.retouch {
                let maxr = r.dabs.iter().map(|d| d[2]).fold(1.0f32, f32::max);
                let heal_lod = if r.heal { (maxr * 0.5).log2().clamp(1.0, 8.0) } else { 0.0 };
                for d in r.dabs.iter() {
                    insts.push(Inst { shape: [d[0], d[1], d[2], d[2]], prm: [0.0, 0.0, r.hardness, 0.0], col: [r.offset[0], r.offset[1], heal_lod, d[3]], cshape: [0.0; 4], cprm: [0.0, -1.0, 0.0, 0.0] });
                }
            }
            let rt = std::mem::take(&mut tg.retouch);
            self.stamps(&rt, pass, &insts);
            tg.retouch = rt;
        } else {
            tg.retouch.release();
        }
        // develop
        let cb = self.tone_cb(&doc.develop, &doc.develop.tone, pass, true, retouch);
        let lut = self.lut(0, &doc.develop.tone.curves);
        unsafe {
            self.write_cb(&self.cb0, bytes_of(&cb));
            self.full_pass(&tg.comp[0], &self.sh().ps_develop.clone(), &[Some(src_srv), tg.retouch.srv.clone(), Some(lut)], std::slice::from_ref(&self.cb0));
        }
        let mut cur = 0usize;
        self.texts.retain(|id, _| doc.layer(*id).is_some_and(|l| matches!(l.kind, LayerKind::Text(_))));
        // layers, bottom to top
        for layer in doc.layers.iter().filter(|l| l.visible) {
            let mask_on = match &layer.mask {
                Some(m) if m.enabled => {
                    if !tg.mask.ensure(dev, pass.w, pass.h, DXGI_FORMAT_R16_FLOAT, 1) { return None; }
                    self.clear(&tg.mask, [m.base; 4]);
                    let insts = ops_to_insts(&m.ops, true);
                    let mt = std::mem::take(&mut tg.mask);
                    self.stamps(&mt, pass, &insts);
                    tg.mask = mt;
                    true
                }
                _ => false,
            };
            let mut ly = [[0f32; 4]; 5];
            ly[0] = [0.0, layer.blend.index() as f32, layer.opacity.clamp(0.0, 1.0), if mask_on { 1.0 } else { 0.0 }];
            if solo_mask == Some(layer.id) && mask_on { ly[3][0] = 1.0; }
            if mask_on && layer.mask.as_ref().is_some_and(|m| m.inverted) { ly[3][1] = 1.0; }
            let mut layer_srv = None;
            match &layer.kind {
                LayerKind::Adjust(tone) => {
                    ly[0][0] = 2.0;
                    let cb = self.tone_cb(&doc.develop, tone, pass, false, false);
                    let lut = self.lut(layer.id, &tone.curves);
                    unsafe { self.write_cb(&self.cb0, bytes_of(&cb)); }
                    layer_srv = Some(lut); // bound at t2 below
                }
                LayerKind::Pixel(ops) => {
                    if !tg.paint.ensure(dev, pass.w, pass.h, F16, 1) { return None; }
                    self.clear(&tg.paint, [0.0; 4]);
                    let insts = ops_to_insts(ops, false);
                    let pt = std::mem::take(&mut tg.paint);
                    self.stamps(&pt, pass, &insts);
                    tg.paint = pt;
                }
                LayerKind::Image { path, center, width, angle } => {
                    ly[0][0] = 1.0;
                    let Some((srv, iw, ih)) = self.image(path) else { continue };
                    let height = *width as f64 * ih as f64 / iw as f64;
                    // image uv <- S px <- T px
                    let uv_from_s = Aff::translate(0.5, 0.5)
                        .then_after(&Aff::scale(1.0 / *width as f64, 1.0 / height))
                        .then_after(&Aff::rotate(-*angle as f64))
                        .then_after(&Aff::translate(-center[0] as f64, -center[1] as f64));
                    let r = uv_from_s.then_after(&pass.s_from_t).rows(0.0, 0.0);
                    ly[1] = r[0];
                    ly[2] = r[1];
                    layer_srv = Some(srv);
                }
                LayerKind::Text(t) => {
                    ly[0][0] = 3.0;
                    let (w, h) = self.text_size(layer.id, t);
                    if t.text.trim().is_empty() || w <= 0.0 || h <= 0.0 { continue; }
                    let Some((srv, pw)) = self.text_picture(layer.id, t) else { continue };
                    // text stays readable on a mirrored photo
                    let mirror = if pass.s_from_t.mirrored() { -1.0 } else { 1.0 };
                    let uv_from_s = Aff::translate(0.5, 0.5)
                        .then_after(&Aff::scale(mirror / w as f64, 1.0 / h as f64))
                        .then_after(&Aff::rotate(-t.angle as f64))
                        .then_after(&Aff::translate(-t.center[0] as f64, -t.center[1] as f64));
                    let r = uv_from_s.then_after(&pass.s_from_t).rows(0.0, 0.0);
                    ly[1] = r[0];
                    ly[2] = r[1];
                    // picture pixels per target pixel
                    ly[3][2] = (pw as f64 / w as f64 * pass.s_from_t.scale_factor()).log2().max(0.0) as f32;
                    ly[4] = [t.color[0], t.color[1], t.color[2], 1.0];
                    layer_srv = Some(srv);
                }
            }
            let next = 1 - cur;
            unsafe {
                self.write_cb(&self.cb1, bytes_of(&ly));
                let (t2, t4) = match &layer.kind {
                    LayerKind::Adjust(_) => (layer_srv, None),
                    LayerKind::Pixel(_) => (None, tg.paint.srv.clone()),
                    LayerKind::Image { .. } | LayerKind::Text(_) => (None, layer_srv),
                };
                let srvs = [None, None, t2, tg.comp[cur].srv.clone(), t4, if mask_on { tg.mask.srv.clone() } else { None }];
                self.full_pass(&tg.comp[next], &self.sh().ps_layer.clone(), &srvs, &[self.cb0.clone(), self.cb1.clone()]);
            }
            cur = next;
        }
        Some(cur)
    }

    /// Develop with default settings (for the before/after view) into `tg.before`.
    pub fn render_before(&mut self, doc: &Doc, neutral: &Develop, pass: &Pass, tg: &mut Targets) {
        let Some(src) = self.source.as_ref().and_then(|s| s.tex.srv.clone()) else { return };
        if !tg.before.ensure(&self.device, pass.w, pass.h, F16, 1) { return; }
        let mut d = neutral.clone();
        // same geometry and lens correction, so both halves line up
        d.geom = doc.develop.geom.clone();
        d.lens = doc.develop.lens.clone();
        let cb = self.tone_cb(&d, &d.tone, pass, true, false);
        unsafe {
            self.write_cb(&self.cb0, bytes_of(&cb));
            self.full_pass(&tg.before, &self.sh().ps_develop.clone(), &[Some(src), None, Some(self.identity_lut.clone())], std::slice::from_ref(&self.cb0));
        }
    }

    /// Composite -> display/export target. `split`: before/after divider in T px.
    pub fn output(&mut self, tg: &mut Targets, comp: usize, format: DXGI_FORMAT, split: Option<f32>, clip_warn: bool, dither: bool) -> bool {
        let (w, h) = (tg.comp[comp].w, tg.comp[comp].h);
        if !tg.out.ensure(&self.device, w, h, format, 1) { return false; }
        let cb = [[split.unwrap_or(-1.0), if clip_warn { 1.0 } else { 0.0 }, if dither { 1.0 } else { 0.0 }, 0.0]];
        let before = if split.is_some() { tg.before.srv.clone() } else { None };
        unsafe {
            self.write_cb(&self.cb0, bytes_of(&cb));
            self.full_pass(&tg.out, &self.sh().ps_output.clone(), &[tg.comp[comp].srv.clone(), before], std::slice::from_ref(&self.cb0));
        }
        true
    }

    /// Read one source pixel (averaged over a few pixels via the mip chain) for the white-balance picker.
    pub fn sample_source(&self, x: f64, y: f64) -> Option<[f64; 3]> {
        let src = self.source.as_ref()?;
        let tex = src.tex.tex.as_ref()?;
        let lvl = 2u32.min(src.tex.mips - 1);
        let (lw, lh) = ((src.w >> lvl).max(1), (src.h >> lvl).max(1));
        let (px, py) = (((x / src.w as f64) * lw as f64) as u32, ((y / src.h as f64) * lh as f64) as u32);
        if px >= lw || py >= lh { return None; }
        let d = D3D11_TEXTURE2D_DESC { Width: 1, Height: 1, MipLevels: 1, ArraySize: 1, Format: F16, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        unsafe {
            let mut st = None;
            self.device.CreateTexture2D(&d, None, Some(&mut st)).ok()?;
            let st: ID3D11Texture2D = st?;
            let b = D3D11_BOX { left: px, top: py, front: 0, right: px + 1, bottom: py + 1, back: 1 };
            self.ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, tex, lvl, Some(&b));
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            let h = std::slice::from_raw_parts(m.pData as *const u16, 4);
            let v = [half(h[0]) as f64, half(h[1]) as f64, half(h[2]) as f64];
            self.ctx.Unmap(&st, 0);
            Some(v)
        }
    }

    /// Copy a target into a CPU-readable staging texture (the caller maps it later).
    pub fn staging_copy(&self, t: &Target, staging: &mut Option<(ID3D11Texture2D, u32, u32)>) -> bool {
        let Some(tex) = &t.tex else { return false };
        if staging.as_ref().is_none_or(|s| s.1 != t.w || s.2 != t.h) {
            let d = D3D11_TEXTURE2D_DESC { Width: t.w, Height: t.h, MipLevels: 1, ArraySize: 1, Format: t.format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
            let mut st = None;
            unsafe { if self.device.CreateTexture2D(&d, None, Some(&mut st)).is_err() { return false; } }
            *staging = st.map(|s| (s, t.w, t.h));
        }
        let Some((st, ..)) = staging else { return false };
        unsafe { self.ctx.CopyResource(&*st, tex); }
        true
    }

    /// Map a staging texture; `wait` = false returns None while the GPU is still busy.
    pub fn read_staging(&self, st: &ID3D11Texture2D, wait: bool, f: &mut dyn FnMut(*const u8, usize)) -> bool {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            let flags = if wait { 0 } else { D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32 };
            if self.ctx.Map(st, 0, D3D11_MAP_READ, flags, Some(&mut m)).is_err() { return false; }
            f(m.pData as *const u8, m.RowPitch as usize);
            self.ctx.Unmap(st, 0);
            true
        }
    }

    pub fn source_bytes(&self) -> u64 { self.source.as_ref().map(|s| s.tex.bytes()).unwrap_or(0) }

    pub fn forget_images(&mut self) { self.images.clear(); self.texts.clear(); }
}

/// The lens profile to use: chosen, or automatic from the Samsung lens id / lens name.
pub fn lens_profile(l: &Lens, meta: &crate::decode::Meta) -> Option<&'static color::LensProfile> {
    match l.profile {
        p if p > 0 => color::LENSES.get(p as usize - 1),
        -1 => {
            if let Some(id) = meta.lens_type { if let Some(p) = color::LENSES.iter().find(|p| p.samsung_ids.contains(&id)) { return Some(p); } }
            let name = meta.lens.to_lowercase();
            if name.is_empty() { return None; }
            color::LENSES.iter().find(|p| {
                let key: String = p.name.to_lowercase().split_whitespace().nth(2).unwrap_or("").to_string(); // e.g. "16-50mm"
                !key.is_empty() && name.contains(key.trim_end_matches("mm"))
            })
        }
        _ => None,
    }
}

fn shape_inst(s: &Shape) -> ([f32; 4], [f32; 4]) {
    ([s.center[0], s.center[1], s.half[0], s.half[1]],
     [s.angle, if s.kind == ShapeKind::Ellipse { 1.0 } else { 2.0 }, s.feather, if s.invert { 1.0 } else { 0.0 }])
}

/// Paint/mask operations -> stamp instances (mask: colour.r is the value).
fn ops_to_insts(ops: &[Op], mask: bool) -> Vec<Inst> {
    let mut v = Vec::new();
    for op in ops {
        let col = if op.erase { [0.0, 0.0, 0.0] } else if mask { [op.color[0]; 3] } else { [op.color[0], op.color[1], op.color[2]] };
        let (cshape, cprm) = match &op.clip { Some(c) => shape_inst(c), None => ([0.0; 4], [0.0, -1.0, 0.0, 0.0]) };
        match &op.geom {
            Geom::Dabs(d) => for d in d.iter() {
                v.push(Inst { shape: [d[0], d[1], d[2], d[2]], prm: [0.0, 0.0, op.hardness, 0.0], col: [col[0], col[1], col[2], d[3] * op.color[3]], cshape, cprm });
            },
            Geom::Shape(s) => {
                let (shape, prm) = shape_inst(s);
                v.push(Inst { shape, prm, col: [col[0], col[1], col[2], op.color[3]], cshape, cprm });
            }
            Geom::Linear { a, b } => v.push(Inst { shape: [a[0], a[1], b[0], b[1]], prm: [0.0, 3.0, 0.0, 0.0], col: [col[0], col[1], col[2], op.color[3]], cshape, cprm }),
        }
    }
    v
}

pub fn bytes_of<T: Copy>(v: &[T]) -> &[u8] { unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) } }

/// f32 -> IEEE half (round to nearest; fine for LUT values).
pub fn to_half(f: f32) -> u16 {
    let b = f.to_bits();
    let s = ((b >> 16) & 0x8000) as u16;
    let e = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let m = b & 0x7f_ffff;
    if e <= 0 { return s; }
    if e >= 31 { return s | 0x7c00; }
    let h = s | ((e as u16) << 10) | ((m >> 13) as u16);
    if m & 0x1000 != 0 { h + 1 } else { h }
}

/// IEEE half -> f32.
pub fn half(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    s * match e {
        0 => m * 2f32.powi(-24),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}
