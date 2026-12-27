//! Develops raw photos for Cosmos Gallery, without a window: `GalaxyPhoto.exe --develop-serve`.
//!
//! Gallery writes one JSON request per line to our standard input; answers are JSON lines on
//! standard output (a preview's line is followed by its BGRA pixels). When the input closes, a
//! running export is finished and the program ends. The photos themselves and the edits saved
//! next to them are never written to.

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::json;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::doc::{self, Doc, Preset};
use crate::render::export::{Job, Settings};
use crate::render::{Engine, Pass, Source, Targets};
use crate::{app, color, decode, geom};

pub const FLAG: &str = "--develop-serve";
/// The name of the look that changes nothing.
const ORIGINAL: &str = "Original";

/// The sliders Gallery shows. Everything else in a look (curves, colour mixer, …) comes from the
/// look they started from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Sliders {
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    warmth: f32,
    vibrance: f32,
    saturation: f32,
    clarity: f32,
    sharpen: f32,
    noise: f32,
    vignette: f32,
    grain: f32,
}

impl Sliders {
    fn of(p: &Preset) -> Self {
        Sliders {
            exposure: p.tone.exposure, contrast: p.tone.contrast, highlights: p.tone.highlights, shadows: p.tone.shadows, warmth: p.warmth,
            vibrance: p.tone.vibrance, saturation: p.tone.saturation, clarity: p.detail.clarity, sharpen: p.detail.sharpen, noise: p.detail.nr_luma,
            vignette: p.effects.vignette, grain: p.effects.grain,
        }
    }
    fn put(&self, p: &mut Preset) {
        let c = |v: f32, lo: f32| if v.is_finite() { v.clamp(lo, 1.0) } else { 0.0 };
        p.tone.exposure = if self.exposure.is_finite() { self.exposure.clamp(-5.0, 5.0) } else { 0.0 };
        p.tone.contrast = c(self.contrast, -1.0);
        p.tone.highlights = c(self.highlights, -1.0);
        p.tone.shadows = c(self.shadows, -1.0);
        p.warmth = c(self.warmth, -1.0);
        p.tone.vibrance = c(self.vibrance, -1.0);
        p.tone.saturation = c(self.saturation, -1.0);
        p.detail.clarity = c(self.clarity, -1.0);
        p.detail.sharpen = c(self.sharpen, 0.0);
        p.detail.nr_luma = c(self.noise, 0.0);
        p.effects.vignette = c(self.vignette, -1.0);
        p.effects.grain = c(self.grain, 0.0);
    }
}

/// A look by name (own looks can share a name with a built-in one) with the sliders' values.
#[derive(Clone, Debug, Deserialize)]
struct Look { name: String, own: bool, sliders: Sliders }

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Looks,
    /// The whole photo, at most `w` x `h` pixels.
    Preview { id: u64, path: PathBuf, look: Look, w: u32, h: u32 },
    Save { name: String, look: Look },
    Delete { name: String },
    /// New JPEGs next to the photos, or in `folder`.
    Export { paths: Vec<PathBuf>, look: Look, quality: f32, #[serde(default)] folder: String },
    Cancel,
}

fn original() -> Preset { Preset::from_develop(ORIGINAL, &doc::Develop::default()) }

/// The look's settings with the sliders' values. A look that was deleted meanwhile is an error, not a plain photo.
fn resolve(look: &Look) -> Result<Preset, String> {
    let all = if look.own { doc::user_presets() } else { doc::builtin_presets() };
    let mut p = if !look.own && look.name == ORIGINAL { original() } else {
        all.into_iter().find(|p| p.name == look.name).ok_or_else(|| format!("The look “{}” doesn't exist any more.", look.name))?
    };
    look.sliders.put(&mut p);
    Ok(p)
}

fn say(v: serde_json::Value) { say_with(v, &[]); }

/// Nobody reading any more isn't a reason to stop an export.
fn say_with(v: serde_json::Value, bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}").and_then(|_| out.write_all(bytes)).and_then(|_| out.flush());
}

