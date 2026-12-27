//! Drawing a scene on the graphics chip. Every source is one rectangle with one shader; captured
//! screens, windows and camera pictures are sampled where they are, nothing is copied through main
//! memory. The same drawing goes to the canvas (what is recorded and streamed) or straight to the
//! smaller preview when nothing is.

use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::core::Interface;

use super::model::GreenScreen;
use crate::imaging::Bgra;
use crate::rec::gpu::{rtv, srv, tex2d};

const HLSL: &str = r#"
cbuffer C : register(b0) { float4 rect; float4 uvr; float4 color; float4 size; float4 opt; float4 key; float4 tune; float4 texel; };
Texture2D tex : register(t0);
Texture2D<float2> chroma : register(t1);
SamplerState lin : register(s0);
struct VO { float4 pos : SV_Position; float2 q : TEXCOORD0; };
VO vs(uint id : SV_VertexID) {
    VO o; o.q = float2(id & 1, id >> 1);
    float2 p = lerp(rect.xy, rect.zw, o.q);
    o.pos = float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1);
    return o;
}
float2 cbcr(float3 c) { return float2(dot(c, float3(-0.1687, -0.3313, 0.5)), dot(c, float3(0.5, -0.4187, -0.0813))); }
// Green screen. key: the colour's cb and cr, distance up to which it goes, width of the soft edge.
// The brightness of the screen doesn't matter, so shadows and folds go too.
float4 cut(float4 c) {
    float2 k = cbcr(c.rgb);
    float d = distance(k, key.xy);
    // near the edge, take the screen's reflection out of what stays
    float2 dir = key.xy / max(length(key.xy), 0.001);
    k -= dir * max(dot(k, dir), 0) * (1 - smoothstep(key.z + key.w, key.z + key.w + 0.15, d));
    float y = dot(c.rgb, float3(0.299, 0.587, 0.114));
    float3 clean = saturate(y + float3(1.402 * k.y, -0.3441 * k.x - 0.7141 * k.y, 1.772 * k.x));
    return float4(clean, 1) * c.a * smoothstep(key.z, key.z + key.w, d);
}
// tune: brightness, contrast, saturation, sharpness. Colours are premultiplied before and after.
float4 adjust(float4 c) {
    float a = max(c.a, 0.0001);
    float3 x = (c.rgb / a - 0.5) * (tune.y > 0 ? 1 + 2 * tune.y : 1 + tune.y) + 0.5 + tune.x * 0.5;
    float y = dot(x, float3(0.299, 0.587, 0.114));
    return float4(saturate(lerp(y.xxx, x, tune.z > 0 ? 1 + 2 * tune.z : 1 + tune.z)) * c.a, c.a);
}
float4 pixel(float2 uv) {
    float4 c = color;
    if (opt.x > 2.5) {        // camera or video: NV12, limited; BT.601, 4 = BT.709
        float y = (tex.SampleLevel(lin, uv, 0).r - 0.0625) * 1.164;
        float2 u = chroma.SampleLevel(lin, uv, 0) - 0.5;
        c = opt.x > 3.5 ? float4(saturate(float3(y + 1.793 * u.y, y - 0.213 * u.x - 0.533 * u.y, y + 2.112 * u.x)), 1)
                        : float4(saturate(float3(y + 1.596 * u.y, y - 0.392 * u.x - 0.813 * u.y, y + 2.017 * u.x)), 1);
    } else if (opt.x > 1.5) { // display: no usable alpha
        c = float4(tex.SampleLevel(lin, uv, 0).rgb, 1);
    } else if (opt.x > 0.5) { // window, picture, text: premultiplied
        c = tex.SampleLevel(lin, uv, 0);
    }
    return c;
}
// size: width, height, corner radius in pixels, upside down. opt: kind, opacity, mirror, green screen.
// texel: to the next pixel, for sharpening (0 = nothing to adjust)
float4 ps(VO i) : SV_Target {
    float2 q = i.q;
    if (opt.z > 0.5) q.x = 1 - q.x;
    if (size.w > 0.5) q.y = 1 - q.y;
    float2 uv = lerp(uvr.xy, uvr.zw, q);
    float4 c = pixel(uv);
    [branch] if (tune.w > 0) {
        float2 a = min(uvr.xy, uvr.zw), b = max(uvr.xy, uvr.zw);
        float3 n = pixel(clamp(uv + float2(texel.x, 0), a, b)).rgb + pixel(clamp(uv - float2(texel.x, 0), a, b)).rgb
                 + pixel(clamp(uv + float2(0, texel.y), a, b)).rgb + pixel(clamp(uv - float2(0, texel.y), a, b)).rgb;
        c.rgb = clamp(c.rgb + (c.rgb - n * 0.25) * tune.w * 2, 0, c.a);
    }
    if (opt.w > 0.5) c = cut(c);
    if (texel.z > 0.5) c = adjust(c);
    float a = opt.y;
    if (size.z > 0) {
        float2 d = abs((i.q - 0.5) * size.xy) - size.xy * 0.5 + size.z;
        a *= saturate(0.5 - (length(max(d, 0)) + min(max(d.x, d.y), 0) - size.z));
    }
    return c * a;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Cb { rect: [f32; 4], uv: [f32; 4], color: [f32; 4], size: [f32; 4], opt: [f32; 4], key: [f32; 4], tune: [f32; 4], texel: [f32; 4] }

#[derive(Clone)]
pub enum Fill {
    Color([f32; 3]),
    /// Premultiplied alpha.
    Picture(ID3D11ShaderResourceView),
    Opaque(ID3D11ShaderResourceView),
    /// Brightness, colour, and whether the colours are those of HD video.
    Nv12(ID3D11ShaderResourceView, ID3D11ShaderResourceView, bool),
}

/// One rectangle: where (canvas fractions), which part of the picture, corner radius as a fraction
/// of the shorter side (0.5 = circle).
#[derive(Clone)]
pub struct Layer {
    pub rect: [f32; 4], pub uv: [f32; 4], pub fill: Fill, pub radius: f32, pub opacity: f32,
    /// Sideways, upside down.
    pub flip: (bool, bool),
    pub key: Option<GreenScreen>,
    /// Brightness, contrast, saturation, sharpness (`Adjust::colours`).
    pub tune: Option<[f32; 4]>,
    /// Size of the whole texture, for sharpening.
    pub px: (u32, u32),
}

impl Layer {
    pub fn new(rect: [f32; 4], uv: [f32; 4], fill: Fill) -> Layer { Layer { rect, uv, fill, radius: 0.0, opacity: 1.0, flip: (false, false), key: None, tune: None, px: (1, 1) } }
    /// All of a picture over the whole canvas.
    pub fn whole(fill: Fill) -> Layer { Layer::new([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0], fill) }
}

/// What the shader needs of a green screen setting.
fn key(k: &GreenScreen) -> [f32; 4] {
    let [r, g, b] = k.color.map(|c| c as f32 / 255.0);
    let (cb, cr) = (-0.1687 * r - 0.3313 * g + 0.5 * b, 0.5 * r - 0.4187 * g - 0.0813 * b);
    [cb, cr, k.strength.clamp(0.0, 1.0) * 0.4, 0.005 + k.soft.clamp(0.0, 1.0) * 0.3]
}

pub struct Canvas { pub tex: ID3D11Texture2D, pub rtv: ID3D11RenderTargetView, pub srv: ID3D11ShaderResourceView, pub w: u32, pub h: u32, pub shared: isize }

pub struct Renderer {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    smp: ID3D11SamplerState,
    blend: ID3D11BlendState,
    rast: ID3D11RasterizerState,
    cb: ID3D11Buffer,
}

fn e(r: windows::core::Error) -> String { format!("GPU: {} (0x{:08X})", r.message(), r.code().0) }

impl Renderer {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Renderer, String> {
        unsafe {
            let (mut vs, mut ps, mut smp, mut blend, mut rast, mut cb) = (None, None, None, None, None, None);
            device.CreateVertexShader(&galaxy_gfx::compile(HLSL, "vs", "vs_4_0")?, None, Some(&mut vs)).map_err(e)?;
            device.CreatePixelShader(&galaxy_gfx::compile(HLSL, "ps", "ps_4_0")?, None, Some(&mut ps)).map_err(e)?;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            device.CreateSamplerState(&sd, Some(&mut smp)).map_err(e)?;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            device.CreateBlendState(&bd, Some(&mut blend)).map_err(e)?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            device.CreateRasterizerState(&rd, Some(&mut rast)).map_err(e)?;
            let bd = D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<Cb>() as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            device.CreateBuffer(&bd, None, Some(&mut cb)).map_err(e)?;
            Ok(Renderer { device: device.clone(), ctx: ctx.clone(), vs: vs.unwrap(), ps: ps.unwrap(), smp: smp.unwrap(), blend: blend.unwrap(), rast: rast.unwrap(), cb: cb.unwrap() })
        }
    }

    /// `shared`: the window's own graphics device can open it by its handle.
    pub fn canvas(&self, w: u32, h: u32, shared: bool) -> Result<Canvas, String> {
        let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
        let misc = if shared { D3D11_RESOURCE_MISC_SHARED.0 as u32 } else { 0 };
        let tex = tex2d(&self.device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, bind, 0, misc).map_err(e)?;
        let handle = if shared { unsafe { tex.cast::<IDXGIResource>().and_then(|r| r.GetSharedHandle()) }.map_err(e)?.0 as isize } else { 0 };
        Ok(Canvas { rtv: rtv(&self.device, &tex, DXGI_FORMAT_B8G8R8A8_UNORM).map_err(e)?, srv: srv(&self.device, &tex).map_err(e)?, tex, w, h, shared: handle })
    }

    pub fn upload(&self, img: &Bgra) -> Option<ID3D11ShaderResourceView> {
        let d = D3D11_TEXTURE2D_DESC { Width: img.w, Height: img.h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: img.px.as_ptr() as _, SysMemPitch: img.w * 4, SysMemSlicePitch: 0 };
        let mut t = None;
        unsafe { self.device.CreateTexture2D(&d, Some(&init), Some(&mut t)).ok()?; }
        srv(&self.device, &t?).ok()
    }

    pub fn view(&self, tex: &ID3D11Texture2D) -> Option<ID3D11ShaderResourceView> { srv(&self.device, tex).ok() }

    pub fn copy(&self, from: &Canvas, to: &Canvas) { unsafe { self.ctx.CopyResource(&to.tex, &from.tex); } }

    /// Draw `layers` back to front on black. Always starts with a clear, so a tile-based chip
    /// (Adreno) never has to load the old picture from memory first.
    pub fn draw(&self, to: &Canvas, layers: impl Iterator<Item = Layer>) {
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(to.rtv.clone())]), None);
            c.ClearRenderTargetView(&to.rtv, &[0.0, 0.0, 0.0, 1.0]);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: to.w as f32, Height: to.h as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.RSSetState(&self.rast);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.IASetInputLayout(None);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            c.OMSetBlendState(&self.blend, None, 0xffff_ffff);
            for l in layers {
                let [x, y, w, h] = l.rect;
                let (pw, ph) = (w * to.w as f32, h * to.h as f32);
                let (kind, color, views) = match l.fill {
                    Fill::Color([r, g, b]) => (0.0, [r, g, b, 1.0], [None, None]),
                    Fill::Picture(v) => (1.0, [0.0; 4], [Some(v), None]),
                    Fill::Opaque(v) => (2.0, [0.0; 4], [Some(v), None]),
                    Fill::Nv12(a, b, hd) => (if hd { 4.0 } else { 3.0 }, [0.0; 4], [Some(a), Some(b)]),
                };
                let cb = Cb { rect: [x, y, x + w, y + h], uv: l.uv, color, size: [pw, ph, l.radius * pw.min(ph), l.flip.1 as u8 as f32],
                    opt: [kind, l.opacity, l.flip.0 as u8 as f32, l.key.is_some() as u8 as f32], key: l.key.as_ref().map(key).unwrap_or_default(),
                    // a picture shown smaller is sharpened in the size it is seen
                    tune: l.tune.unwrap_or_default(), texel: [((l.uv[2] - l.uv[0]).abs() / pw.max(1.0)).max(1.0 / l.px.0.max(1) as f32), ((l.uv[3] - l.uv[1]).abs() / ph.max(1.0)).max(1.0 / l.px.1.max(1) as f32), l.tune.is_some() as u8 as f32, 0.0] };
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                if c.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_err() { continue; }
                std::ptr::copy_nonoverlapping(&cb, m.pData as *mut Cb, 1);
                c.Unmap(&self.cb, 0);
                c.PSSetShaderResources(0, Some(&views));
                c.Draw(4, 0);
            }
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None, None]));
        }
    }

    /// The picture on a canvas, in main memory.
    pub fn read(&self, c: &Canvas) -> Option<Bgra> {
        let st = tex2d(&self.device, c.w, c.h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0).ok()?;
        let mut px = vec![0u8; (c.w * c.h * 4) as usize];
        unsafe {
            self.ctx.CopyResource(&st, &c.tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            for (y, row) in px.chunks_exact_mut(c.w as usize * 4).enumerate() { std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), row.as_mut_ptr(), row.len()); }
            self.ctx.Unmap(&st, 0);
        }
        for p in px.chunks_exact_mut(4) { p[3] = 255; }
        Some(Bgra { w: c.w, h: c.h, px })
    }

    pub fn flush(&self) { unsafe { self.ctx.Flush(); } }
}

