//! Things the first picture needs that can be made while the window opens, each on its own thread.
//! `begin` runs first thing in `main`, `Runtime::new` collects the results.

use std::thread::{Builder, JoinHandle};

use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};

use galaxy_gfx::{Device, Options, painter::Painter};
use crate::perf::mark;
use crate::render::Compositor;

/// Handed from the thread that made it to the one that uses it, and never used by both.
struct Moved<T>(T);
// SAFETY: the Direct3D device is multithread protected; its context and the Direct2D objects are
// used by one thread at a time, because the maker has ended before the user starts.
unsafe impl<T> Send for Moved<T> {}

type Job<T> = JoinHandle<Moved<T>>;

fn job<T: 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> Option<Job<T>> {
    Builder::new().name(name.into()).spawn(move || Moved(f())).ok()
}

pub struct Graphics { pub device: Device, pub painter: Painter, pub comp: Compositor }

/// Media Foundation decodes on the same device, and rendering wants the fast graphics chip.
const GRAPHICS: Options = Options { video: true, fast: true, low_latency: false };

/// The graphics device and everything on it that doesn't need the window.
fn make_graphics() -> Result<Graphics, String> { graphics_on(Device::new(GRAPHICS)) }

/// The same after the device was lost. Fails while the driver is still being replaced.
pub fn renew_graphics() -> Result<Graphics, String> { graphics_on(Device::hardware(GRAPHICS)) }

fn graphics_on(device: windows::core::Result<Device>) -> Result<Graphics, String> {
    let device = device.map_err(|e| format!("Direct3D: {e}"))?;
    mark("graphics device");
    let painter = Painter::new(&device.device)?;
    let comp = Compositor::new(&device.device, &device.ctx)?;
    mark("shaders");
    Ok(Graphics { device, painter, comp })
}

fn start_media() { unsafe { let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL); } mark("media system"); }

pub struct Prepared {
    graphics: Option<Job<Result<Graphics, String>>>,
    fonts: Option<Job<egui::FontDefinitions>>,
    media: Option<Job<()>>,
}

pub fn begin() -> Prepared {
    Prepared {
        graphics: job("graphics", make_graphics),
        fonts: job("fonts", || { let f = crate::ui::fonts(1); mark("fonts"); f }),
        media: job("media system", start_media),
    }
}

impl Prepared {
    // a thread that couldn't start: do its work here
    pub fn graphics(&mut self) -> Result<Graphics, String> {
        self.graphics.take().and_then(|j| j.join().ok()).map_or_else(make_graphics, |m| m.0)
    }
    pub fn fonts(&mut self) -> egui::FontDefinitions {
        self.fonts.take().and_then(|j| j.join().ok()).map_or_else(|| crate::ui::fonts(1), |m| m.0)
    }
    /// Media Foundation runs: decoders and imports may start.
    pub fn media(&mut self) { if self.media.take().and_then(|j| j.join().ok()).is_none() { start_media(); } }
}
