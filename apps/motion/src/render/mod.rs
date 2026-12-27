//! GPU compositor: renders one frame of a composition, After Effects order per layer:
//! source (quad / Direct2D vectors / nested comp) → masks → effects → track matte → blend.
//! Every layer is rendered into a composition-sized texture from a reusable pool, so effects
//! never clip at layer bounds and nothing is allocated per frame once the pool is warm.

pub mod cache;
pub mod d2d;

use std::collections::HashMap;
use std::mem::size_of;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT};

use galaxy_gfx::{RenderTarget, compile};
use crate::media::decoder::DecoderPool;
use crate::media::{Kind, Media};
use crate::model::*;

const SHADERS: &str = include_str!("shaders.hlsl");
const GL_VS: &str = "struct VO { float2 uv : LOC0; float4 pos : SV_Position; };\nVO vs(uint id : SV_VertexID) { VO o; float2 p = float2((id << 1) & 2, id & 2); o.uv = float2(p.x, 1.0 - p.y); o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o; }\n";
const GL_CB_SIZE: usize = 512;
/// Nested compositions deeper than this are not drawn (guards against runaway recursion).
const MAX_DEPTH: u32 = 8;

type Cb = [V4; 16];

/// What one render needs from the app.
pub struct Frame<'a> {
    pub proj: &'a Project,
    pub media: &'a Media,
    /// Exact frames, separate decoders (render queue).
    pub export: bool,
    /// The user is scrubbing: video may show the nearest keyframe for speed.
    pub scrub: bool,
    /// Transparent background (PNG with alpha, transparency grid).
    pub transparent: bool,
    /// Draw the transparency checkerboard under the frame (viewer only).
    pub checker: bool,
    /// Region of interest in composition pixels (viewer only).
    pub roi: Option<[f32; 4]>,
}

/// How layer pixels are drawn: a rectangle of a picture or a colour, or Direct2D.
enum Src { Picture { srv: ID3D11ShaderResourceView, uv: [f32; 4], rot: u32, opaque: bool, size: [f32; 2] }, Color(V4, [f32; 2]), Vector }

struct Slot { rt: RenderTarget, float: bool, busy: bool, bmp: Option<ID2D1Bitmap1>, idle: u32 }

pub struct Compositor {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    d2d: Option<d2d::D2d>,
    vs_full: ID3D11VertexShader,
    vs_quad: ID3D11VertexShader,
    ps_tex: ID3D11PixelShader,
    ps_solid: ID3D11PixelShader,
    ps_copy: ID3D11PixelShader,
    ps_blend: ID3D11PixelShader,
    ps_matte: ID3D11PixelShader,
    ps_maskmix: ID3D11PixelShader,
    ps_adjmix: ID3D11PixelShader,
    ps_fx: ID3D11PixelShader,
    cb: ID3D11Buffer,
    smp: ID3D11SamplerState,
    blend_off: ID3D11BlendState,
    blend_premul: ID3D11BlendState,
    /// Adds the drawn pixels to what is there: motion blur.
    blend_add: ID3D11BlendState,
    rast: ID3D11RasterizerState,
    pool: Vec<Slot>,
    vs_gl: ID3D11VertexShader,
    gl_cb: ID3D11Buffer,
    gl_ps: HashMap<String, Option<(ID3D11PixelShader, galaxy_transitions::Meta)>>,
    /// Text layer bounds in layer space, measured while drawing (for the viewer's handles).
    pub text_bounds: HashMap<u64, [f32; 4]>,
    /// Scissor for top-level targets (region of interest) and the size it applies to.
    roi: Option<(RECT, (u32, u32))>,
    transparent: bool,
    /// Which pre-comp layers lead to the composition being drawn (0 = the top level).
    path: u64,
}

/// Mix the id of a pre-comp layer into the path of nested compositions.
fn nest(path: u64, layer: u64) -> u64 { (path ^ layer).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29) }

/// Decoder of a video layer in the composition at `path`.
fn slot(path: u64, layer: u64, export: bool) -> i64 { ((nest(path, layer) << 1) | export as u64) as i64 }

fn premul(c: V4) -> [f32; 4] { [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]] }