/// A camera's or video's two textures (brightness and colour), refilled for every picture.
pub struct CamTex { y: (ID3D11Texture2D, ID3D11ShaderResourceView), uv: (ID3D11Texture2D, ID3D11ShaderResourceView), pub w: u32, pub h: u32, pub hd: bool }

impl CamTex {
    pub fn new(r: &Renderer, w: u32, h: u32) -> Option<CamTex> {
        let mk = |fmt, w, h| {
            let t = tex2d(&r.device, w, h, fmt, D3D11_USAGE_DYNAMIC, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_CPU_ACCESS_WRITE.0 as u32, 0).ok()?;
            let v = srv(&r.device, &t).ok()?;
            Some((t, v))
        };
        Some(CamTex { y: mk(DXGI_FORMAT_R8_UNORM, w, h)?, uv: mk(DXGI_FORMAT_R8G8_UNORM, w / 2, h / 2)?, w, h, hd: false })
    }
    pub fn fill(&self) -> Fill { Fill::Nv12(self.y.1.clone(), self.uv.1.clone(), self.hd) }
    pub fn upload(&self, r: &Renderer, nv12: &[u8]) {
        let (w, n) = (self.w as usize, (self.w * self.h) as usize);
        if nv12.len() < n * 3 / 2 { return; }
        for (t, src) in [(&self.y.0, &nv12[..n]), (&self.uv.0, &nv12[n..n * 3 / 2])] {
            unsafe {
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                if r.ctx.Map(t, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_err() { continue; }
                for (y, row) in src.chunks_exact(w).enumerate() { std::ptr::copy_nonoverlapping(row.as_ptr(), (m.pData as *mut u8).add(y * m.RowPitch as usize), w); }
                r.ctx.Unmap(t, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A canvas and a picture of ten pixel wide stripes. None: no graphics where the tests run.
    fn stripes(colours: &[[u8; 3]], h: u32) -> Option<(Renderer, Canvas, ID3D11ShaderResourceView)> {
        let (mut dev, mut ctx) = (None, None);
        unsafe { D3D11CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)) }.ok()?;
        let r = Renderer::new(&dev.unwrap(), &ctx.unwrap()).unwrap();
        let w = colours.len() as u32 * 10;
        let mut px = Vec::new();
        for _ in 0..h { for k in colours { for _ in 0..10 { px.extend([k[2], k[1], k[0], 255]); } } }
        let (c, pic) = (r.canvas(w, h, false).unwrap(), r.upload(&Bgra { w, h, px }).unwrap());
        Some((r, c, pic))
    }
    fn at(r: &Renderer, c: &Canvas, x: u32, y: u32) -> [u8; 3] { let b = r.read(c).unwrap(); let p = &b.px[((y * c.w + x) * 4) as usize..]; [p[2], p[1], p[0]] }
    fn near(a: [u8; 3], b: [u8; 3]) { assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 4), "{a:?} instead of {b:?}"); }

    /// Green in light and shadow becomes the background, everything else stays as it was.
    #[test]
    fn green_screen() {
        // green, green in shadow, skin, white, dark blue, red
        let colours = [[0, 177, 64], [10, 120, 48], [224, 172, 140], [255, 255, 255], [30, 40, 90], [200, 30, 30]];
        let Some((r, c, pic)) = stripes(&colours, 10) else { return };
        let front = Layer { key: Some(GreenScreen::default()), ..Layer::whole(Fill::Opaque(pic)) };
        r.draw(&c, [Layer::whole(Fill::Color([1.0, 0.0, 1.0])), front].into_iter());
        for i in 0..6 { near(at(&r, &c, i * 10 + 5, 5), if i < 2 { [255, 0, 255] } else { colours[i as usize] }); }
    }

    #[test]
    fn adjustments() {
        let colours = [[200, 100, 50], [64, 64, 64], [192, 192, 192], [0, 0, 0]];
        let Some((r, c, pic)) = stripes(&colours, 10) else { return };
        let base = Layer { px: (40, 10), ..Layer::whole(Fill::Opaque(pic)) };
        let show = |l: Layer| r.draw(&c, [l].into_iter());
        let tune = |t: [f32; 4]| Layer { tune: Some(t), ..base.clone() };
        show(tune([0.0, 0.0, 0.0, 0.0]));
        near(at(&r, &c, 5, 5), colours[0]);
        show(tune([0.2, 0.0, 0.0, 0.0]));
        near(at(&r, &c, 15, 5), [90, 90, 90]);
        show(tune([0.0, 0.5, 0.0, 0.0]));
        near(at(&r, &c, 15, 5), [0, 0, 0]);
        near(at(&r, &c, 25, 5), [255, 255, 255]);
        // no colour: only the brightness is left
        show(tune([0.0, 0.0, -1.0, 0.0]));
        near(at(&r, &c, 5, 5), [124, 124, 124]);
        // sharper: more difference at an edge, none on a plain area
        show(tune([0.0, 0.0, 0.0, 0.5]));
        near(at(&r, &c, 15, 5), [64, 64, 64]);
        assert!(at(&r, &c, 19, 5)[0] < 50 && at(&r, &c, 20, 5)[0] > 210);
        show(Layer { flip: (true, false), ..base.clone() });
        near(at(&r, &c, 35, 5), colours[0]);
        // the third stripe alone, over everything
        show(Layer { uv: [0.5, 0.0, 0.75, 1.0], ..base.clone() });
        near(at(&r, &c, 2, 5), colours[2]);
        near(at(&r, &c, 37, 5), colours[2]);
    }
}
