//! Smooth motion: draws the picture between two source frames on the GPU, for slow motion and for
//! clips with fewer frames than the project. Own optical flow in pixel shaders (interp.hlsl), so it
//! needs no AI model and runs the same on the laptop's Adreno and the desktop's Radeon.
//!
//! Per pair of source frames: brightness pyramids, then the movement A to B and B to A from coarse
//! to fine. That result is kept, so every further picture between the same two frames only costs
//! the last two passes (movement at that time, warp).

use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::gfx::compile_cached;

const SHADERS: &str = include_str!("interp.hlsl");
/// Clips whose movement is kept at once (two overlap in a transition).
const KEEP: usize = 3;

/// How carefully the movement is measured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Quality { lines: u32, steps: u32, wide: bool }
impl Quality {
    /// Playback on the laptop: ready within one screen refresh.
    pub const DRAFT: Quality = Quality { lines: 216, steps: 1, wide: false };
    pub const FAST: Quality = Quality { lines: 270, steps: 2, wide: false };
    pub const BEST: Quality = Quality { lines: 540, steps: 4, wide: true };
}

/// Two neighbouring source frames; `uv` = the used part of their textures, `size` = the picture in pixels.
pub struct Pair<'a> {
    pub a: &'a ID3D11ShaderResourceView,
    pub b: &'a ID3D11ShaderResourceView,
    pub uv: [f32; 2],
    pub size: (u32, u32),
    /// Changes whenever other frames are in `a` / `b`.
    pub key: (u64, u64),
}

struct Tex { rtv: ID3D11RenderTargetView, srv: ID3D11ShaderResourceView, w: u32, h: u32 }

struct Level { luma: [Tex; 2], grad: [Tex; 2], flow: [Tex; 2], tmp: Tex }

struct State {
    slot: i64,
    key: Option<(u64, u64)>,
    q: Quality,
    size: (u32, u32),
    levels: Vec<Level>,
    stat: Tex,
    mid: Tex,
    out: Tex,
    used: u64,
}

pub struct Interp {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: Vec<ID3D11PixelShader>,
    cb: ID3D11Buffer,
    smp: ID3D11SamplerState,
    rast: ID3D11RasterizerState,
    states: Vec<State>,
    clock: u64,
}

// indices into `ps`
const LUMA: usize = 0;
const DOWN: usize = 1;
const GRAD: usize = 2;
const SEARCH: usize = 3;
const PROP: usize = 4;
const SMOOTH: usize = 5;
const STAT: usize = 6;
const MID: usize = 7;
const WARP: usize = 8;
const LK: usize = 9;
const LK_WIDE: usize = 10;

/// Compiled shaders: the vertex shader, then the pixel shaders in the order of the indices above.
pub struct Code(Vec<Vec<u8>>);

impl Code {
    /// Takes over a second on the laptop, so it runs on its own thread (`Compositor::between`).
    pub fn compile() -> Result<Code, String> {
        let near = format!("#define R 2\n{SHADERS}");
        let wide = format!("#define R 3\n{SHADERS}");
        let mut all = vec![compile_cached("smooth", &near, "vs", "vs_5_0")?];
        for (i, (src, entry)) in [(&near, "ps_luma"), (&near, "ps_down"), (&near, "ps_grad"), (&near, "ps_search"), (&near, "ps_prop"), (&near, "ps_smooth"),
                             (&near, "ps_stat"), (&near, "ps_mid"), (&near, "ps_warp"), (&near, "ps_lk"), (&wide, "ps_lk")].into_iter().enumerate() {
            all.push(compile_cached(if i == LK_WIDE { "smooth-wide" } else { "smooth" }, src, entry, "ps_5_0")?);
        }
        Ok(Code(all))
    }
}

