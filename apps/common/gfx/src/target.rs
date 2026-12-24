//! A picture the app draws into and shows or encodes afterwards.

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// A texture that can be rendered to and sampled from.
#[derive(Default)]
pub struct RenderTarget {
    pub tex: Option<ID3D11Texture2D>,
    pub rtv: Option<ID3D11RenderTargetView>,
    pub srv: Option<ID3D11ShaderResourceView>,
    pub w: u32,
    pub h: u32,
}

impl RenderTarget {
    pub fn ensure(&mut self, device: &ID3D11Device, w: u32, h: u32) { self.ensure_as(device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM); }

    /// The same with another pixel format (a target keeps the one it was made with).
    pub fn ensure_as(&mut self, device: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT) {
        if self.tex.is_some() && self.w == w && self.h == h {
            return;
        }
        *self = RenderTarget::default();
        let d = D3D11_TEXTURE2D_DESC {
            Width: w.max(1),
            Height: h.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        unsafe {
            let mut tex = None;
            if device.CreateTexture2D(&d, None, Some(&mut tex)).is_err() {
                return;
            }
            let tex: ID3D11Texture2D = tex.unwrap();
            let mut rtv = None;
            let mut srv = None;
            let _ = device.CreateRenderTargetView(&tex, None, Some(&mut rtv));
            let _ = device.CreateShaderResourceView(&tex, None, Some(&mut srv));
            self.tex = Some(tex);
            self.rtv = rtv;
            self.srv = srv;
            self.w = w;
            self.h = h;
        }
    }
}
