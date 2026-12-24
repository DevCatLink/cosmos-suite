//! GPU compositor: renders one timeline frame into a render target.
//! Per visible clip: transform into a scratch target, run its effect chain (ping-pong),
//! then blend onto the program. Pixel-size params scale with output height so preview == export.

mod interp;
pub mod titles;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::*;

use galaxy_gfx::{RenderTarget, compile_named};
use crate::media::decoder::{Around, DecoderPool};
use crate::media::{Library, MediaKind};
use crate::model::*;

const SHADERS: &str = include_str!("shaders.hlsl");
const GL_VS: &str = "struct VO { float2 uv : LOC0; float4 pos : SV_Position; };\nVO vs(uint id : SV_VertexID) { VO o; float2 p = float2((id << 1) & 2, id & 2); o.uv = float2(p.x, 1.0 - p.y); o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o; }\n";
const GL_CB_SIZE: usize = 512;

struct Geom { w: u32, h: u32, scale: f32, off: (f32, f32) }

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Cb { c: [[f32; 4]; 6] }

/// Decoder slots for hover skimming (clip ids are u32, export uses negative slots).
pub const SKIM_SLOTS: i64 = 1 << 33;

/// Smooth motion gets ready in the background when a project first uses it.
enum SmoothMotion {
    Unused,
    Compiling(std::sync::mpsc::Receiver<Result<interp::Code, String>>),
    Ready(interp::Interp),
    /// The graphics driver refused: clips repeat their own pictures.
    Unavailable,
}

pub struct Compositor {
    /// Viewer reads optimized media (proxies) when available; export never does.
    pub use_proxy: bool,
    /// Added to clip ids to pick decoders: the skimmer uses its own (SKIM_SLOTS), so the
    /// playhead's decoders stay on the playhead frame and the viewer returns to it instantly.
    pub slot_base: i64,
    /// Measure movement quickly while playing (laptop); paused and exported pictures use the clip's setting.
    pub draft: bool,
    /// Frame rate of the video being exported (None: the project's).
    pub out_fps: Option<f64>,
    smooth: SmoothMotion,
    /// The last picture wanted smooth motion before it was ready: draw it again soon.
    pub smooth_pending: bool,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs_full: ID3D11VertexShader,
    vs_quad: ID3D11VertexShader,
    ps_src: ID3D11PixelShader,
    ps_comp: ID3D11PixelShader,
    ps_fx: ID3D11PixelShader,
    cb: ID3D11Buffer,
    smp: ID3D11SamplerState,
    blend_off: ID3D11BlendState,
    blend_premul: ID3D11BlendState,
    rast: ID3D11RasterizerState,
    /// Scratch targets: 0/1 a clip's layer, 2/3 the "from" layer of a GL transition, 4 its output.
    tmp: [RenderTarget; 5],
    titles: titles::TitleCache,
    vs_gl: ID3D11VertexShader,
    gl_cb: ID3D11Buffer,
    /// Compiled GL transitions (None = failed to convert/compile).
    gl_ps: std::collections::HashMap<String, Option<(ID3D11PixelShader, galaxy_transitions::Meta)>>,
    gl_gen: u32,
    pub layers_drawn: usize,
    /// The part of the target the current clip can touch (None: all of it). A small clip then costs little, whatever
    /// its effects are.
    area: Option<RECT>,
    /// Project frame rate of the frame being rendered (keyframe evaluation).
    fps: f64,
}

fn fx_index(k: FxKind) -> f32 {
    (match k {
        FxKind::ColorCorrect => 0, FxKind::BlackWhite => 1, FxKind::Sepia => 2, FxKind::Blur => 3, FxKind::Sharpen => 4,
        FxKind::Vignette => 5, FxKind::Glow => 6, FxKind::Pixelate => 7, FxKind::Glitch => 8, FxKind::Grain => 9,
        FxKind::Invert => 10, FxKind::Mirror => 11, FxKind::ChromaKey => 12,
        FxKind::Shake => 13, FxKind::Flash => 14, FxKind::ZoomPulse => 15, FxKind::Letterbox => 16, FxKind::LightLeak => 17, FxKind::Vhs => 18,
    }) as f32
}

