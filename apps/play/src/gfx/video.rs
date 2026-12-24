//! Draws a decoded video frame (NV12 or P010 texture straight from the hardware decoder, usually one
//! slice of its texture array) into the back buffer with one pixel shader: YUV → RGB with the
//! stream's matrix (BT.601/709/2020, limited/full range), letterboxed, bilinear scaled.
//! HDR10 streams on this SDR panel get a simple PQ → SDR tone map.
//! Zero CPU copies: shader views are made on the decoder's own textures (they are created with
//! the shader-resource bind flag); if a driver refuses that, a GPU-only CopySubresourceRegion into
//! a sampleable texture is the fallback.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use galaxy_gfx::compile;

const SHADER: &str = r#"
cbuffer CB : register(b0) { float4 rect; float4 m0; float4 m1; float4 m2; float4 opt; };
struct VOut { float4 pos : SV_Position; float2 uv : TEXCOORD; };
VOut vs(uint id : SV_VertexID) {
    float2 t = float2((id << 1) & 2, id & 2) * 0.5;      // (0,0) (1,0) (0,1) (1,1)
    VOut o;
    o.pos = float4(lerp(rect.x, rect.z, t.x), lerp(rect.y, rect.w, t.y), 0, 1);
    o.uv = t * opt.zw;                                     // opt.zw: visible part of the (aligned) texture
    return o;
}
Texture2D<float> ty : register(t0);
Texture2D<float2> tuv : register(t1);
SamplerState s0 : register(s0);
float3 pq_to_sdr(float3 e) {
    // SMPTE ST 2084 → linear (nits/10000), BT.2020 → BT.709, Reinhard to a 200-nit white, sRGB-ish gamma
    float m1 = 0.1593017578125, m2 = 78.84375, c1 = 0.8359375, c2 = 18.8515625, c3 = 18.6875;
    float3 p = pow(saturate(e), 1.0 / m2);
    float3 l = pow(max(p - c1, 0) / (c2 - c3 * p), 1.0 / m1) * 10000.0 / 200.0;
    float3x3 to709 = float3x3(1.6605, -0.5876, -0.0728, -0.1246, 1.1329, -0.0083, -0.0182, -0.1006, 1.1187);
    l = max(mul(to709, l), 0);
    l = l / (1 + l);
    return pow(l, 1.0 / 2.2);
}
float4 ps(VOut i) : SV_Target {
    float3 yuv = float3(ty.Sample(s0, i.uv), tuv.Sample(s0, i.uv));
    float3 rgb = float3(dot(m0.xyz, yuv) + m0.w, dot(m1.xyz, yuv) + m1.w, dot(m2.xyz, yuv) + m2.w);
    if (opt.x > 0.5) rgb = pq_to_sdr(rgb);
    return float4(saturate(rgb), 1);
}
"#;

/// Which colours the stream uses (from the decode unit / stream setup).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Colorimetry { pub space: u8, pub full_range: bool, pub hdr: bool }

pub struct VideoRenderer {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    smp: ID3D11SamplerState,
    rast: ID3D11RasterizerState,
    views: HashMap<(usize, u32), (ID3D11ShaderResourceView, ID3D11ShaderResourceView)>,
    /// Fallback copy target when decoder textures can't be sampled directly.
    copy: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, ID3D11ShaderResourceView, (u32, u32, DXGI_FORMAT))>,
    pub copies: bool,
}

/// Rows of the YUV → RGB matrix (with range expansion and offsets folded in).
fn matrix(c: Colorimetry) -> [[f32; 4]; 3] {
    let (kr, kb) = match c.space { 0 => (0.299, 0.114), 2 => (0.2627, 0.0593), _ => (0.2126, 0.0722) };
    let kg = 1.0 - kr - kb;
    let (ys, yo, cs, co) = if c.full_range { (1.0, 0.0, 1.0, 128.0 / 255.0) } else { (255.0 / 219.0, 16.0 / 255.0, 255.0 / 224.0, 128.0 / 255.0) };
    let row = |b: f32, cc: f32| [ys, b, cc, -ys * yo - b * co - cc * co];
    [
        row(0.0, 2.0 * (1.0 - kr) * cs),
        row(-2.0 * kb * (1.0 - kb) / kg * cs, -2.0 * kr * (1.0 - kr) / kg * cs),
        row(2.0 * (1.0 - kb) * cs, 0.0),
    ]
}

