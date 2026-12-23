//! GLES on the NativeActivity window (EGL through glutin), the video quad and egui.
//!
//! Video path, zero copies: MediaCodec renders into an AImageReader (GPU-sampled hardware
//! buffers); each new image becomes an EGLImage bound to a GL_TEXTURE_EXTERNAL_OES texture,
//! which the GPU samples directly (YUV -> RGB in the texture unit). Swap interval 0: a frame is
//! queued to the compositor the moment it is drawn.
//! Everything here is dropped when the window goes away (pause / screen off) and rebuilt on
//! the next window: no GL resources live in the background.

use std::ffi::{c_void, CStr};
use std::num::NonZeroU32;
use std::sync::Arc;

use glow::HasContext;
use glutin::config::{Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::{AsRawDisplay, Display, DisplayApiPreference, GlDisplay, RawDisplay};
use glutin::prelude::*;
use glutin::surface::{Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use ndk::media::image_reader::{AcquireResult, Image};
use ndk::native_window::NativeWindow;
use raw_window_handle::{AndroidDisplayHandle, HasWindowHandle, RawDisplayHandle};

use crate::decoder::Reader;

const EGL_NATIVE_BUFFER_ANDROID: u32 = 0x3140;
const EGL_IMAGE_PRESERVED_KHR: i32 = 0x30D2;
const EGL_NONE: i32 = 0x3038;
const EGL_TRUE: i32 = 1;
const GL_TEXTURE_EXTERNAL_OES: u32 = 0x8D65;

type GetClientBuf = unsafe extern "C" fn(*const c_void) -> *const c_void;
type CreateImage = unsafe extern "C" fn(*const c_void, *const c_void, u32, *const c_void, *const i32) -> *const c_void;
type DestroyImage = unsafe extern "C" fn(*const c_void, *const c_void) -> u32;
type ImageTarget = unsafe extern "C" fn(u32, *const c_void);

struct EglFns { get_buf: GetClientBuf, create: CreateImage, destroy: DestroyImage, target: ImageTarget, display: *const c_void }

const VS: &str = "#version 100\nattribute vec2 pos; uniform vec4 rect; varying vec2 uv;\nvoid main() { uv = pos; vec2 p = rect.xy + pos * rect.zw; gl_Position = vec4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0); }\n";
const FS: &str = "#version 100\n#extension GL_OES_EGL_image_external : require\nprecision mediump float; uniform samplerExternalOES tex; uniform float dim; varying vec2 uv;\nvoid main() { gl_FragColor = vec4(texture2D(tex, uv).rgb * dim, 1.0); }\n";

/// One shown (or previously shown) decoder image with its GL binding.
struct Shown { image: Option<Image>, egl_image: *const c_void }

pub struct Gfx {
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    _display: Display,
    pub gl: Arc<glow::Context>,
    pub painter: egui_glow::Painter,
    pub egui: egui::Context,
    egl: Option<EglFns>,
    prog: glow::Program,
    vbo: glow::Buffer,
    tex: glow::Texture,
    u_rect: Option<glow::UniformLocation>,
    u_dim: Option<glow::UniformLocation>,
    pub size: (u32, u32),
    cur: Option<Shown>,
    prev: Option<Shown>,
    /// Reader the images belong to; dropped after them (field order matters: images first).
    reader: Option<Arc<Reader>>,
}

impl Gfx {
    pub fn new(window: &NativeWindow) -> Result<Gfx, String> {
        let raw_win = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        let display = unsafe { Display::new(RawDisplayHandle::Android(AndroidDisplayHandle::new()), DisplayApiPreference::Egl) }.map_err(|e| e.to_string())?;
        let template = ConfigTemplateBuilder::new().with_alpha_size(8).compatible_with_native_window(raw_win).build();
        let config: Config = unsafe { display.find_configs(template) }.map_err(|e| e.to_string())?
            .reduce(|a, b| if b.num_samples() < a.num_samples() { b } else { a }).ok_or("no EGL config")?;
        let ctx_attrs = ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(Some(Version::new(3, 0)))).build(Some(raw_win));
        let not_current = unsafe { display.create_context(&config, &ctx_attrs) }.map_err(|e| e.to_string())?;
        let (w, h) = (window.width().max(1) as u32, window.height().max(1) as u32);
        let surf_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(raw_win, NonZeroU32::new(w).unwrap(), NonZeroU32::new(h).unwrap());
        let surface = unsafe { display.create_window_surface(&config, &surf_attrs) }.map_err(|e| e.to_string())?;
        let context = not_current.make_current(&surface).map_err(|e| e.to_string())?;
        let _ = surface.set_swap_interval(&context, SwapInterval::DontWait);
        let gl = Arc::new(unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) });
        let painter = egui_glow::Painter::new(gl.clone(), "", None, false).map_err(|e| e.to_string())?;
        let egl = unsafe {
            let f = |n: &CStr| display.get_proc_address(n);
            let (a, b, c, d) = (f(c"eglGetNativeClientBufferANDROID"), f(c"eglCreateImageKHR"), f(c"eglDestroyImageKHR"), f(c"glEGLImageTargetTexture2DOES"));
            let disp = match display.raw_display() { RawDisplay::Egl(p) => p, #[allow(unreachable_patterns)] _ => std::ptr::null() };
            (!a.is_null() && !b.is_null() && !c.is_null() && !d.is_null() && !disp.is_null()).then(|| EglFns {
                get_buf: std::mem::transmute::<*const c_void, GetClientBuf>(a), create: std::mem::transmute::<*const c_void, CreateImage>(b),
                destroy: std::mem::transmute::<*const c_void, DestroyImage>(c), target: std::mem::transmute::<*const c_void, ImageTarget>(d), display: disp,
            })
        };
        if egl.is_none() { log::error!("EGL image extensions missing: no video"); }
        let (prog, vbo, tex, u_rect, u_dim) = unsafe {
            let prog = gl.create_program()?;
            for (kind, src) in [(glow::VERTEX_SHADER, VS), (glow::FRAGMENT_SHADER, FS)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) { return Err(format!("shader: {}", gl.get_shader_info_log(s))); }
                gl.attach_shader(prog, s);
            }
            gl.bind_attrib_location(prog, 0, "pos");
            gl.link_program(prog);
            if !gl.get_program_link_status(prog) { return Err(format!("link: {}", gl.get_program_info_log(prog))); }
            let vbo = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let quad: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, std::slice::from_raw_parts(quad.as_ptr() as *const u8, 32), glow::STATIC_DRAW);
            let tex = gl.create_texture()?;
            gl.bind_texture(GL_TEXTURE_EXTERNAL_OES, Some(tex));
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            (prog, vbo, tex, gl.get_uniform_location(prog, "rect"), gl.get_uniform_location(prog, "dim"))
        };
        let egui = egui::Context::default();
        crate::ui::theme(&egui);
        Ok(Gfx { surface, context, _display: display, gl, painter, egui, egl, prog, vbo, tex, u_rect, u_dim, size: (w, h), cur: None, prev: None, reader: None })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if (w, h) == self.size || w == 0 || h == 0 { return; }
        self.surface.resize(&self.context, NonZeroU32::new(w).unwrap(), NonZeroU32::new(h).unwrap());
        self.size = (w, h);
    }

    fn release(&self, s: Shown) {
        if let Some(e) = &self.egl { if !s.egl_image.is_null() { unsafe { (e.destroy)(e.display, s.egl_image); } } }
        drop(s.image);
    }

    /// Take the newest decoded image, if any, and bind it to the video texture. Returns its frame id.
    pub fn take_frame(&mut self, reader: Option<Arc<Reader>>) -> Option<u32> {
        let r = reader?;
        if self.reader.as_ref().is_some_and(|old| !Arc::ptr_eq(old, &r)) {
            // a new stream: its reader replaces the old one (release old images first)
            if let Some(s) = self.prev.take() { self.release(s); }
            if let Some(s) = self.cur.take() { self.release(s); }
        }
        self.reader = Some(r.clone());
        let egl = self.egl.as_ref()?;
        let image = match r.r.acquire_latest_image() { Ok(AcquireResult::Image(i)) => i, _ => return None };
        let id = (image.timestamp().unwrap_or(0) / 1000) as u32;
        let hb = image.hardware_buffer().ok()?;
        let egl_image = unsafe {
            let cb = (egl.get_buf)(hb.as_ptr() as *const c_void);
            let attrs = [EGL_IMAGE_PRESERVED_KHR, EGL_TRUE, EGL_NONE];
            (egl.create)(egl.display, std::ptr::null(), EGL_NATIVE_BUFFER_ANDROID, cb, attrs.as_ptr())
        };
        if egl_image.is_null() { return None; }
        unsafe {
            self.gl.bind_texture(GL_TEXTURE_EXTERNAL_OES, Some(self.tex));
            (egl.target)(GL_TEXTURE_EXTERNAL_OES, egl_image);
        }
        // keep the previous image one more frame: the GPU may still be reading it
        if let Some(old) = self.prev.take() { self.release(old); }
        self.prev = self.cur.take();
        self.cur = Some(Shown { image: Some(image), egl_image });
        Some(id)
    }

    pub fn has_video(&self) -> bool { self.cur.is_some() }

    /// Drop all images and the reader (stream ended for good).
    pub fn clear_video(&mut self) {
        if let Some(s) = self.prev.take() { self.release(s); }
        if let Some(s) = self.cur.take() { self.release(s); }
        self.reader = None;
    }

    /// Clear, draw the video into `rect` (pixels), then egui on top, then present.
    pub fn draw(&mut self, rect: (f32, f32, f32, f32), dim: f32, ppp: f32, prims: &[egui::ClippedPrimitive], textures: &mut egui::TexturesDelta) {
        let (w, h) = self.size;
        let gl = &self.gl;
        unsafe {
            gl.viewport(0, 0, w as i32, h as i32);
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            if self.cur.is_some() {
                gl.disable(glow::BLEND);
                gl.use_program(Some(self.prog));
                gl.bind_vertex_array(None);
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                gl.enable_vertex_attrib_array(0);
                gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(GL_TEXTURE_EXTERNAL_OES, Some(self.tex));
                gl.uniform_4_f32(self.u_rect.as_ref(), rect.0 / w as f32, rect.1 / h as f32, rect.2 / w as f32, rect.3 / h as f32);
                gl.uniform_1_f32(self.u_dim.as_ref(), dim);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                gl.disable_vertex_attrib_array(0);
            }
        }
        self.painter.paint_and_update_textures([w, h], ppp, prims, textures);
        let _ = self.surface.swap_buffers(&self.context);
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        self.clear_video();
        self.painter.destroy();
        unsafe {
            self.gl.delete_program(self.prog);
            self.gl.delete_buffer(self.vbo);
            self.gl.delete_texture(self.tex);
        }
    }
}