impl Interp {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext, code: &Code) -> Result<Self, String> {
        let e = |r: windows::core::Result<()>| r.map_err(|e| e.to_string());
        unsafe {
            let mut vs = None;
            e(device.CreateVertexShader(&code.0[0], None, Some(&mut vs)))?;
            let mut ps = Vec::new();
            for b in &code.0[1..] {
                let mut p = None;
                e(device.CreatePixelShader(b, None, Some(&mut p)))?;
                ps.push(p.ok_or("no shader")?);
            }
            let bd = D3D11_BUFFER_DESC { ByteWidth: 32, Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            let mut cb = None;
            e(device.CreateBuffer(&bd, None, Some(&mut cb)))?;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            let mut smp = None;
            e(device.CreateSamplerState(&sd, Some(&mut smp)))?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            let mut rast = None;
            e(device.CreateRasterizerState(&rd, Some(&mut rast)))?;
            Ok(Interp { device: device.clone(), ctx: ctx.clone(), vs: vs.ok_or("no shader")?, ps, cb: cb.ok_or("no buffer")?,
                smp: smp.ok_or("no sampler")?, rast: rast.ok_or("no state")?, states: Vec::new(), clock: 0 })
        }
    }

    /// Forget everything measured (frees its textures).
    pub fn clear(&mut self) { self.states.clear(); }