impl VideoRenderer {
    pub fn new(device: &ID3D11Device) -> Result<Self, String> {
        let vsb = compile(SHADER, "vs", "vs_4_0")?;
        let psb = compile(SHADER, "ps", "ps_4_0")?;
        unsafe {
            let (mut vs, mut ps, mut cb, mut smp, mut rast) = (None, None, None, None, None);
            device.CreateVertexShader(&vsb, None, Some(&mut vs)).map_err(|e| e.to_string())?;
            device.CreatePixelShader(&psb, None, Some(&mut ps)).map_err(|e| e.to_string())?;
            let bd = D3D11_BUFFER_DESC { ByteWidth: 80, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
            device.CreateBuffer(&bd, None, Some(&mut cb)).map_err(|e| e.to_string())?;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            device.CreateSamplerState(&sd, Some(&mut smp)).map_err(|e| e.to_string())?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            device.CreateRasterizerState(&rd, Some(&mut rast)).map_err(|e| e.to_string())?;
            Ok(VideoRenderer { vs: vs.unwrap(), ps: ps.unwrap(), cb: cb.unwrap(), smp: smp.unwrap(), rast: rast.unwrap(),
                views: HashMap::new(), copy: None, copies: false })
        }
    }

    /// Forget cached views (the decoder was re-created).
    pub fn reset(&mut self) { self.views.clear(); self.copy = None; self.copies = false; }

    fn plane_views(device: &ID3D11Device, tex: &ID3D11Texture2D, slice: u32, array: bool, ten_bit: bool)
        -> windows::core::Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)>
    {
        let mk = |fmt: DXGI_FORMAT| -> windows::core::Result<ID3D11ShaderResourceView> {
            let mut d = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: fmt, ..Default::default() };
            if array {
                d.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DARRAY;
                d.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_SRV { MostDetailedMip: 0, MipLevels: 1, FirstArraySlice: slice, ArraySize: 1 };
            } else {
                d.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D;
                d.Anonymous.Texture2D = D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 };
            }
            let mut v = None;
            unsafe { device.CreateShaderResourceView(tex, Some(&d), Some(&mut v))? };
            Ok(v.unwrap())
        };
        // a view's format picks the plane of an NV12/P010 texture: R8/R16 = luma, R8G8/R16G16 = chroma
        if ten_bit { Ok((mk(DXGI_FORMAT_R16_UNORM)?, mk(DXGI_FORMAT_R16G16_UNORM)?)) }
        else { Ok((mk(DXGI_FORMAT_R8_UNORM)?, mk(DXGI_FORMAT_R8G8_UNORM)?)) }
    }

    /// Shader views for one decoded frame (cached per texture + slice).
    fn views_for(&mut self, device: &ID3D11Device, ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, slice: u32)
        -> Option<(ID3D11ShaderResourceView, ID3D11ShaderResourceView, (u32, u32))>
    {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut desc) };
        let ten = desc.Format == DXGI_FORMAT_P010;
        let key = (tex.as_raw() as usize, slice);
        if !self.copies {
            if let Some((y, uv)) = self.views.get(&key) { return Some((y.clone(), uv.clone(), (desc.Width, desc.Height))); }
            let sampleable = desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0;
            if sampleable {
                if let Ok((y, uv)) = Self::plane_views(device, tex, slice, desc.ArraySize > 1, ten) {
                    if self.views.len() > 64 { self.views.clear(); }
                    self.views.insert(key, (y.clone(), uv.clone()));
                    return Some((y, uv, (desc.Width, desc.Height)));
                }
            }
            self.copies = true; // this driver's decoder textures can't be sampled: GPU copy from now on
            crate::sys::shell::log("video: decoder textures not sampleable, using GPU copy");
        }
        let want = (desc.Width, desc.Height, desc.Format);
        if self.copy.as_ref().map(|c| c.3) != Some(want) {
            let d = D3D11_TEXTURE2D_DESC { Width: desc.Width, Height: desc.Height, MipLevels: 1, ArraySize: 1, Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
            let mut t = None;
            unsafe { device.CreateTexture2D(&d, None, Some(&mut t)).ok()? };
            let t: ID3D11Texture2D = t?;
            let (y, uv) = Self::plane_views(device, &t, 0, false, ten).ok()?;
            self.copy = Some((t, y, uv, want));
        }
        let c = self.copy.as_ref()?;
        unsafe { ctx.CopySubresourceRegion(&c.0, 0, 0, 0, 0, tex, slice, None) };
        Some((c.1.clone(), c.2.clone(), (desc.Width, desc.Height)))
    }

    /// Draw `tex[slice]` (content size `w`×`h`) letterboxed into the `target` size.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, device: &ID3D11Device, ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, target: (u32, u32),
                tex: &ID3D11Texture2D, slice: u32, w: u32, h: u32, col: Colorimetry) -> Option<[f32; 4]>
    {
        let (y, uv, (tw, th)) = self.views_for(device, ctx, tex, slice)?;
        let (sw, sh) = (target.0 as f32, target.1 as f32);
        let scale = (sw / w as f32).min(sh / h as f32);
        let (dw, dh) = (w as f32 * scale, h as f32 * scale);
        let (x0, y0) = ((sw - dw) / 2.0, (sh - dh) / 2.0);
        let px = [x0, y0, x0 + dw, y0 + dh];
        let m = matrix(col);
        let cbv: [f32; 20] = [
            x0 / sw * 2.0 - 1.0, 1.0 - y0 / sh * 2.0, (x0 + dw) / sw * 2.0 - 1.0, 1.0 - (y0 + dh) / sh * 2.0,
            m[0][0], m[0][1], m[0][2], m[0][3], m[1][0], m[1][1], m[1][2], m[1][3], m[2][0], m[2][1], m[2][2], m[2][3],
            if col.hdr { 1.0 } else { 0.0 }, 0.0, w as f32 / tw as f32, h as f32 / th as f32,
        ];
        unsafe {
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            if ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map)).is_ok() {
                std::ptr::copy_nonoverlapping(cbv.as_ptr() as *const u8, map.pData as *mut u8, 80);
                ctx.Unmap(&self.cb, 0);
            }
            ctx.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 1.0]);
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: sw, Height: sh, MinDepth: 0.0, MaxDepth: 1.0 };
            ctx.RSSetViewports(Some(&[vp]));
            ctx.RSSetState(&self.rast);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(y), Some(uv)]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            ctx.Draw(4, 0);
            ctx.PSSetShaderResources(0, Some(&[None, None]));
        }
        Some(px)
    }
}