impl Compositor {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self, String> {
        let b = |e: &str, t: &str| compile_named("frame", SHADERS, e, t);
        let (vf, vq, ps, pc, pf) = (b("vs_full", "vs_4_0")?, b("vs_quad", "vs_4_0")?, b("ps_src", "ps_4_0")?, b("ps_comp", "ps_4_0")?, b("ps_fx", "ps_4_0")?);
        unsafe {
            let e = |r: windows::core::Result<()>| r.map_err(|e| e.to_string());
            let (mut vs_full, mut vs_quad, mut ps_src, mut ps_comp, mut ps_fx) = (None, None, None, None, None);
            e(device.CreateVertexShader(&vf, None, Some(&mut vs_full)))?;
            e(device.CreateVertexShader(&vq, None, Some(&mut vs_quad)))?;
            e(device.CreatePixelShader(&ps, None, Some(&mut ps_src)))?;
            e(device.CreatePixelShader(&pc, None, Some(&mut ps_comp)))?;
            e(device.CreatePixelShader(&pf, None, Some(&mut ps_fx)))?;
            let bd = D3D11_BUFFER_DESC { ByteWidth: size_of::<Cb>() as u32, Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            let mut cb = None;
            e(device.CreateBuffer(&bd, None, Some(&mut cb)))?;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            let mut smp = None;
            e(device.CreateSamplerState(&sd, Some(&mut smp)))?;
            let mut bl = D3D11_BLEND_DESC::default();
            bl.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let mut blend_off = None;
            e(device.CreateBlendState(&bl, Some(&mut blend_off)))?;
            bl.RenderTarget[0].BlendEnable = true.into();
            bl.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
            bl.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
            bl.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
            bl.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
            bl.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
            bl.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
            let mut blend_premul = None;
            e(device.CreateBlendState(&bl, Some(&mut blend_premul)))?;
            // GL Transitions vertex shader: uv origin bottom-left (GLSL convention) at LOC0
            let vg = compile_named("gl", GL_VS, "vs", "vs_5_0")?;
            let mut vs_gl = None;
            e(device.CreateVertexShader(&vg, None, Some(&mut vs_gl)))?;
            let gd = D3D11_BUFFER_DESC { ByteWidth: GL_CB_SIZE as u32, Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            let mut gl_cb = None;
            e(device.CreateBuffer(&gd, None, Some(&mut gl_cb)))?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ScissorEnable: true.into(), ..Default::default() };
            let mut rast = None;
            e(device.CreateRasterizerState(&rd, Some(&mut rast)))?;
            Ok(Compositor {
                use_proxy: true, slot_base: 0, draft: false, out_fps: None, smooth: SmoothMotion::Unused, smooth_pending: false,
                device: device.clone(), ctx: ctx.clone(),
                vs_full: vs_full.unwrap(), vs_quad: vs_quad.unwrap(), ps_src: ps_src.unwrap(), ps_comp: ps_comp.unwrap(), ps_fx: ps_fx.unwrap(),
                cb: cb.unwrap(), smp: smp.unwrap(), blend_off: blend_off.unwrap(), blend_premul: blend_premul.unwrap(), rast: rast.unwrap(),
                tmp: Default::default(),
                titles: titles::TitleCache::new(), layers_drawn: 0, area: None, fps: 30.0,
                vs_gl: vs_gl.unwrap(), gl_cb: gl_cb.unwrap(), gl_ps: Default::default(), gl_gen: 0,
            })
        }
    }