fn looks() -> serde_json::Value {
    let row = |p: &Preset, own: bool| json!({ "name": p.name, "own": own, "sliders": Sliders::of(p) });
    let mut v = vec![row(&original(), false)];
    v.extend(doc::builtin_presets().iter().map(|p| row(p, false)));
    v.extend(doc::user_presets().iter().map(|p| row(p, true)));
    json!({ "looks": v })
}

fn name_of(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

/// Decode a photo for the GPU; its document has the crop, layers and white balance saved in Cosmos
/// Photo, if any. Also: its as-shot temperature and whether it had saved edits.
fn load(engine: &mut Engine, path: &Path) -> Result<(Source, Doc, f32, bool), String> {
    let d = decode::decode(path, 16384)?;
    let saved = doc::load_sidecar(path)?;
    let neutral = app::neutral_for(d.cam.as_ref(), &d.meta);
    let shown = engine.source.take();
    let r = engine.load_source(d);
    let new = engine.source.take();
    engine.source = shown;
    r?;
    let edited = saved.is_some();
    let temp = neutral.tone.temp;
    let doc = saved.unwrap_or(Doc { develop: neutral, ..Default::default() });
    Ok((new.ok_or("no graphics memory")?, doc, temp, edited))
}

struct Shown { path: PathBuf, stamp: Option<SystemTime>, doc: Doc, temp: f32, edited: bool }

struct Export { queue: VecDeque<PathBuf>, total: usize, look: Preset, settings: Settings, job: Option<(Job, String)>, saved: Vec<PathBuf>, errors: Vec<String>, notes: Vec<String> }

struct Server { engine: Engine, shown: Option<Shown>, tg: Targets, staging: Option<(ID3D11Texture2D, u32, u32)>, export: Option<Export> }

impl Server {
    fn preview(&mut self, id: u64, path: &Path, look: &Look, max: (u32, u32)) -> Result<(), String> {
        let look = resolve(look)?;
        let stamp = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if self.shown.as_ref().is_none_or(|s| s.path != path || s.stamp != stamp) {
            self.shown = None;
            self.engine.source = None; // free it before the next one is loaded
            self.engine.forget_images();
            let (src, doc, temp, edited) = load(&mut self.engine, path)?;
            self.engine.source = Some(src);
            self.shown = Some(Shown { path: path.into(), stamp, doc, temp, edited });
        }
        let (Some(shown), Some(src)) = (&self.shown, &self.engine.source) else { return Err("no photo".into()) };
        let mut doc = shown.doc.clone();
        look.apply(&mut doc.develop, shown.temp);
        let g = &doc.develop.geom;
        let (sw, sh) = (src.w as f64, src.h as f64);
        let (ow, oh) = geom::out_size(g, sw, sh);
        let s = (max.0.clamp(16, 4096) as f64 / ow as f64).min(max.1.clamp(16, 4096) as f64 / oh as f64).min(1.0);
        let (w, h) = (((ow as f64 * s) as u32).max(1), ((oh as f64 * s) as u32).max(1));
        let o_from_t = color::Aff::scale(1.0 / s, 1.0 / s);
        let pass = Pass { w, h, s_from_t: geom::source_from_out(g, sw, sh).then_after(&o_from_t), o_from_t, out: (ow as f64, oh as f64) };
        let comp = self.engine.render(&doc, &pass, &mut self.tg, None).ok_or("Not enough graphics memory for the preview.")?;
        if !self.engine.output(&mut self.tg, comp, DXGI_FORMAT_B8G8R8A8_UNORM, None, false, false) || !self.engine.staging_copy(&self.tg.out, &mut self.staging) {
            return Err("The preview couldn't be drawn.".into());
        }
        let Some((st, ..)) = &self.staging else { return Err("no preview".into()) };
        let row = w as usize * 4;
        let mut px = Vec::with_capacity(row * h as usize);
        // SAFETY: the mapped texture has `h` rows of `pitch` bytes, each at least `row` bytes long
        let ok = self.engine.read_staging(st, true, &mut |p, pitch| for y in 0..h as usize { px.extend_from_slice(unsafe { std::slice::from_raw_parts(p.add(y * pitch), row) }); });
        if !ok { return Err("The preview couldn't be read.".into()); }
        say_with(json!({ "preview": id, "w": w, "h": h, "bytes": px.len(), "edited": shown.edited }), &px);
        Ok(())
    }

    fn handle(&mut self, r: Request) {
        match r {
            Request::Looks => say(looks()),
            Request::Preview { id, path, look, w, h } => if let Err(e) = self.preview(id, &path, &look, (w, h)) { say(json!({ "failed": id, "error": e })); },
            Request::Save { name, look } => {
                let name = name.trim().to_string();
                let r = resolve(&look).and_then(|p| doc::save_user_preset(&Preset { name: name.clone(), ..p }).map_err(|e| e.to_string()));
                say(match r { Ok(()) => json!({ "saved_look": name }), Err(e) => json!({ "error": format!("Couldn't save the look: {e}") }) });
                say(looks());
            }
            Request::Delete { name } => { doc::delete_user_preset(&name); say(looks()); }
            Request::Export { paths, look, quality, folder } => {
                if self.export.is_some() { say(json!({ "error": "Photos are already being saved." })); return; }
                match resolve(&look) {
                    Ok(look) => {
                        // the preview's memory is needed for the photos now
                        self.shown = None;
                        self.engine.source = None;
                        self.tg.release();
                        let settings = Settings { quality, folder, ..Default::default() };
                        self.export = Some(Export { total: paths.len(), queue: paths.into(), look, settings, job: None, saved: Vec::new(), errors: Vec::new(), notes: Vec::new() });
                    }
                    Err(e) => say(json!({ "finished": { "saved": [], "errors": [e], "notes": [], "cancelled": false } })),
                }
            }
            // dropping the job deletes its half-written file
            Request::Cancel => if let Some(e) = self.export.take() { finished(e, true); },
        }
    }

    /// One step of the export: load the next photo, or render and write one band.
    fn step(&mut self) {
        let Some(e) = &mut self.export else { return };
        if let Some((mut job, name)) = e.job.take() {
            match job.step(&mut self.engine) {
                Ok(true) => {
                    say(json!({ "progress": (e.total - e.queue.len() - 1) as f32 + job.progress(), "total": e.total }));
                    e.job = Some((job, name));
                }
                Ok(false) => {
                    let missing = job.missing_images(&self.engine);
                    if !missing.is_empty() { e.notes.push(format!("{name}: the placed image {} couldn't be opened", missing.join(", "))); }
                    if job.no_camera_data { e.notes.push(format!("{name}: saved without the date, camera and lens")); }
                    e.saved.push(job.path.clone());
                }
                Err(m) => e.errors.push(format!("{name}: {m}")),
            }
            return;
        }
        let Some(path) = e.queue.pop_front() else {
            if let Some(e) = self.export.take() { finished(e, false); }
            return;
        };
        say(json!({ "progress": e.total - e.queue.len() - 1, "total": e.total }));
        let name = name_of(&path);
        self.engine.forget_images();
        let job = load(&mut self.engine, &path).and_then(|(src, mut doc, temp, _)| {
            e.look.apply(&mut doc.develop, temp);
            Job::begin(&self.engine, &doc, Some(src), &e.settings, &path)
        });
        match job { Ok(j) => e.job = Some((j, name)), Err(m) => e.errors.push(format!("{name}: {m}")) }
    }
}

fn finished(e: Export, cancelled: bool) {
    say(json!({ "finished": { "saved": e.saved, "errors": e.errors, "notes": e.notes, "cancelled": cancelled } }));
}

/// While sliders are dragged previews are asked for faster than they're drawn: only the newest counts.
fn drop_old_previews(q: &mut VecDeque<Request>) {
    let newest = q.iter().rposition(|r| matches!(r, Request::Preview { .. }));
    let mut i = 0;
    q.retain(|r| { let keep = !matches!(r, Request::Preview { .. }) || Some(i) == newest; i += 1; keep });
}

/// Our standard input as a file, and no standard input for anyone else: while a thread waits for a
/// request, Windows lets every other question about that handle wait too, and each DLL that's
/// loaded later (graphics driver, image codecs) asks one when it starts.
fn take_input() -> Result<std::fs::File, String> {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, SetStdHandle};
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE).ok().filter(|h| !h.is_invalid() && !h.0.is_null()).ok_or("There is no input: this is only for Cosmos Gallery.")?;
        SetStdHandle(STD_INPUT_HANDLE, Default::default()).map_err(|e| e.to_string())?;
        Ok(std::fs::File::from_raw_handle(h.0))
    }
}

