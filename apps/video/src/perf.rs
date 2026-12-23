//! Performance test mode (`--perf` or GALAXY_PERF=1): one JSON line per second in
//! %LOCALAPPDATA%\GalaxyStudio\Video\perf.jsonl. Off by default (then nothing here runs).
//!
//! Extra switches for the keyframe test:
//! - `--perf-anim`: animate 6 values (position X/Y, zoom, rotation, opacity, first effect
//!   parameter or crop) on every picture clip of the opened project, in memory only (not saved).
//! - `--perf-export`: export the project (1080p H.264) into the temp folder, log the seconds, close.
//! - `--perf-play`: start playback as soon as all media is ready and loop it.
//!
//! Per line: start-up to first frame, UI frame time avg/p95, program render CPU time avg/p95,
//! working set, our CPU %, and while playing: how far the playhead moved per wall second
//! (`realtime`, 1.0 = real time), program frames shown per second vs the project frame rate, and
//! the cost of evaluating every animated value once (`anim_eval_us`).

use std::io::Write;
use std::time::Instant;

use crate::anim::{Chan, Ease, Prop};
use crate::model::{ClipKind, Project};

/// Milliseconds from process start to each step of the start, for the first line of the log.
static STEPS: std::sync::Mutex<Vec<(&str, f32)>> = std::sync::Mutex::new(Vec::new());

/// Note that a step of the start is done.
pub fn mark(step: &'static str) {
    let ms = crate::START.get_or_init(Instant::now).elapsed().as_secs_f32() * 1000.0;
    if let Ok(mut s) = STEPS.lock() { s.push((step, ms)); }
}

pub struct Perf {
    file: Option<std::fs::File>,
    pub anim: bool,
    pub play: bool,
    /// `--perf-export`: when the export began, once it has.
    pub export: Option<Option<Instant>>,
    start: Instant,
    first_frame_ms: Option<f32>,
    frames: Vec<f32>,
    renders: Vec<f32>,
    last: Instant,
    cpu: (u64, Instant),
    play_t: Option<f64>,
}

fn cpu_time() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::*;
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |x: FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
    f(k) + f(u)
}

impl Perf {
    pub fn new(start: Instant) -> Self {
        let args: Vec<String> = std::env::args().collect();
        let on = args.iter().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
        let file = on.then(|| {
            let d = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("Video");
            let _ = std::fs::create_dir_all(&d);
            std::fs::OpenOptions::new().create(true).append(true).open(d.join("perf.jsonl")).ok()
        }).flatten();
        Perf {
            anim: on && args.iter().any(|a| a == "--perf-anim"), play: on && args.iter().any(|a| a == "--perf-play"),
            export: (on && args.iter().any(|a| a == "--perf-export")).then_some(None),
            file, start, first_frame_ms: None, frames: Vec::new(), renders: Vec::new(), last: Instant::now(),
            cpu: (cpu_time(), Instant::now()), play_t: None,
        }
    }

    /// Where to export to; None when that is done.
    pub fn export_step(&mut self) -> Option<std::path::PathBuf> {
        match self.export.take() {
            Some(None) => {
                self.export = Some(Some(Instant::now()));
                Some(std::env::temp_dir().join("galaxy-studio-perf-export.mp4"))
            }
            Some(Some(t)) => {
                let line = serde_json::json!({ "app": "Video", "export": { "seconds": t.elapsed().as_secs_f32() } });
                if let Some(f) = &mut self.file { let _ = writeln!(f, "{line}"); }
                None
            }
            None => None,
        }
    }