    fn set_cb(&self, cb: &Cb) {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(cb as *const Cb as *const u8, m.pData as *mut u8, size_of::<Cb>());
                self.ctx.Unmap(&self.cb, 0);
            }
        }
    }

    fn bind_target(&self, rtv: &ID3D11RenderTargetView, w: u32, h: u32) {
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None]));
            self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            self.ctx.RSSetViewports(Some(&[vp]));
            self.ctx.RSSetScissorRects(Some(&[self.area.unwrap_or(RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 })]));
        }
    }

    fn full_pass(&self, dst_rtv: &ID3D11RenderTargetView, w: u32, h: u32, src: &ID3D11ShaderResourceView, ps: &ID3D11PixelShader, cb: &Cb, blend: bool) {
        self.bind_target(dst_rtv, w, h);
        self.set_cb(cb);
        unsafe {
            self.ctx.VSSetShader(&self.vs_full, None);
            self.ctx.PSSetShader(ps, None);
            self.ctx.PSSetShaderResources(0, Some(&[Some(src.clone())]));
            self.ctx.OMSetBlendState(if blend { &self.blend_premul } else { &self.blend_off }, None, 0xffff_ffff);
            self.ctx.Draw(3, 0);
        }
    }

    /// Run one effect pass from tmp[src] into tmp[dst]; returns the new current index.
    fn fx_pass(&self, src: usize, dst: usize, cb: &Cb) -> usize {
        let (Some(s), Some(d)) = (self.tmp[src].srv.clone(), self.tmp[dst].rtv.clone()) else { return src };
        self.full_pass(&d, self.tmp[dst].w, self.tmp[dst].h, &s, &self.ps_fx, cb, false);
        dst
    }

    pub fn render(&mut self, proj: &Project, lib: &Library, dec: &mut DecoderPool, t: f64, out: &RenderTarget, export: bool, scrub: bool) {
        let (w, h) = (out.w, out.h);
        let Some(out_rtv) = out.rtv.clone() else { return };
        for k in 0..self.tmp.len() { self.tmp[k].ensure(&self.device, w, h); }
        let scale = (w as f32 / proj.width as f32).min(h as f32 / proj.height as f32);
        let off = ((w as f32 - proj.width as f32 * scale) * 0.5, (h as f32 - proj.height as f32 * scale) * 0.5);
        let g = Geom { w, h, scale, off };
        self.layers_drawn = 0;
        self.smooth_pending = false;
        if proj.clips.iter().any(|c| c.smooth != Smooth::Off) { self.prepare_smooth(export); }
        else if let SmoothMotion::Ready(i) = &mut self.smooth { i.clear(); }
        self.fps = proj.fps.max(1.0);
        self.begin_frame(&out_rtv);
        // Occlusion culling: find the topmost clip that covers the whole frame opaquely; nothing
        // below it can show, so those layers are neither decoded nor composited. With stacked
        // full-frame clips this removes most of the decode work (power, heat, export speed).
        let mut floor_track = 0usize;
        'cull: for ti in proj.video_tracks().collect::<Vec<_>>().into_iter().rev() {
            if proj.tracks[ti].hide { continue; }
            for c in proj.clips.iter().filter(|c| c.track == ti && c.kind != ClipKind::Audio && c.active_at(t)) {
                if covers_frame(proj, lib, c, t, &c.xf_at(t, proj.fps.max(1.0))) { floor_track = ti; break 'cull; }
            }
        }
        let fps = proj.fps.max(1.0);
        for ti in proj.video_tracks() {
            if proj.tracks[ti].hide || ti < floor_track { continue; }
            for c in proj.clips.iter().filter(|c| c.track == ti && c.kind != ClipKind::Audio && c.active_at(t)) {
                if c.kind == ClipKind::Adjust {
                    if c.fx.iter().any(|e| e.enabled) { self.screen_fx(c, t, out, &out_rtv); self.layers_drawn += 1; }
                    continue;
                }
                // transition state at t: (kind, progress 0..1, is_out, gl transition)
                let local = t - c.start;
                let rem = c.end() - t;
                let (mut tk, tp, t_out, gl) = if c.fade_in > 0.0 && local < c.fade_in as f64 {
                    (c.fade_in_kind, (local / c.fade_in as f64) as f32, false, c.fade_in_gl.clone())
                } else if c.fade_out > 0.0 && rem < c.fade_out as f64 {
                    (c.fade_out_kind, (rem / c.fade_out as f64) as f32, true, c.fade_out_gl.clone())
                } else {
                    (FadeKind::Dissolve, 1.0, false, None)
                };
                if tk.text_only() && c.kind != ClipKind::Title { tk = FadeKind::Dissolve; }

                // GL transition: blend "from" → "to" with the transition shader, then composite fully
                if let Some(name) = gl.filter(|_| tp < 1.0) {
                    let Some(this) = self.layer(proj, lib, dec, c, t, (0, 1), &g, export, scrub, None, 1.0, None) else { continue };
                    let clear2 = |s: &Self| if let Some(r) = &s.tmp[2].rtv { unsafe { s.ctx.ClearRenderTargetView(r, &[0.0; 4]) } };
                    let (from, to, progress) = if !t_out {
                        // previous clip on this track that ends where this one starts keeps rolling underneath
                        let prev = proj.clips.iter().filter(|p| p.track == c.track && p.id != c.id && p.enabled && p.kind != ClipKind::Audio)
                            .filter(|p| (p.end() - c.start).abs() < 1.5 / fps).max_by(|a, b| a.end().partial_cmp(&b.end()).unwrap());
                        let from = match prev { Some(p) => self.layer(proj, lib, dec, p, t, (2, 3), &g, export, scrub, None, 1.0, None), None => None };
                        let from = from.unwrap_or_else(|| { clear2(self); 2 });
                        (from, this, tp)
                    } else {
                        clear2(self);
                        (this, 2, 1.0 - tp)
                    };
                    self.area = None;
                    let done = self.gl_pass(&name, from, to, 4, progress, w as f32 / h as f32);
                    let src = if done { 4 } else { to };
                    let mut cb = Cb::default();
                    cb.c[4] = [1.0, c.xf_at(t, fps).opacity.clamp(0.0, 1.0), FadeKind::Dissolve.shader_id(), 0.0];
                    cb.c[5] = [w as f32 / h as f32, 0.0, 0.0, 0.0];
                    if let Some(srv) = self.tmp[src].srv.clone() { self.full_pass(&out_rtv, w, h, &srv, &self.ps_comp, &cb, true); }
                    self.layers_drawn += 1;
                    continue;
                }

                let reveal = if tk == FadeKind::Typewriter { tp } else { 1.0 };
                let blur = (tk == FadeKind::Blur && tp < 1.0).then_some(tp);
                let opacity = c.xf_at(t, fps).opacity.clamp(0.0, 1.0);
                // the clip stays where it is: no transition, or one that only fades
                let still = tp >= 1.0 || matches!(tk, FadeKind::Dissolve | FadeKind::Typewriter);
                #[cfg(feature = "selftest")]
                let still = still && std::env::var_os("GX_OLD_DRAW").is_none();
                if still && !c.fx.iter().any(|e| e.enabled) {
                    // nothing to do with its picture: draw it where it belongs
                    let fade = if tk == FadeKind::Dissolve { tp.clamp(0.0, 1.0) } else { 1.0 };
                    if self.layer(proj, lib, dec, c, t, (0, 1), &g, export, scrub, None, reveal, Some((&out_rtv, opacity * fade))).is_some() { self.layers_drawn += 1; }
                    continue;
                }
                let Some(cur) = self.layer(proj, lib, dec, c, t, (0, 1), &g, export, scrub, blur, reveal, None) else { continue };
                if !still { self.area = None; }
                let tid = if tk == FadeKind::Typewriter { -1.0 } else { tk.shader_id() };
                let mut cb = Cb::default();
                cb.c[4] = [tp.clamp(0.0, 1.0), opacity, tid, if t_out { 1.0 } else { 0.0 }];
                cb.c[5] = [w as f32 / h as f32, 0.0, 0.0, 0.0];
                if let Some(src) = self.tmp[cur].srv.clone() {
                    self.full_pass(&out_rtv, w, h, &src, &self.ps_comp, &cb, true);
                }
                self.area = None;
                self.layers_drawn += 1;
            }
        }
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None, None]));
            self.ctx.OMSetRenderTargets(None, None);
        }
        self.titles.retain(|id| proj.clips.iter().any(|c| c.id == id));
    }

    fn begin_frame(&self, out_rtv: &ID3D11RenderTargetView) {
        self.set_state();
        unsafe { self.ctx.ClearRenderTargetView(out_rtv, &[0.0, 0.0, 0.0, 1.0]); }
    }

    /// The pipeline state every pass here relies on.
    fn set_state(&self) {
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

    /// Start compiling the shaders, or take them over once they're done. `wait`: an export needs them now.
    fn prepare_smooth(&mut self, wait: bool) {
        if matches!(self.smooth, SmoothMotion::Unused) {
            let (tx, rx) = std::sync::mpsc::channel();
            let run = move || { let _ = tx.send(interp::Code::compile()); crate::wake(); };
            self.smooth = match std::thread::Builder::new().name("smooth motion".into()).spawn(run) {
                Ok(_) => SmoothMotion::Compiling(rx),
                Err(_) => SmoothMotion::Unavailable,
            };
        }
        let SmoothMotion::Compiling(rx) = &self.smooth else { return };
        use std::sync::mpsc::TryRecvError;
        let code = if wait { rx.recv().map_err(|_| TryRecvError::Disconnected) } else { rx.try_recv() };
        let made = match code {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the compiler stopped".to_string()),
            Ok(c) => c.and_then(|c| interp::Interp::new(&self.device, &self.ctx, &c)),
        };
        self.smooth = match made {
            Ok(i) => SmoothMotion::Ready(i),
            Err(e) => { crate::media::log(&format!("smooth motion isn't available: {e}")); SmoothMotion::Unavailable }
        };
    }

    /// The picture between two source frames; the nearer frame if smooth motion can't run here.
    fn between(&mut self, slot: i64, media: usize, f: &Around, smooth: Smooth) -> (ID3D11ShaderResourceView, [f32; 2]) {
        let nearest = |b: Option<&ID3D11ShaderResourceView>| (b.filter(|_| f.k > 0.5).unwrap_or(f.a).clone(), f.uv);
        let Some(b) = f.b else { return nearest(None) };
        if f.k < 0.02 || f.k > 0.98 { return nearest(Some(b)); }
        let i = match &mut self.smooth {
            SmoothMotion::Ready(i) => i,
            SmoothMotion::Compiling(_) => { self.smooth_pending = true; return nearest(Some(b)); }
            _ => return nearest(Some(b)),
        };
        let q = if self.draft { interp::Quality::DRAFT } else if smooth == Smooth::Fast { interp::Quality::FAST } else { interp::Quality::BEST };
        // the optimized copy and the original have the same times but another size, which is part of the match
        let pair = interp::Pair { a: f.a, b, uv: f.uv, size: f.size, key: (f.key.0 ^ (media as u64 + 1) << 48, f.key.1) };
        let out = i.frame(slot, &pair, f.k, q);
        self.set_state();
        match out { Some(s) => (s, [1.0, 1.0]), None => nearest(Some(b)) }
    }

    /// Render one clip (transform + effect chain) at timeline time `t` into the scratch pair
    /// `pair`. Returns the index of the scratch target holding the result.
    #[allow(clippy::too_many_arguments)]
    fn layer(&mut self, proj: &Project, lib: &Library, dec: &mut DecoderPool, c: &Clip, t: f64, pair: (usize, usize), g: &Geom,
             export: bool, scrub: bool, blur: Option<f32>, reveal: f32, onto: Option<(&ID3D11RenderTargetView, f32)>) -> Option<usize> {
        let (w, h, scale, off) = (g.w, g.h, g.scale, g.off);
        self.area = None;
        let (a_rtv, opacity) = match onto { Some((o, x)) => (o.clone(), x), None => (self.tmp[pair.0].rtv.clone()?, 1.0) };
        if onto.is_none() { unsafe { self.ctx.ClearRenderTargetView(&a_rtv, &[0.0; 4]) }; }
        let lf = c.local_frame(t, proj.fps.max(1.0));
        let xf = c.xf(lf); // keyframed values at this frame (plain values when not animated)
        let ang = -xf.rot.to_radians();
        let ctr = xf.center();
        let flip = ((c.flip[0] as u32) | ((c.flip[1] as u32) << 1)) as f32;
        let place;
        if c.kind == ClipKind::Title {
            // the text is rasterized once (frame-sized, centred) and placed with the same quad
            // transform as video, so animating a title costs no re-layout per frame
            let ti_ = c.title.as_ref()?;
            let srv = self.titles.get(&self.device, c.id, ti_, [0.0, 0.0], w, h, scale, off, reveal)?;
            let mut cb = Cb::default();
            cb.c[0] = [w as f32 * 0.5 + ctr[0] * scale, h as f32 * 0.5 - ctr[1] * scale, w as f32 * xf.zoom, h as f32 * xf.zoom];
            cb.c[1] = [ang.cos(), ang.sin(), w as f32, h as f32];
            cb.c[2] = xf.crop;
            cb.c[3] = [1.0, 1.0, 0.0, flip];
            cb.c[4] = [0.0, opacity, 0.0, 0.0];
            place = cb.c;
            self.quad(&a_rtv, w, h, srv, &cb, onto.is_some());
        } else {
            let mi = c.media?;
            let m = lib.items.get(mi)?;
            if !m.ready { return None; }
            let (srv, uv) = if m.kind == MediaKind::Image {
                let img = m.image.as_ref()?;
                (img.srv.clone(), [1.0, 1.0])
            } else {
                let slot = if export { -(c.id as i64) } else { c.id as i64 + self.slot_base };
                let (src, shift) = match &m.proxy { Some(p) if !export && self.use_proxy => (p, m.proxy_shift), _ => (&m.path, m.shift) };
                let st = c.src_at(t).min((m.duration - 0.5 / m.fps.max(1.0)).max(0.0)) - shift; // the reader's time
                if c.smooth != Smooth::Off && c.lacks_frames(m.fps, self.out_fps.unwrap_or(proj.fps)) && (export || !scrub) {
                    let f = dec.pair(slot, mi, src, m.fps, st)?;
                    self.between(slot, mi, &f, c.smooth)
                } else {
                    let f = dec.frame(slot, mi, src, m.fps, st, scrub && !export)?;
                    (f.srv.clone(), f.uv)
                }
            };
            let (dw, dh) = m.disp_size();
            if dw == 0 || dh == 0 { return None; }
            let fit = (proj.width as f32 / dw as f32).min(proj.height as f32 / dh as f32) * scale * xf.zoom;
            let mut cb = Cb::default();
            cb.c[0] = [off.0 + (proj.width as f32 * 0.5 + ctr[0]) * scale, off.1 + (proj.height as f32 * 0.5 - ctr[1]) * scale, dw as f32 * fit, dh as f32 * fit];
            cb.c[1] = [ang.cos(), ang.sin(), w as f32, h as f32];
            cb.c[2] = xf.crop;
            cb.c[3] = [uv[0], uv[1], m.rotation as f32, flip];
            let opaque = m.kind != MediaKind::Image;
            cb.c[4] = [if opaque { 1.0 } else { 0.0 }, opacity, 0.0, 0.0];
            place = cb.c;
            self.quad(&a_rtv, w, h, srv, &cb, onto.is_some() && !(opaque && opacity >= 1.0));
        }
        if onto.is_some() { return Some(pair.0); }
        self.area = self.touched(c, lf, &place, w, h, blur);
        // effects look at the pixels next to them, so what lies around the area must be empty in both
        if self.area.is_some() && c.fx.iter().any(|e| e.enabled) && let Some(b) = &self.tmp[pair.1].rtv { unsafe { self.ctx.ClearRenderTargetView(b, &[0.0; 4]) }; }
        let cur = self.fx_chain(c, lf, t, pair, pair.0, w, h, blur);
        Some(cur)
    }

    /// Draw `srv` as a transformed quad (vs_quad: c0 centre/size, c1 rotation/target, c2 crop, c3 uv/rot/flip).
    fn quad(&self, rtv: &ID3D11RenderTargetView, w: u32, h: u32, srv: ID3D11ShaderResourceView, cb: &Cb, blend: bool) {
        self.bind_target(rtv, w, h);
        self.set_cb(cb);
        unsafe {
            self.ctx.VSSetShader(&self.vs_quad, None);
            self.ctx.PSSetShader(&self.ps_src, None);
            self.ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
            self.ctx.OMSetBlendState(if blend { &self.blend_premul } else { &self.blend_off }, None, 0xffff_ffff);
            self.ctx.Draw(4, 0);
        }
    }

    /// The pixels a clip can touch, effects included: around its quad (`p`: the constants of vs_quad). None: all.
    fn touched(&self, c: &Clip, lf: f64, p: &[[f32; 4]; 6], w: u32, h: u32, blur: Option<f32>) -> Option<RECT> {
        #[cfg(feature = "selftest")]
        if std::env::var_os("GX_OLD_DRAW").is_some() { return None; }
        if blur.is_some() { return None; }
        let k = h as f32 / 1080.0;
        let mut more = 2.0;
        for (i, e) in c.fx.iter().enumerate().filter(|(_, e)| e.enabled) { more += reach(e.kind, c.fx_params(i, lf)[0].abs() * k)?; }
        around(p, more, w, h)
    }

    /// Effect chain of `c` at clip-local frame `lf` (ping-pong inside `pair`, starting from
    /// tmp[start]); returns the result index.
    #[allow(clippy::too_many_arguments)]
    fn fx_chain(&self, c: &Clip, lf: f64, t: f64, pair: (usize, usize), start: usize, w: u32, h: u32, blur: Option<f32>) -> usize {
        let mut cur = start;
        let other = |x: usize| if x == pair.0 { pair.1 } else { pair.0 };
        let k = h as f32 / 1080.0;
        for (i, e) in c.fx.iter().enumerate().filter(|(_, e)| e.enabled) {
            let mut cb = Cb::default();
            cb.c[0] = c.fx_params(i, lf);
            match e.kind {
                FxKind::Blur | FxKind::Pixelate | FxKind::Glitch => cb.c[0][0] *= k,
                FxKind::Glow => cb.c[0][1] *= k,
                _ => {}
            }
            cb.c[1] = [fx_index(e.kind), 1.0 / w as f32, 1.0 / h as f32, (t % 100.0) as f32];
            cb.c[3] = [e.color[0], e.color[1], e.color[2], 0.0];
            if e.kind == FxKind::Blur {
                cb.c[2] = [1.0, 0.0, 0.0, 0.0];
                cur = self.fx_pass(cur, other(cur), &cb);
                cb.c[2] = [0.0, 1.0, 0.0, 0.0];
            }
            cur = self.fx_pass(cur, other(cur), &cb);
        }
        // blur dissolve: blur strength follows the transition
        if let Some(tp) = blur {
            let mut cb = Cb::default();
            cb.c[0] = [(1.0 - tp) * 40.0 * k, 0.0, 0.0, 0.0];
            cb.c[1] = [fx_index(FxKind::Blur), 1.0 / w as f32, 1.0 / h as f32, 0.0];
            cb.c[2] = [1.0, 0.0, 0.0, 0.0];
            cur = self.fx_pass(cur, other(cur), &cb);
            cb.c[2] = [0.0, 1.0, 0.0, 0.0];
            cur = self.fx_pass(cur, other(cur), &cb);
        }
        cur
    }

    /// Screen effect clip: its effects process everything composited below it so far.
    fn screen_fx(&self, c: &Clip, t: f64, out: &RenderTarget, out_rtv: &ID3D11RenderTargetView) {
        let (w, h) = (out.w, out.h);
        let (Some(src), Some(dst)) = (out.tex.clone(), self.tmp[0].tex.clone()) else { return };
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.CopyResource(&dst, &src);
        }
        let lf = c.local_frame(t, self.fps);
        let cur = self.fx_chain(c, lf, t, (0, 1), 0, w, h, None);
        // fades in/out like any clip (cross-dissolve between unprocessed and processed)
        let local = t - c.start;
        let rem = c.end() - t;
        let tp = if c.fade_in > 0.0 && local < c.fade_in as f64 { (local / c.fade_in as f64) as f32 }
                 else if c.fade_out > 0.0 && rem < c.fade_out as f64 { (rem / c.fade_out as f64) as f32 } else { 1.0 };
        let mut cb = Cb::default();
        cb.c[4] = [tp.clamp(0.0, 1.0), c.xf(lf).opacity.clamp(0.0, 1.0), FadeKind::Dissolve.shader_id(), 0.0];
        cb.c[5] = [w as f32 / h as f32, 0.0, 0.0, 0.0];
        if let Some(s) = self.tmp[cur].srv.clone() { self.full_pass(out_rtv, w, h, &s, &self.ps_comp, &cb, true); }
    }

    /// Run GL Transition `name` with tmp[from] / tmp[to] into tmp[dst]. False if unavailable.
    fn gl_pass(&mut self, name: &str, from: usize, to: usize, dst: usize, progress: f32, ratio: f32) -> bool {
        let generation = galaxy_transitions::generation();
        if self.gl_gen != generation { self.gl_gen = generation; self.gl_ps.clear(); }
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
        let Some(Some((ps, meta))) = self.gl_ps.get(name) else { return false };
        let (Some(fs), Some(ts), Some(dr)) = (self.tmp[from].srv.clone(), self.tmp[to].srv.clone(), self.tmp[dst].rtv.clone()) else { return false };
        let bytes = galaxy_transitions::uniforms(meta, progress.clamp(0.0, 1.0), ratio);
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.gl_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.pData as *mut u8, bytes.len().min(GL_CB_SIZE));
                self.ctx.Unmap(&self.gl_cb, 0);
            }
            self.ctx.PSSetShaderResources(0, Some(&[None, None, None, None]));
            self.bind_target(&dr, self.tmp[dst].w, self.tmp[dst].h);
            self.ctx.VSSetShader(&self.vs_gl, None);
            self.ctx.PSSetShader(ps, None);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.gl_cb.clone())]));
            self.ctx.PSSetShaderResources(2, Some(&[Some(fs), Some(ts)]));
            self.ctx.OMSetBlendState(&self.blend_off, None, 0xffff_ffff);
            self.ctx.Draw(3, 0);
            self.ctx.PSSetShaderResources(2, Some(&[None, None]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        }
        true
    }

}

