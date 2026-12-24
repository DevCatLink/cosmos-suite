//! Things the first picture needs that can be made while the window opens, each on its own thread.
//! `begin` runs first thing in `main`, `Runtime::new` collects the results.

use std::thread::{Builder, JoinHandle};

use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::audio::AudioOut;
use galaxy_gfx::{Device, Options, painter::Painter};
use crate::perf::mark;
use crate::render::Compositor;

/// Handed from the thread that made it to the one that uses it, and never used by both.
struct Moved<T>(T);
// SAFETY: the Direct3D device (multithread protected) and XAudio2 may be used from any thread. The
// immediate context and the voices are used by one thread at a time: the maker ends before the user starts.
unsafe impl<T> Send for Moved<T> {}

type Job<T> = JoinHandle<Moved<T>>;

fn job<T: 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> Option<Job<T>> {
    Builder::new().name(name.into()).spawn(move || Moved(f())).ok()
}

pub struct Graphics { pub device: Device, pub painter: Painter, pub comp: Compositor }

pub struct Prepared {
    graphics: Option<Job<Result<Graphics, String>>>,
    fonts: Option<Job<egui::FontDefinitions>>,
    media: Option<Job<()>>,
}

/// The device by itself. Media Foundation, the window and the compositor share it.
pub fn device() -> windows::core::Result<Device> {
    let d = Device::new(Options { video: true, fast: true, low_latency: false })?;
    crate::tune::init(d.video_memory);
    Ok(d)
}

fn make_graphics() -> Result<Graphics, String> {
    let device = device().map_err(|e| format!("Direct3D: {e}"))?;
    mark("graphics device");
    let painter = Painter::new(&device.device)?;
    let comp = Compositor::new(&device.device, &device.ctx)?;
    mark("shaders");
    Ok(Graphics { device, painter, comp })
}

fn start_media() { unsafe { let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL); } mark("media system"); }

pub fn begin() -> Prepared {
    Prepared {
        graphics: job("graphics", make_graphics),
        fonts: job("fonts", || { let f = crate::ui::fonts(); mark("fonts"); f }),
        media: job("media system", start_media),
    }
}

impl Prepared {
    // a thread that couldn't start or stopped early: do its work here
    pub fn graphics(&mut self) -> Result<Graphics, String> {
        self.graphics.take().and_then(|j| j.join().ok()).map_or_else(make_graphics, |m| m.0)
    }
    pub fn fonts(&mut self) -> egui::FontDefinitions {
        self.fonts.take().and_then(|j| j.join().ok()).map_or_else(crate::ui::fonts, |m| m.0)
    }
    /// Media Foundation runs: decoders and imports may start.
    pub fn media(&mut self) { if self.media.take().and_then(|j| j.join().ok()).is_none() { start_media(); } }
}

/// The sound device, opened after the first picture: that can take longer than everything else.
pub struct Sound(Option<Job<Option<AudioOut>>>);

impl Sound {
    pub fn begin() -> Self {
        Sound(job("sound", || { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } let a = AudioOut::new(); crate::wake(); a }))
    }
    /// Ready (or `wait`): the device, None if there is none. Only once.
    pub fn take(&mut self, wait: bool) -> Option<Option<AudioOut>> {
        if !self.0.as_ref().is_some_and(|j| wait || j.is_finished()) { return None; }
        Some(self.0.take()?.join().ok().and_then(|m| m.0))
    }
}