    pub fn frame(&mut self, ms: f32) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(self.start.elapsed().as_secs_f32() * 1000.0); }
        if self.file.is_some() { self.frames.push(ms); }
    }

    pub fn render(&mut self, ms: f32) { if self.file.is_some() { self.renders.push(ms); } }

    /// Write a line once a second. Returns true while perf mode wants 1 s wake-ups.
    pub fn tick(&mut self, proj: &Project, playing: bool, playhead: f64) -> bool {
        let Some(f) = &mut self.file else { return false };
        let dt = self.last.elapsed().as_secs_f64();
        if dt < 1.0 { return true; }
        self.last = Instant::now();
        let stats = |v: &mut Vec<f32>| {
            let mut v = std::mem::take(v);
            v.sort_by(|a, b| a.total_cmp(b));
            let avg = if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
            let p95 = v.get(((v.len() as f32 * 0.95) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(0.0);
            (v.len(), avg, p95)
        };
        let (nf, favg, fp95) = stats(&mut self.frames);
        let (nr, ravg, rp95) = stats(&mut self.renders);
        let now = cpu_time();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f32;
        let cpu = (now - self.cpu.0) as f32 / 1e7 / self.cpu.1.elapsed().as_secs_f32().max(0.001) / cores * 100.0;
        self.cpu = (now, Instant::now());
        let realtime = match (playing, self.play_t) { (true, Some(p0)) if playhead >= p0 => Some((playhead - p0) / dt), _ => None };
        self.play_t = playing.then_some(playhead);
        let animated: usize = proj.clips.iter().map(|c| c.anim_chans().len()).sum();
        let line = serde_json::json!({
            "app": "Video", "v": env!("CARGO_PKG_VERSION"), "t": self.start.elapsed().as_secs_f32(), "start_ms": self.first_frame_ms,
            "frames": nf, "frame_avg_ms": favg, "frame_p95_ms": fp95, "ws_mb": crate::working_set_mb(), "cpu_pct": cpu,
            "ops": {
                "playing": playing, "realtime": realtime, "program_frames": nr, "project_fps": proj.fps,
                "render_avg_ms": ravg, "render_p95_ms": rp95, "animated_values": animated, "anim_eval_us": eval_cost_us(proj, playhead),
            },
        });
        let steps = STEPS.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
        if !steps.is_empty() { let _ = writeln!(f, "{}", serde_json::json!({ "app": "Video", "start_steps_ms": steps })); }
        let _ = writeln!(f, "{line}");
        true
    }
}

/// Microseconds to evaluate every animated value of every clip at one frame (averaged over 200).
fn eval_cost_us(p: &Project, t: f64) -> f64 {
    let fps = p.fps.max(1.0);
    let t0 = Instant::now();
    let mut acc = 0.0f32;
    for i in 0..200 {
        let tt = t + i as f64 / fps;
        for c in &p.clips {
            let lf = c.local_frame(tt, fps);
            let x = c.xf(lf);
            acc += x.pos[0] + x.zoom + x.opacity;
            for k in 0..c.fx.len() { acc += c.fx_params(k, lf)[0]; }
            acc += c.value(Chan::Clip(Prop::Volume), lf);
        }
    }
    std::hint::black_box(acc);
    t0.elapsed().as_secs_f64() * 1e6 / 200.0
}

/// `--perf-anim`: 6 animated values with mixed eases on every picture clip (in memory only).
pub fn animate_for_test(p: &mut Project) {
    let fps = p.fps.max(1.0);
    for c in p.clips.iter_mut().filter(|c| matches!(c.kind, ClipKind::Video | ClipKind::Title)) {
        let last = c.last_frame(fps);
        let sixth = if c.fx.is_empty() { Chan::Clip(Prop::CropL) } else { Chan::Fx(0, 0) };
        let (lo, hi) = match sixth { Chan::Fx(..) => (c.base(sixth), c.base(sixth) * 0.5), _ => (0.0, 0.1) };
        let vals: [(Chan, [f32; 3]); 6] = [
            (Chan::Clip(Prop::PosX), [-200.0, 150.0, 0.0]), (Chan::Clip(Prop::PosY), [80.0, -60.0, 0.0]),
            (Chan::Clip(Prop::Scale), [1.0, 1.3, 1.1]), (Chan::Clip(Prop::Rotation), [-5.0, 5.0, 0.0]),
            (Chan::Clip(Prop::Opacity), [0.6, 1.0, 0.8]), (sixth, [lo, hi, lo]),
        ];
        for (ch, v) in vals {
            if c.animated(ch) { continue; }
            c.toggle_anim(ch, 0);
            c.set_value(ch, 0, v[0]);
            c.set_value(ch, last / 2, v[1]);
            c.set_value(ch, last, v[2]);
        }
        c.set_ease_at(&[0], Ease::Out);
        c.set_ease_at(&[last / 2], Ease::InOut);
        c.set_ease_at(&[last], Ease::In);
    }
}
