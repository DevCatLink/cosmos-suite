//! GPU images shared by every window of the desktop (shell icons, album art, photo-frame pictures,
//! app icons). Each is a `TextureId::User(id)` that any surface's painter can draw.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use galaxy_gfx::Device;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;

/// A decoded, premultiplied RGBA image.
pub struct Image { pub w: u32, pub h: u32, pub rgba: Vec<u8> }

#[derive(Default)]
pub struct Textures {
    pub srv: HashMap<u64, ID3D11ShaderResourceView>,
    next: u64,
}

/// A GPU image and its size in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tex { pub id: egui::TextureId, pub w: u32, pub h: u32 }

impl Textures {
    pub fn upload(&mut self, dev: &Device, img: &Image) -> Option<Tex> {
        let srv = dev.texture(img.w, img.h, DXGI_FORMAT_R8G8B8A8_UNORM, &img.rgba)?;
        self.next += 1;
        self.srv.insert(self.next, srv);
        Some(Tex { id: egui::TextureId::User(self.next), w: img.w, h: img.h })
    }

    pub fn free(&mut self, t: Option<Tex>) {
        if let Some(Tex { id: egui::TextureId::User(u), .. }) = t { self.srv.remove(&u); }
    }

    /// All of them (the device they were made with is gone). Ids are never used twice.
    pub fn clear(&mut self) { self.srv.clear(); }

    pub fn len(&self) -> usize { self.srv.len() }
}