impl Compositor {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self, String> {
        let e = |r: windows::core::Result<()>| r.map_err(|e| e.to_string());
        unsafe {
            let vs = |name: &str| -> Result<ID3D11VertexShader, String> {
                let b = compile(SHADERS, name, "vs_4_0")?;
                let mut s = None;
                device.CreateVertexShader(&b, None, Some(&mut s)).map_err(|e| e.to_string())?;
                Ok(s.unwrap())
            };
            let ps = |name: &str| -> Result<ID3D11PixelShader, String> {
                let b = compile(SHADERS, name, "ps_4_0")?;
                let mut s = None;
                device.CreatePixelShader(&b, None, Some(&mut s)).map_err(|e| e.to_string())?;
                Ok(s.unwrap())
            };
            let cbuf = |bytes: usize| -> Result<ID3D11Buffer, String> {
                let d = D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
                let mut b = None;
                device.CreateBuffer(&d, None, Some(&mut b)).map_err(|e| e.to_string())?;
                Ok(b.unwrap())
            };
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            let mut smp = None;
            e(device.CreateSamplerState(&sd, Some(&mut smp)))?;
            let mut bl = D3D11_BLEND_DESC::default();
            bl.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let mut blend_off = None;
            e(device.CreateBlendState(&bl, Some(&mut blend_off)))?;
            let rt = &mut bl.RenderTarget[0];
            rt.BlendEnable = true.into();
            rt.SrcBlend = D3D11_BLEND_ONE;
            rt.DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
            rt.BlendOp = D3D11_BLEND_OP_ADD;
            rt.SrcBlendAlpha = D3D11_BLEND_ONE;
            rt.DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
            rt.BlendOpAlpha = D3D11_BLEND_OP_ADD;
            let mut blend_premul = None;
            e(device.CreateBlendState(&bl, Some(&mut blend_premul)))?;
            let rt = &mut bl.RenderTarget[0];
            (rt.SrcBlend, rt.DestBlend, rt.SrcBlendAlpha, rt.DestBlendAlpha) = (D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_ONE);
            let mut blend_add = None;
            e(device.CreateBlendState(&bl, Some(&mut blend_add)))?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ScissorEnable: true.into(), ..Default::default() };
            let mut rast = None;
            e(device.CreateRasterizerState(&rd, Some(&mut rast)))?;
            let vg = compile(GL_VS, "vs", "vs_5_0")?;
            let mut vs_gl = None;
            e(device.CreateVertexShader(&vg, None, Some(&mut vs_gl)))?;
            let d2d = match d2d::D2d::new(device) {
                Ok(d) => Some(d),
                Err(err) => { crate::media::log(&format!("Direct2D unavailable: {err}")); None }
            };
            Ok(Compositor {
                device: device.clone(), ctx: ctx.clone(), d2d,
                vs_full: vs("vs_full")?, vs_quad: vs("vs_quad")?,
                ps_tex: ps("ps_tex")?, ps_solid: ps("ps_solid")?, ps_copy: ps("ps_copy")?, ps_blend: ps("ps_blend")?,
                ps_matte: ps("ps_matte")?, ps_maskmix: ps("ps_maskmix")?, ps_adjmix: ps("ps_adjmix")?, ps_fx: ps("ps_fx")?,
                cb: cbuf(size_of::<Cb>())?, smp: smp.unwrap(), blend_off: blend_off.unwrap(), blend_premul: blend_premul.unwrap(), blend_add: blend_add.unwrap(), rast: rast.unwrap(),
                pool: Vec::new(), vs_gl: vs_gl.unwrap(), gl_cb: cbuf(GL_CB_SIZE)?, gl_ps: HashMap::new(),
                text_bounds: HashMap::new(), roi: None, transparent: false, path: 0,
            })
        }
    }

    pub fn fonts(&self) -> Vec<String> { self.d2d.as_ref().map(|d| d.font_families()).unwrap_or_default() }

    // ------------------------------------------------------------------ texture pool
    fn acquire(&mut self, w: u32, h: u32) -> usize { self.acquire_as(w, h, false) }

    /// `float`: 16 bits a channel, for adding up many faint pictures without rounding steps.
    fn acquire_as(&mut self, w: u32, h: u32, float: bool) -> usize {
        if let Some(i) = self.pool.iter().position(|s| !s.busy && s.float == float && s.rt.w == w && s.rt.h == h) {
            self.pool[i].busy = true;
            self.pool[i].idle = 0;
            return i;
        }
        let mut rt = RenderTarget::default();
        rt.ensure_as(&self.device, w, h, if float { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_B8G8R8A8_UNORM });
        self.pool.push(Slot { rt, float, busy: true, bmp: None, idle: 0 });
        self.pool.len() - 1
    }
    fn release(&mut self, i: usize) { if let Some(s) = self.pool.get_mut(i) { s.busy = false; } }
    fn size(&self, i: usize) -> (u32, u32) { (self.pool[i].rt.w, self.pool[i].rt.h) }

    /// Free textures nobody used for a while (sizes change with zoom/resolution).
    fn trim_pool(&mut self) {
        if self.pool.iter().any(|s| s.busy) { return; }
        for s in &mut self.pool { s.idle += 1; }
        self.pool.retain(|s| s.idle < 120 && s.rt.tex.is_some());
    }

    /// Drop every pooled texture (e.g. when the window goes to the background).
    pub fn free_memory(&mut self) { if !self.pool.iter().any(|s| s.busy) { self.pool.clear(); } }

    fn clear(&self, i: usize, c: [f32; 4]) {
        if let Some(r) = &self.pool[i].rt.rtv { unsafe { self.ctx.ClearRenderTargetView(r, &c) } }
    }

    // ------------------------------------------------------------------ pipeline helpers
    fn restore(&self) {
        unsafe {
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.ctx.IASetInputLayout(None);
            self.ctx.RSSetState(&self.rast);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            self.ctx.OMSetDepthStencilState(None, 0);
        }
    }

    fn set_cb(&self, cb: &Cb) {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(cb.as_ptr() as *const u8, m.pData as *mut u8, size_of::<Cb>());
                self.ctx.Unmap(&self.cb, 0);
            }
        }
    }

    fn bind_rtv(&self, rtv: &ID3D11RenderTargetView, w: u32, h: u32) {
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None, None]));
            self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
            // the region of interest only applies to targets of the top-level composition's size
            let r = match self.roi { Some((r, sz)) if sz == (w, h) => r, _ => RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 } };
            self.ctx.RSSetScissorRects(Some(&[r]));
        }
    }

    fn bind(&self, i: usize) {
        let s = &self.pool[i].rt;
        if let Some(r) = &s.rtv { self.bind_rtv(r, s.w, s.h); }
    }

    fn srvs(&self, srcs: &[usize]) -> Vec<Option<ID3D11ShaderResourceView>> { srcs.iter().map(|&i| self.pool[i].rt.srv.clone()).collect() }

    /// Full-frame pass into `dst` reading `srcs` (t0, t1, …).
    fn pass(&self, ps: &ID3D11PixelShader, dst: usize, srcs: &[usize], cb: &Cb, blend: bool) {
        self.pass_as(ps, dst, srcs, cb, if blend { &self.blend_premul } else { &self.blend_off });
    }

    fn pass_as(&self, ps: &ID3D11PixelShader, dst: usize, srcs: &[usize], cb: &Cb, blend: &ID3D11BlendState) {
        let views = self.srvs(srcs);
        self.bind(dst);
        self.set_cb(cb);
        unsafe {
            self.ctx.VSSetShader(&self.vs_full, None);
            self.ctx.PSSetShader(ps, None);
            self.ctx.PSSetShaderResources(0, Some(&views));
            self.ctx.OMSetBlendState(blend, None, 0xffff_ffff);
            self.ctx.Draw(3, 0);
        }
    }

    /// Effect pass: a fresh target the size of `srcs[0]`.
    fn fx_pass(&mut self, srcs: &[usize], cb: &Cb) -> usize {
        let (w, h) = self.size(srcs[0]);
        let dst = self.acquire(w, h);
        self.clear(dst, [0.0; 4]);
        let ps = self.ps_fx.clone();
        self.pass(&ps, dst, srcs, cb, false);
        dst
    }

    /// Draw a layer-space rectangle through transform `m` (layer → target pixels), either a
    /// texture or a flat colour, with antialiased edges.
    /// `add`: add it to what is there (one step of motion blur) instead of drawing over it.
    fn quad(&self, dst: usize, m: &Affine, rect: [f32; 4], src: Option<(&ID3D11ShaderResourceView, [f32; 4], u32, bool)>, color: V4, add: bool) {
        let (w, h) = self.size(dst);
        let e = 1.0 / m.mean_scale().max(1e-4);
        let mut cb: Cb = [[0.0; 4]; 16];
        cb[0] = [m.a, m.b, m.c, m.d];
        cb[1] = [m.tx, m.ty, w as f32, h as f32];
        cb[2] = [rect[0] - e, rect[1] - e, rect[2] + e, rect[3] + e];
        cb[6] = rect;
        cb[5] = color;
        let ps = match src {
            Some((_, uv, rot, opaque)) => { cb[3] = uv; cb[4] = [rot as f32, opaque as i32 as f32, 0.0, 0.0]; &self.ps_tex }
            None => &self.ps_solid,
        };
        self.bind(dst);
        self.set_cb(&cb);
        unsafe {
            self.ctx.VSSetShader(&self.vs_quad, None);
            self.ctx.PSSetShader(ps, None);
            if let Some((srv, ..)) = src { self.ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())])); }
            self.ctx.OMSetBlendState(if add { &self.blend_add } else { &self.blend_premul }, None, 0xffff_ffff);
            self.ctx.Draw(4, 0);
        }
    }

    /// Run Direct2D drawing into pool texture `dst`.
    fn d2d_draw<R>(&mut self, dst: usize, f: impl FnOnce(&d2d::D2d) -> R) -> Option<R> {
        let d = self.d2d.as_ref()?;
        if self.pool[dst].bmp.is_none() {
            let tex = self.pool[dst].rt.tex.clone()?;
            self.pool[dst].bmp = d.target(&tex);
        }
        let bmp = self.pool[dst].bmp.clone()?;
        unsafe { self.ctx.OMSetRenderTargets(None, None); }
        d.begin(&bmp);
        let r = f(d);
        d.end();
        self.restore();
        Some(r)
    }

    // ------------------------------------------------------------------ frame
    /// Render composition `comp` at time `t` into `out` (its size sets the resolution).
    pub fn render(&mut self, f: &Frame, dec: &mut DecoderPool, comp: &Comp, t: f64, out: &RenderTarget) {
        let Some(out_rtv) = out.rtv.clone() else { return };
        let s = out.w as f32 / comp.w.max(1) as f32;
        let (w, h) = (out.w, out.h);
        self.roi = f.roi.map(|r| {
            let rect = RECT {
                left: (r[0].min(r[2]) * s).floor().max(0.0) as i32, top: (r[1].min(r[3]) * s).floor().max(0.0) as i32,
                right: (r[0].max(r[2]) * s).ceil().min(w as f32) as i32, bottom: (r[1].max(r[3]) * s).ceil().min(h as f32) as i32,
            };
            (rect, (w, h))
        });
        self.transparent = f.transparent || f.checker;
        self.restore();
        let acc = self.comp(f, dec, comp, t, s, 0);
        unsafe { self.ctx.ClearRenderTargetView(&out_rtv, &[0.06, 0.06, 0.07, 1.0]); }
        let mut cb: Cb = [[0.0; 4]; 16];
        let ps = if f.checker {
            cb[8] = [110.0, w as f32, h as f32, 0.0];
            cb[11] = [10.0, 0.0, 0.0, 0.0];
            self.ps_fx.clone()
        } else {
            cb[0] = [1.0, 0.0, 0.0, 0.0];
            self.ps_copy.clone()
        };
        let views = self.srvs(&[acc]);
        self.bind_rtv(&out_rtv, w, h);
        self.set_cb(&cb);
        unsafe {
            self.ctx.VSSetShader(&self.vs_full, None);
            self.ctx.PSSetShader(&ps, None);
            self.ctx.PSSetShaderResources(0, Some(&views));
            self.ctx.OMSetBlendState(&self.blend_off, None, 0xffff_ffff);
            self.ctx.Draw(3, 0);
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None, None]));
            self.ctx.OMSetRenderTargets(None, None);
        }
        self.release(acc);
        self.roi = None;
        self.trim_pool();
    }

    fn comp_size(comp: &Comp, s: f32) -> (u32, u32) {
        (((comp.w as f32 * s).round() as u32).max(1), ((comp.h as f32 * s).round() as u32).max(1))
    }

    /// Composite every layer of `comp` at composition time `t`; returns a pool index.
    fn comp(&mut self, f: &Frame, dec: &mut DecoderPool, comp: &Comp, t: f64, s: f32, depth: u32) -> usize {
        let (w, h) = Self::comp_size(comp, s);
        let mut acc = self.acquire(w, h);
        // nested compositions are transparent (like AE); the top level shows its background colour
        let bg = if depth > 0 || self.transparent { [0.0; 4] } else { premul(comp.bg) };
        self.clear(acc, bg);
        let n = comp.layers.len();
        let solo = comp.layers.iter().any(|l| l.solo && l.visible);
        for i in (0..n).rev() {
            let l = &comp.layers[i];
            // a layer used as the track matte of the layer below is never drawn itself
            if i + 1 < n && comp.layers[i + 1].matte != Matte::None { continue; }
            if !l.visible || (solo && !l.solo) || !l.active(t) { continue; }
            let lt = t - l.start;
            let op = (l.tf.opacity.at1(lt) / 100.0).clamp(0.0, 1.0);
            if op <= 0.0 { continue; }
            match l.kind {
                LayerKind::Null => continue,
                LayerKind::Adjustment { .. } => { acc = self.adjustment(comp, l, t, s, acc, op); continue; }
                _ => {}
            }
            let Some(mut lay) = self.layer_tex(f, dec, comp, l, t, s, depth) else { continue };
            if l.matte != Matte::None {
                let inverted = matches!(l.matte, Matte::AlphaInverted | Matte::LumaInverted);
                let matte = if i > 0 && comp.layers[i - 1].active(t) { self.layer_tex(f, dec, comp, &comp.layers[i - 1], t, s, depth) } else { None };
                match matte {
                    Some(mut mt) => {
                        let ml = &comp.layers[i - 1];
                        let mop = (ml.tf.opacity.at1(t - ml.start) / 100.0).clamp(0.0, 1.0);
                        if mop < 1.0 {
                            let mut cb: Cb = [[0.0; 4]; 16];
                            cb[0][0] = mop;
                            let (mw, mh) = self.size(mt);
                            let c = self.acquire(mw, mh);
                            self.clear(c, [0.0; 4]);
                            let ps = self.ps_copy.clone();
                            self.pass(&ps, c, &[mt], &cb, false);
                            self.release(mt);
                            mt = c;
                        }
                        let mode = match l.matte { Matte::Alpha => 1.0, Matte::AlphaInverted => 2.0, Matte::Luma => 3.0, _ => 4.0 };
                        let out = self.acquire(w, h);
                        self.clear(out, [0.0; 4]);
                        let mut cb: Cb = [[0.0; 4]; 16];
                        cb[0][0] = mode;
                        let ps = self.ps_matte.clone();
                        self.pass(&ps, out, &[lay, mt], &cb, false);
                        self.release(lay);
                        self.release(mt);
                        lay = out;
                    }
                    // no matte pixels: an inverted matte shows everything, a normal one nothing
                    None if inverted => {}
                    None => { self.release(lay); continue; }
                }
            }
            // GL transition from the layers below into this layer at its in point
            if let Some(tr) = &l.transition {
                let p = ((t - l.in_pt) / tr.dur.max(0.01) as f64) as f32;
                if (0.0..1.0).contains(&p) {
                    let from = self.acquire(w, h);
                    self.clear(from, [0.0; 4]);
                    let mut cb: Cb = [[0.0; 4]; 16];
                    cb[0][0] = 1.0;
                    let ps = self.ps_copy.clone();
                    self.pass(&ps, from, &[acc], &cb, false);
                    acc = self.composite(acc, lay, l.blend, op);
                    self.release(lay);
                    if let Some(o) = self.gl_pass(&tr.name, from, acc, p, w as f32 / h as f32) {
                        self.release(acc);
                        acc = o;
                    }
                    self.release(from);
                    continue;
                }
            }
            acc = self.composite(acc, lay, l.blend, op);
            self.release(lay);
        }
        acc
    }

    /// Blend layer `lay` onto `acc`; returns the (possibly new) accumulation index.
    fn composite(&mut self, acc: usize, lay: usize, blend: Blend, op: f32) -> usize {
        let mut cb: Cb = [[0.0; 4]; 16];
        if blend == Blend::Normal {
            cb[0][0] = op;
            let ps = self.ps_copy.clone();
            self.pass(&ps, acc, &[lay], &cb, true);
            return acc;
        }
        let (w, h) = self.size(acc);
        let out = self.acquire(w, h);
        self.clear(out, [0.0; 4]);
        cb[0] = [blend.shader_id(), op, 0.0, 0.0];
        let ps = self.ps_blend.clone();
        self.pass(&ps, out, &[lay, acc], &cb, false);
        self.release(acc);
        out
    }

    /// Render one layer's pixels (source, masks, effects) into a composition-sized texture.
    #[allow(clippy::too_many_arguments)]
    fn layer_tex(&mut self, f: &Frame, dec: &mut DecoderPool, comp: &Comp, l: &Layer, t: f64, s: f32, depth: u32) -> Option<usize> {
        let (w, h) = Self::comp_size(comp, s);
        let m = Affine::scale(s, s).mul(&comp.world(l.id, t));
        let lt = t - l.start;
        // a nested composition is drawn once, however often its picture is then used
        let mut inner_tex = None;
        let src = match &l.kind {
            LayerKind::Solid { color, w: sw, h: sh } => Src::Color(color.at(lt), [*sw as f32, *sh as f32]),
            LayerKind::Footage { id } => {
                let ft = f.media.get(*id).filter(|ft| ft.ready)?;
                let size = [ft.w as f32, ft.h as f32];
                match ft.kind {
                    Kind::Sound => return None, // nothing to see
                    Kind::Image => Src::Picture { srv: ft.image.as_ref()?.srv.clone(), uv: [0.0, 0.0, 1.0, 1.0], rot: 0, opaque: false, size },
                    Kind::Video => {
                        let st = lt.clamp(0.0, (ft.duration - 0.5 / ft.fps.max(1.0)).max(0.0));
                        // a decoder of its own for every place the layer appears in (a pre-comp can be
                        // used twice, showing different times) and for the render queue
                        let slot = slot(self.path, l.id, f.export);
                        let fr = dec.frame(slot, *id as usize, &ft.path, (ft.fps, ft.wrong_rate), st - ft.shift, f.scrub && !f.export)?;
                        Src::Picture { srv: fr.srv.clone(), uv: [0.0, 0.0, fr.uv[0], fr.uv[1]], rot: ft.rotation, opaque: true, size }
                    }
                }
            }
            LayerKind::Precomp { comp: cid } => {
                let inner = f.proj.comp(*cid).filter(|inner| depth < MAX_DEPTH && inner.id != comp.id)?;
                let path = self.path;
                self.path = nest(path, l.id);
                let it = self.comp(f, dec, inner, lt, s, depth + 1);
                self.path = path;
                let Some(srv) = self.pool[it].rt.srv.clone() else { self.release(it); return None };
                inner_tex = Some(it);
                Src::Picture { srv, uv: [0.0, 0.0, 1.0, 1.0], rot: 0, opaque: false, size: [inner.w as f32, inner.h as f32] }
            }
            LayerKind::Shape(_) | LayerKind::Text(_) if self.d2d.is_some() => Src::Vector,
            _ => return None,
        };
        // fast enough while editing, as smooth as the way needs in the render queue
        let (step, max) = if f.export { (1.0, 64) } else { (1.5, 16) };
        let mut cur = match comp.blur_steps(l, t, s, self.outline(l, &src, lt), step, max) {
            None => {
                let dst = self.acquire(w, h);
                self.clear(dst, [0.0; 4]);
                self.draw_src(dst, l, &src, &m, lt, false);
                self.apply_masks(dst, l, &m, lt)
            }
            Some(steps) => self.blurred(l, &src, &steps, (w, h)),
        };
        if let Some(it) = inner_tex { self.release(it); }
        for e in l.fx.iter().filter(|e| e.on) { cur = self.apply_fx(cur, e, lt, t, s, comp.fps); }
        Some(cur)
    }

    /// Rectangle around the layer's pixels in layer space (for text roughly, until it was drawn once).
    fn outline(&self, l: &Layer, src: &Src, lt: f64) -> [f32; 4] {
        match (src, &l.kind) {
            (Src::Picture { size, .. } | Src::Color(_, size), _) => [0.0, 0.0, size[0], size[1]],
            (Src::Vector, LayerKind::Shape(sd)) => { let s = sd.size.at2(lt); [-s[0] * 0.5, -s[1] * 0.5, s[0] * 0.5, s[1] * 0.5] }
            (Src::Vector, LayerKind::Text(td)) => self.text_bounds.get(&l.id).copied().unwrap_or_else(|| {
                let s = td.size.at1(lt);
                let w = td.text.chars().count() as f32 * s * 0.5;
                [-w, -s, w, s]
            }),
            _ => [0.0; 4],
        }
    }

    /// Draw a layer's source through `m`. `lt`: layer time (shapes and text can change by themselves).
    fn draw_src(&mut self, dst: usize, l: &Layer, src: &Src, m: &Affine, lt: f64, add: bool) {
        match (src, &l.kind) {
            (Src::Picture { srv, uv, rot, opaque, size }, _) => self.quad(dst, m, [0.0, 0.0, size[0], size[1]], Some((srv, *uv, *rot, *opaque)), [1.0; 4], add),
            (Src::Color(c, size), _) => self.quad(dst, m, [0.0, 0.0, size[0], size[1]], None, *c, add),
            (Src::Vector, LayerKind::Shape(sd)) => { self.d2d_draw(dst, |d| d.draw_shape(sd, lt, m)); }
            (Src::Vector, LayerKind::Text(td)) => if let Some(Some(b)) = self.d2d_draw(dst, |d| d.draw_text(td, lt, m)) { self.text_bounds.insert(l.id, b); },
            _ => {}
        }
    }

    /// Motion blur: the mean of the layer (with its masks) at every step of the shutter.
    fn blurred(&mut self, l: &Layer, src: &Src, steps: &[(Affine, f64)], (w, h): (u32, u32)) -> usize {
        let mut one: Cb = [[0.0; 4]; 16];
        one[0][0] = 1.0;
        let copy = self.ps_copy.clone();
        let sum = self.acquire_as(w, h, true);
        self.clear(sum, [0.0; 4]);
        // rectangles are added up directly; vectors and masks need a picture of their own first
        let direct = !matches!(src, Src::Vector) && l.masks.is_empty();
        for (m, lt) in steps {
            if direct { self.draw_src(sum, l, src, m, *lt, true); continue; }
            let dst = self.acquire(w, h);
            self.clear(dst, [0.0; 4]);
            self.draw_src(dst, l, src, m, *lt, false);
            let dst = self.apply_masks(dst, l, m, *lt);
            self.pass_as(&copy, sum, &[dst], &one, &self.blend_add);
            self.release(dst);
        }
        let out = self.acquire(w, h);
        self.clear(out, [0.0; 4]);
        // whole pictures were added up (exact in 16 bits), so divide only once
        let mut mean = one;
        mean[0][0] = 1.0 / steps.len() as f32;
        self.pass(&copy, out, &[sum], &mean, false);
        self.release(sum);
        out
    }

    /// Adjustment layer: its effects process everything below, inside its rectangle and masks.
    fn adjustment(&mut self, comp: &Comp, l: &Layer, t: f64, s: f32, acc: usize, op: f32) -> usize {
        let LayerKind::Adjustment { w: aw, h: ah } = l.kind else { return acc };
        if !l.fx.iter().any(|e| e.on) { return acc; }
        let (w, h) = self.size(acc);
        let m = Affine::scale(s, s).mul(&comp.world(l.id, t));
        let lt = t - l.start;
        let cov = self.acquire(w, h);
        self.clear(cov, [0.0; 4]);
        self.quad(cov, &m, [0.0, 0.0, aw as f32, ah as f32], None, [1.0; 4], false);
        let cov = self.apply_masks(cov, l, &m, lt);
        let mut p = self.acquire(w, h);
        self.clear(p, [0.0; 4]);
        let mut cb: Cb = [[0.0; 4]; 16];
        cb[0][0] = 1.0;
        let ps = self.ps_copy.clone();
        self.pass(&ps, p, &[acc], &cb, false);
        for e in l.fx.iter().filter(|e| e.on) { p = self.apply_fx(p, e, lt, t, s, comp.fps); }
        let out = self.acquire(w, h);
        self.clear(out, [0.0; 4]);
        cb[0][0] = op;
        let ps = self.ps_adjmix.clone();
        self.pass(&ps, out, &[p, acc, cov], &cb, false);
        self.release(p);
        self.release(cov);
        self.release(acc);
        out
    }

    /// Multiply a layer by its masks (rasterised with Direct2D, feathered on the GPU).
    fn apply_masks(&mut self, lay: usize, l: &Layer, m: &Affine, lt: f64) -> usize {
        let masks: Vec<&Mask> = l.masks.iter().filter(|mk| mk.mode != MaskMode::None && mk.closed && mk.verts.len() >= 2).collect();
        if masks.is_empty() { return lay; }
        let (w, h) = self.size(lay);
        let mut acc = self.acquire(w, h);
        // a first Subtract/Intersect mask cuts from a fully visible layer
        let start = if matches!(masks[0].mode, MaskMode::Subtract | MaskMode::Intersect | MaskMode::Darken) { 1.0 } else { 0.0 };
        self.clear(acc, [start; 4]);
        let ms = m.mean_scale();
        for mk in masks {
            let mt = self.acquire(w, h);
            self.clear(mt, [0.0; 4]);
            // expansion is in layer pixels: D2D draws in layer space through `m`
            let exp = mk.expansion.at1(lt);
            self.d2d_draw(mt, |d| d.fill_mask(mk, exp, m));
            let fe = mk.feather.at1(lt) * ms;
            let mt = if fe > 0.5 { self.blur(mt, fe, false) } else { mt };
            let out = self.acquire(w, h);
            self.clear(out, [0.0; 4]);
            let mode = match mk.mode { MaskMode::Add => 1.0, MaskMode::Subtract => 2.0, MaskMode::Intersect => 3.0, MaskMode::Difference => 4.0, MaskMode::Lighten => 5.0, MaskMode::Darken => 6.0, MaskMode::None => 0.0 };
            let mut cb: Cb = [[0.0; 4]; 16];
            cb[0] = [mode, mk.inverted as i32 as f32, (mk.opacity.at1(lt) / 100.0).clamp(0.0, 1.0), 0.0];
            let ps = self.ps_maskmix.clone();
            self.pass(&ps, out, &[acc, mt], &cb, false);
            self.release(acc);
            self.release(mt);
            acc = out;
        }
        let out = self.acquire(w, h);
        self.clear(out, [0.0; 4]);
        let mut cb: Cb = [[0.0; 4]; 16];
        cb[0][0] = 1.0;
        let ps = self.ps_matte.clone();
        self.pass(&ps, out, &[lay, acc], &cb, false);
        self.release(lay);
        self.release(acc);
        out
    }

    /// One separable blur pass along `dir` (consumes `src`).
    fn blur_dir(&mut self, src: usize, dir: [f32; 2], r: f32, repeat: bool) -> usize {
        if r < 0.5 { return src; }
        let (w, h) = self.size(src);
        // large radii: several smaller gaussians (σ² adds up) keep 32 taps smooth
        let k = ((r / 40.0).powi(2).ceil() as usize).clamp(1, 4);
        let rk = r / (k as f32).sqrt();
        let mut cur = src;
        for _ in 0..k {
            let mut cb: Cb = [[0.0; 4]; 16];
            cb[8] = [100.0, w as f32, h as f32, 0.0];
            cb[10] = [dir[0], dir[1], 0.0, 0.0];
            cb[11] = [rk, repeat as i32 as f32, 0.0, 0.0];
            let out = self.fx_pass(&[cur], &cb);
            self.release(cur);
            cur = out;
        }
        cur
    }

    fn blur(&mut self, src: usize, r: f32, repeat: bool) -> usize {
        let a = self.blur_dir(src, [1.0, 0.0], r, repeat);
        self.blur_dir(a, [0.0, 1.0], r, repeat)
    }

    /// Apply one effect (consumes `src`). Pixel-sized parameters scale with the render resolution.
    fn apply_fx(&mut self, src: usize, e: &Effect, lt: f64, t: f64, s: f32, fps: f64) -> usize {
        let vals: Vec<V4> = e.p.iter().map(|p| p.at(lt)).collect();
        let v = |i: usize| vals.get(i).map(|x| x[0]).unwrap_or(0.0);
        let (w, h) = self.size(src);
        let mut cb: Cb = [[0.0; 4]; 16];
        for (i, x) in vals.iter().take(8).enumerate() { cb[i] = *x; }
        cb[8] = [e.kind.shader_id() as f32, w as f32, h as f32, t as f32];
        cb[9] = [s, 0.0, fps as f32, 0.0];
        match e.kind {
            FxKind::GaussianBlur => {
                let (r, dims, rep) = (v(0) * s, v(1).round() as i32, v(2) > 0.5);
                let mut cur = src;
                if dims != 2 { cur = self.blur_dir(cur, [1.0, 0.0], r, rep); }
                if dims != 1 { cur = self.blur_dir(cur, [0.0, 1.0], r, rep); }
                cur
            }
            FxKind::DirectionalBlur => {
                let a = v(0).to_radians();
                self.blur_dir(src, [a.sin(), -a.cos()], v(1) * s * 0.5, false)
            }
            FxKind::Glow => {
                cb[8][0] = 101.0;
                let b = self.fx_pass(&[src], &cb);
                let b = self.blur(b, v(1) * s, false);
                cb[8][0] = 102.0;
                let out = self.fx_pass(&[src, b], &cb);
                self.release(src);
                self.release(b);
                out
            }
            FxKind::DropShadow => {
                cb[8][0] = 103.0;
                let sh = self.fx_pass(&[src], &cb);
                let sh = self.blur(sh, v(4) * s, false);
                cb[8][0] = 104.0;
                let out = self.fx_pass(&[src, sh], &cb);
                self.release(src);
                self.release(sh);
                out
            }
            _ => {
                let out = self.fx_pass(&[src], &cb);
                self.release(src);
                out
            }
        }
    }

    /// GL Transition `name` from pool texture `from` to `to` into a new texture.
    fn gl_pass(&mut self, name: &str, from: usize, to: usize, progress: f32, ratio: f32) -> Option<usize> {
        if !self.gl_ps.contains_key(name) {
            let ps = galaxy_transitions::get(name).and_then(|e| match galaxy_transitions::bytecode(&e) {
                Ok(bc) => {
                    let mut ps = None;
                    unsafe { self.device.CreatePixelShader(&bc, None, Some(&mut ps)).ok()?; }
                    ps.map(|p| (p, e.meta))
                }
                Err(err) => { crate::media::log(&format!("GL transition {name}: {err}")); None }
            });
            self.gl_ps.insert(name.to_string(), ps);
        }
        let (ps, bytes) = match self.gl_ps.get(name) {
            Some(Some((ps, meta))) => (ps.clone(), galaxy_transitions::uniforms(meta, progress.clamp(0.0, 1.0), ratio)),
            _ => return None,
        };
        let (w, h) = self.size(to);
        let dst = self.acquire(w, h);
        self.clear(dst, [0.0; 4]);
        let views = self.srvs(&[from, to]);
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.gl_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.pData as *mut u8, bytes.len().min(GL_CB_SIZE));
                self.ctx.Unmap(&self.gl_cb, 0);
            }
            self.bind(dst);
            self.ctx.VSSetShader(&self.vs_gl, None);
            self.ctx.PSSetShader(&ps, None);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.gl_cb.clone())]));
            self.ctx.PSSetShaderResources(2, Some(&views));
            self.ctx.OMSetBlendState(&self.blend_off, None, 0xffff_ffff);
            self.ctx.Draw(3, 0);
            self.ctx.PSSetShaderResources(2, Some(&[None, None]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        }
        Some(dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_use_of_a_video_layer_has_its_own_decoder() {
        // layers 1..50 at the top level and inside pre-comps 1..50, on screen and in a render
        let mut seen = std::collections::HashSet::new();
        for path in std::iter::once(0).chain((1..50).map(|p| nest(0, p))) {
            for l in 1..50 { for export in [false, true] { assert!(seen.insert(slot(path, l, export))); } }
        }
    }
}