    fn tex(&self, w: u32, h: u32, format: DXGI_FORMAT) -> Option<Tex> {
        let d = D3D11_TEXTURE2D_DESC { Width: w.max(1), Height: h.max(1), MipLevels: 1, ArraySize: 1, Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, ..Default::default() };
        unsafe {
            let (mut tex, mut rtv, mut srv) = (None, None, None);
            self.device.CreateTexture2D(&d, None, Some(&mut tex)).ok()?;
            let tex: ID3D11Texture2D = tex?;
            self.device.CreateRenderTargetView(&tex, None, Some(&mut rtv)).ok()?;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).ok()?;
            Some(Tex { rtv: rtv?, srv: srv?, w: d.Width, h: d.Height })
        }
    }

    fn state(&self, slot: i64, size: (u32, u32), q: Quality) -> Option<State> {
        // the shorter side gets `lines` (portrait clips cost the same as landscape ones)
        let k = (q.lines as f32 / size.0.min(size.1).max(1) as f32).min(1.0);
        let (mut w, mut h) = (((size.0 as f32 * k).round() as u32).max(8), ((size.1 as f32 * k).round() as u32).max(8));
        let (fw, fh) = (w, h);
        let mut levels = Vec::new();
        loop {
            let l = |f| self.tex(w, h, f);
            let (one, four) = (DXGI_FORMAT_R16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT);
            levels.push(Level { luma: [l(one)?, l(one)?], grad: [l(four)?, l(four)?], flow: [l(four)?, l(four)?], tmp: l(four)? });
            if w.min(h) < 24 || levels.len() == 7 { break; }
            (w, h) = (w.div_ceil(2), h.div_ceil(2));
        }
        Some(State { slot, key: None, q, size, levels, stat: self.tex(1, 1, DXGI_FORMAT_R16G16B16A16_FLOAT)?,
            mid: self.tex(fw, fh, DXGI_FORMAT_R16G16B16A16_FLOAT)?, out: self.tex(size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM)?, used: 0 })
    }

    fn pass(&self, ps: usize, dst: &Tex, src: &[&ID3D11ShaderResourceView], p1: [f32; 4]) {
        let mut s: [Option<ID3D11ShaderResourceView>; 5] = Default::default();
        for (d, v) in s.iter_mut().zip(src) { *d = Some((*v).clone()); }
        let c = [dst.w as f32, dst.h as f32, 1.0 / dst.w as f32, 1.0 / dst.h as f32, p1[0], p1[1], p1[2], p1[3]];
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None]));
            self.ctx.OMSetRenderTargets(Some(&[Some(dst.rtv.clone())]), None);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: dst.w as f32, Height: dst.h as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(c.as_ptr(), m.pData as *mut f32, c.len());
                self.ctx.Unmap(&self.cb, 0);
            }
            self.ctx.PSSetShader(&self.ps[ps], None);
            self.ctx.PSSetShaderResources(0, Some(&s));
            self.ctx.Draw(3, 0);
        }
    }

    /// The picture at `t` (0 = frame a, 1 = frame b), in a texture that is used completely.
    /// Changes the pipeline state: the caller sets its own again afterwards.
    pub fn frame(&mut self, slot: i64, pair: &Pair, t: f32, q: Quality) -> Option<ID3D11ShaderResourceView> {
        self.clock += 1;
        let i = match self.states.iter().position(|s| s.slot == slot) {
            Some(i) if self.states[i].size == pair.size && self.states[i].q == q => i,
            found => {
                if let Some(i) = found { self.states.swap_remove(i); }
                if self.states.len() >= KEEP {
                    let old = (0..self.states.len()).min_by_key(|i| self.states[*i].used)?;
                    self.states.swap_remove(old);
                }
                self.states.push(self.state(slot, pair.size, q)?);
                self.states.len() - 1
            }
        };
        self.states[i].used = self.clock;
        unsafe {
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.ctx.IASetInputLayout(None);
            self.ctx.RSSetState(&self.rast);
            self.ctx.OMSetBlendState(None, None, 0xffff_ffff);
            self.ctx.OMSetDepthStencilState(None, 0);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        }
        if self.states[i].key != Some(pair.key) {
            self.measure(i, pair);
            self.states[i].key = Some(pair.key);
        }
        let s = &self.states[i];
        let l = &s.levels[0];
        self.pass(MID, &s.mid, &[&l.grad[0].srv, &l.grad[1].srv, &l.flow[0].srv, &l.flow[1].srv], [t, s.mid.h as f32 / 45.0, 0.0, 0.0]);
        self.pass(WARP, &s.out, &[pair.a, pair.b, &s.mid.srv, &s.stat.srv], [t, 0.0, pair.uv[0], pair.uv[1]]);
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None]));
            self.ctx.OMSetRenderTargets(None, None);
        }
        Some(s.out.srv.clone())
    }

    /// Movement between the two frames, both ways, from the smallest level to the full one.
    fn measure(&mut self, i: usize, pair: &Pair) {
        for (k, src) in [pair.a, pair.b].into_iter().enumerate() {
            let s = &self.states[i];
            self.pass(LUMA, &s.levels[0].luma[k], &[src], [pair.uv[0], pair.uv[1], 0.0, 0.0]);
            for n in 0..s.levels.len() {
                if n > 0 { self.pass(DOWN, &s.levels[n].luma[k], &[&s.levels[n - 1].luma[k].srv], [0.0; 4]); }
                self.pass(GRAD, &s.levels[n].grad[k], &[&s.levels[n].luma[k].srv], [0.0; 4]);
            }
        }
        let (count, q) = (self.states[i].levels.len(), self.states[i].q);
        for n in (0..count).rev() {
            for k in 0..2 {
                // result goes to `flow[k]`; `tmp` and `flow[k]` take turns
                let swap = |me: &mut Self| { let l = &mut me.states[i].levels[n]; std::mem::swap(&mut l.tmp, &mut l.flow[k]); };
                {
                    let s = &self.states[i];
                    let l = &s.levels[n];
                    let (a, b) = (&l.grad[k].srv, &l.grad[1 - k].srv);
                    if n + 1 == count { self.pass(SEARCH, &l.flow[k], &[a, b], [0.0; 4]); }
                    else {
                        let c = &s.levels[n + 1].flow[k];
                        let (reach, step) = if n + 2 != count { (0.0, 1.0) } else if q.wide { (10.0, 1.0) } else { (5.0, 2.0) };
                        self.pass(PROP, &l.flow[k], &[a, b, &c.srv], [1.0 / c.w as f32, 1.0 / c.h as f32, reach, step]);
                    }
                }
                for step in 0..=q.steps {
                    let l = &self.states[i].levels[n];
                    let ps = if step == q.steps { SMOOTH } else if q.wide { LK_WIDE } else { LK };
                    self.pass(ps, &l.tmp, &[&l.grad[k].srv, &l.grad[1 - k].srv, &l.flow[k].srv], [0.0; 4]);
                    swap(self);
                }
            }
        }
        let s = &self.states[i];
        self.pass(STAT, &s.stat, &[&s.levels[0].flow[0].srv, &s.levels[0].flow[1].srv], [s.mid.w as f32, s.mid.h as f32, 0.0, 0.0]);
    }
}
