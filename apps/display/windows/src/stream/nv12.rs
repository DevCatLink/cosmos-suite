//! BGRA -> NV12 (BT.709 limited range) on the GPU, scaling on the way if the stream is smaller
//! than the source. Adapted from Cosmos Studio's export path (copied, not shared): the encoder
//! gets its native format straight from video memory, no readback through the CPU.

use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// NV12 surfaces in flight to the hardware encoder.
pub const RING: usize = 4;

const HLSL: &str = r#"
Texture2D src : register(t0); SamplerState smp : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs(uint id : SV_VertexID) { VO o; float2 p = float2((id << 1) & 2, id & 2); o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o; }
float ps_y(VO i) : SV_Target { float3 c = saturate(src.SampleLevel(smp, i.uv, 0).rgb); return (16.0 + dot(c, float3(46.559, 156.629, 15.812))) / 255.0; }
float2 ps_uv(VO i) : SV_Target {
    float3 c = saturate(src.SampleLevel(smp, i.uv, 0).rgb);
    float u = 128.0 + dot(c, float3(-25.664, -86.336, 112.0));
    float v = 128.0 + dot(c, float3(112.0, -101.730, -10.270));
    return float2(u, v) / 255.0;
}
"#;

pub struct Nv12 {
    pub tex: Vec<ID3D11Texture2D>,
    rtv_y: Vec<ID3D11RenderTargetView>,
    rtv_uv: Vec<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    smp: ID3D11SamplerState,
    pub w: u32,
    pub h: u32,
    next: usize,
}

impl Nv12 {
    pub fn new(device: &ID3D11Device, w: u32, h: u32) -> Result<Self, String> {
        let e = |r: windows::core::Error| format!("NV12: {}", r.message());
        unsafe {
            let sup = device.CheckFormatSupport(DXGI_FORMAT_NV12).map_err(e)?;
            if sup & D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32 == 0 { return Err("NV12 render targets not supported".into()); }
            let mut td = D3D11_TEXTURE2D_DESC {
                Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                // VIDEO_ENCODER lets some hardware encoders read the surface without a copy
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_VIDEO_ENCODER.0) as u32, ..Default::default()
            };
            let (mut tex, mut rtv_y, mut rtv_uv) = (Vec::new(), Vec::new(), Vec::new());
            for _ in 0..RING {
                let mut t = None;
                if device.CreateTexture2D(&td, None, Some(&mut t)).is_err() {
                    td.BindFlags = D3D11_BIND_RENDER_TARGET.0 as u32;
                    device.CreateTexture2D(&td, None, Some(&mut t)).map_err(e)?;
                }
                let t: ID3D11Texture2D = t.unwrap();
                for (fmt, out) in [(DXGI_FORMAT_R8_UNORM, &mut rtv_y), (DXGI_FORMAT_R8G8_UNORM, &mut rtv_uv)] {
                    let rd = D3D11_RENDER_TARGET_VIEW_DESC { Format: fmt, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
                    let mut v = None;
                    device.CreateRenderTargetView(&t, Some(&rd), Some(&mut v)).map_err(e)?;
                    out.push(v.unwrap());
                }
                tex.push(t);
            }
            let vsb = crate::gfx::compile(HLSL, "vs", "vs_5_0")?;
            let yb = crate::gfx::compile(HLSL, "ps_y", "ps_5_0")?;
            let uvb = crate::gfx::compile(HLSL, "ps_uv", "ps_5_0")?;
            let (mut vs, mut ps_y, mut ps_uv) = (None, None, None);
            device.CreateVertexShader(&vsb, None, Some(&mut vs)).map_err(e)?;
            device.CreatePixelShader(&yb, None, Some(&mut ps_y)).map_err(e)?;
            device.CreatePixelShader(&uvb, None, Some(&mut ps_uv)).map_err(e)?;
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default()
            };
            let mut smp = None;
            device.CreateSamplerState(&sd, Some(&mut smp)).map_err(e)?;
            Ok(Nv12 { tex, rtv_y, rtv_uv, vs: vs.unwrap(), ps_y: ps_y.unwrap(), ps_uv: ps_uv.unwrap(), smp: smp.unwrap(), w, h, next: 0 })
        }
    }

    /// Convert `src` into the next ring surface and return it.
    pub fn convert(&mut self, ctx: &ID3D11DeviceContext, src: &ID3D11ShaderResourceView) -> ID3D11Texture2D {
        let slot = self.next;
        self.next = (self.next + 1) % RING;
        unsafe {
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShaderResources(0, Some(&[Some(src.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.RSSetState(None);
            for (rtv, ps, vw, vh) in [(&self.rtv_y[slot], &self.ps_y, self.w, self.h), (&self.rtv_uv[slot], &self.ps_uv, self.w / 2, self.h / 2)] {
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: vw as f32, Height: vh as f32, MaxDepth: 1.0, ..Default::default() }]));
                ctx.PSSetShader(ps, None);
                ctx.Draw(3, 0);
            }
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
        self.tex[slot].clone()
    }
}