use std::mem::size_of;

/// How far outside a clip's own picture an effect can paint, in pixels. None: anywhere in the frame.
/// `size`: its first setting in pixels, where that is a length.
fn reach(k: FxKind, size: f32) -> Option<f32> {
    use FxKind::*;
    match k {
        // these leave empty pixels empty
        ColorCorrect | BlackWhite | Sepia | Sharpen | Vignette | Glow | Grain | Invert | ChromaKey => Some(0.0),
        Blur | Pixelate | Glitch => Some(size.max(1.0) + 1.0),
        Mirror | Shake | Flash | ZoomPulse | Letterbox | LightLeak | Vhs => None,
    }
}

/// The rectangle around a quad (constants of vs_quad: centre, size, turn, target, crop) and `more` pixels, inside the target.
fn around(p: &[[f32; 4]; 6], more: f32, w: u32, h: u32) -> Option<RECT> {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for (x, y) in [(p[2][0], p[2][1]), (1.0 - p[2][2], p[2][1]), (p[2][0], 1.0 - p[2][3]), (1.0 - p[2][2], 1.0 - p[2][3])] {
        let (x, y) = ((x - 0.5) * p[0][2], (y - 0.5) * p[0][3]);
        let at = [p[0][0] + x * p[1][0] - y * p[1][1], p[0][1] + x * p[1][1] + y * p[1][0]];
        for i in 0..2 { lo[i] = lo[i].min(at[i]); hi[i] = hi[i].max(at[i]); }
    }
    if !lo.iter().chain(&hi).all(|v| v.is_finite()) { return None; }
    let edge = |v: f32, end: u32| v.clamp(0.0, end as f32) as i32;
    Some(RECT { left: edge((lo[0] - more).floor(), w), top: edge((lo[1] - more).floor(), h), right: edge((hi[0] + more).ceil(), w), bottom: edge((hi[1] + more).ceil(), h) })
}