pub fn run() {
    if let Err(e) = serve() { say(json!({ "fatal": e })); }
}

fn serve() -> Result<(), String> {
    galaxy_gfx::shader_cache::init(app::data_dir().join("shaders"));
    let (tx, rx): (_, Receiver<Request>) = channel();
    let input = take_input()?;
    std::thread::Builder::new().name("requests".into()).spawn(move || {
        for line in std::io::BufReader::new(input).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() { continue; }
            match serde_json::from_str(&line) {
                Ok(r) => if tx.send(r).is_err() { break; },
                Err(e) => say(json!({ "error": format!("Unknown request: {e}") })),
            }
        }
    }).map_err(|e| e.to_string())?;
    let gfx = galaxy_gfx::Device::new(galaxy_gfx::Options { fast: true, ..Default::default() }).map_err(|e| format!("Direct3D: {e}"))?;
    let engine = Engine::new(&gfx.device, &gfx.ctx).map_err(|e| format!("Photo engine: {e}"))?;
    let mut s = Server { engine, shown: None, tg: Targets::default(), staging: None, export: None };
    let mut queue = VecDeque::new();
    let mut open = true;
    loop {
        // nothing to do: sleep until the next request
        if open && queue.is_empty() && s.export.is_none() {
            match rx.recv() { Ok(r) => queue.push_back(r), Err(_) => open = false }
        }
        while open {
            match rx.try_recv() { Ok(r) => queue.push_back(r), Err(TryRecvError::Empty) => break, Err(TryRecvError::Disconnected) => open = false }
        }
        drop_old_previews(&mut queue);
        if let Some(r) = queue.pop_front() { s.handle(r); } else if s.export.is_some() { s.step(); } else if !open { return Ok(()); }
        if gfx.lost() { return Err("The graphics driver was restarted.".into()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        let p = |id| serde_json::from_value::<Request>(json!({ "op": "preview", "id": id, "path": "a.srw", "w": 10, "h": 10, "look": { "name": "Film", "own": false, "sliders": { "exposure": 0.5 } } })).unwrap();
        let mut q: VecDeque<Request> = [p(1), Request::Looks, p(2), Request::Cancel, p(3)].into();
        drop_old_previews(&mut q);
        assert!(matches!(&q.make_contiguous()[..], [Request::Looks, Request::Cancel, Request::Preview { id: 3, .. }]));
    }

    #[test]
    fn sliders_keep_the_rest_of_the_look() {
        let film = doc::builtin_presets().into_iter().find(|p| p.name == "Film").unwrap();
        // untouched sliders give the same look
        let mut same = film.clone();
        Sliders::of(&film).put(&mut same);
        assert_eq!(serde_json::to_value(&same).unwrap(), serde_json::to_value(&film).unwrap());
        // a moved one changes only its own value; nonsense is limited
        let p = resolve(&Look { name: "Film".into(), own: false, sliders: Sliders { exposure: 99.0, grain: f32::NAN, ..Sliders::of(&film) } }).unwrap();
        assert_eq!((p.tone.exposure, p.effects.grain), (5.0, 0.0));
        assert_eq!(p.tone.curves, film.tone.curves);
        assert!(resolve(&Look { name: "Gone".into(), own: false, sliders: Sliders::default() }).is_err());
        assert_eq!(Sliders::of(&resolve(&Look { name: ORIGINAL.into(), own: false, sliders: Sliders::default() }).unwrap()), Sliders::default());
    }
}
