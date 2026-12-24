//! Pictures on the graphics card: the ones the pipeline draws into, and the ones that come from memory.

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// A 2D texture with the views the pipeline needs. Render targets are recreated only when the
/// size or format changes, so the per-frame cost is zero.
#[derive(Default)]
pub struct Target {
    pub tex: Option<ID3D11Texture2D>,
    pub rtv: Option<ID3D11RenderTargetView>,
    pub srv: Option<ID3D11ShaderResourceView>,
    pub w: u32,
    pub h: u32,
    pub format: DXGI_FORMAT,
    pub mips: u32,
}

impl Target {
    /// Make sure the target exists with this size and format. `mips` > 1 adds a mip chain
    /// (GenerateMips-capable) for the photo source.
    pub fn ensure(&mut self, device: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT, mips: u32) -> bool {
        let (w, h) = (w.max(1), h.max(1));
        if self.tex.is_some() && self.w == w && self.h == h && self.format == format && self.mips == mips { return true; }
        *self = Target::default();
        let d = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: mips, ArraySize: 1, Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            MiscFlags: if mips > 1 { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
            ..Default::default()
        };
        unsafe {
            let mut tex = None;
            if device.CreateTexture2D(&d, None, Some(&mut tex)).is_err() { return false; }
            let tex: ID3D11Texture2D = tex.unwrap();
            let mut rtv = None;
            let mut srv = None;
            // the RTV addresses mip 0; the SRV sees the whole chain
            if device.CreateRenderTargetView(&tex, None, Some(&mut rtv)).is_err() { return false; }
            if device.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_err() { return false; }
            *self = Target { tex: Some(tex), rtv, srv, w, h, format, mips };
        }
        true
    }

    pub fn release(&mut self) { *self = Target::default(); }

    /// Bytes of GPU memory (for the performance read-out).
    pub fn bytes(&self) -> u64 {
        if self.tex.is_none() { return 0; }
        let bpp = match self.format {
            DXGI_FORMAT_R32G32B32A32_FLOAT => 16,
            DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_UNORM => 8,
            DXGI_FORMAT_R16_FLOAT | DXGI_FORMAT_R16_UNORM => 2,
            _ => 4,
        };
        let base = self.w as u64 * self.h as u64 * bpp;
        if self.mips > 1 { base * 4 / 3 } else { base }
    }
}

/// Immutable texture from CPU pixels (raw mosaic, decoded JPEG, placed images, curve LUTs).
pub fn texture(device: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT, data: &[u8], pitch: u32)
    -> std::result::Result<(ID3D11Texture2D, ID3D11ShaderResourceView), String>
{
    let d = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as _, SysMemPitch: pitch, SysMemSlicePitch: 0 };
    unsafe {
        let mut tex = None;
        device.CreateTexture2D(&d, Some(&init), Some(&mut tex)).map_err(|e| format!("texture {w}x{h}: {e}"))?;
        let tex: ID3D11Texture2D = tex.unwrap();
        let mut srv = None;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv)).map_err(|e| e.to_string())?;
        Ok((tex, srv.unwrap()))
    }
}