/// True if `c` at time `t` (with its values `x` at that frame) paints every pixel of the frame
/// fully opaque (so lower layers are hidden).
fn covers_frame(proj: &Project, lib: &Library, c: &crate::model::Clip, t: f64, x: &crate::anim::Xf) -> bool {
    if c.kind == ClipKind::Title || x.opacity < 0.999 || x.rot.rem_euclid(360.0) > 0.01 { return false; }
    if x.crop.iter().any(|v| *v > 0.0) { return false; }
    // effects that can make pixels transparent
    if c.fx.iter().any(|e| e.enabled && matches!(e.kind, FxKind::ChromaKey)) { return false; }
    // inside a transition the layer is partly transparent
    let local = t - c.start;
    if c.fade_in > 0.0 && local < c.fade_in as f64 { return false; }
    if c.fade_out > 0.0 && c.end() - t < c.fade_out as f64 { return false; }
    let Some(m) = c.media.and_then(|i| lib.items.get(i)) else { return false };
    if !m.ready || m.see_through { return false; }
    let (dw, dh) = m.disp_size();
    if dw == 0 || dh == 0 { return false; }
    let (w, h) = (proj.width as f32, proj.height as f32);
    let fit = (w / dw as f32).min(h / dh as f32) * x.zoom;
    let (hw, hh) = (dw as f32 * fit * 0.5, dh as f32 * fit * 0.5);
    let ctr = x.center();
    let (cx, cy) = (w * 0.5 + ctr[0], h * 0.5 - ctr[1]);
    // half a pixel of slack for rounding
    cx - hw <= 0.5 && cx + hw >= w - 0.5 && cy - hh <= 0.5 && cy + hh >= h - 0.5
}
