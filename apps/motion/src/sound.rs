//! The sound of video layers: what is heard when (nested compositions included), a mixer that playback and
//! the render queue share, and playback on a thread of its own, so slow frames don't make it stutter.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::media::{Media, sound::AudioData};
use crate::model::{Comp, Layer, LayerKind, Project, Prop};

#[path = "../../common/media/speaker.rs"]
mod speaker;
use speaker::AudioOut;
pub use speaker::{RATE, to_i16};

const MAX_DEPTH: u32 = 8;
/// Samples between looks at an animated volume (~1.3 ms).
const VOL_BLOCK: usize = 64;
/// Fade at both ends of a layer, against clicks (seconds).
const EDGE: f64 = 0.004;

/// One stretch of one file, in the time of the composition that is played.
#[derive(Clone)]
pub struct Piece {
    data: Arc<AudioData>,
    from: f64,
    to: f64,
    /// Where the file begins, also when that is before `from`.
    zero: f64,
    /// Volumes of the layer and of those it is nested in (in %), each with the time its layer begins.
    volume: Vec<(Prop, f64)>,
}

/// Does this layer have a sound, switched on or not?
pub fn has_sound(proj: &Project, media: &Media, l: &Layer) -> bool { sounding(proj, media, l, 0) }
fn sounding(proj: &Project, media: &Media, l: &Layer, depth: u32) -> bool {
    match &l.kind {
        LayerKind::Footage { id } => media.get(*id).is_some_and(|f| f.sound.is_some() || f.sound_pending),
        LayerKind::Precomp { comp } => depth < MAX_DEPTH && proj.comp(*comp).is_some_and(|c| c.layers.iter().any(|l| sounding(proj, media, l, depth + 1))),
        _ => false,
    }
}

/// Everything that is heard in `comp`. Like in After Effects, a hidden layer is still heard: its sound has a switch of its own.
pub fn pieces(proj: &Project, media: &Media, comp: &Comp) -> Vec<Piece> {
    let mut out = Vec::new();
    collect(proj, &|id| media.get(id).and_then(|f| f.sound.clone()), comp, (0.0, 0.0, comp.duration), &[], 0, &mut out);
    out
}

fn collect(proj: &Project, file: &dyn Fn(u64) -> Option<Arc<AudioData>>, comp: &Comp, (base, from, to): (f64, f64, f64), volume: &[(Prop, f64)], depth: u32, out: &mut Vec<Piece>) {
    let solo = comp.layers.iter().any(|l| l.solo);
    for l in comp.layers.iter().filter(|l| l.audio && (l.solo || !solo)) {
        let zero = base + l.start;
        let (a, b) = ((base + l.in_pt).max(from), (base + l.out_pt).min(to));
        if b <= a { continue; }
        let volume = || { let mut v = volume.to_vec(); v.push((l.volume.clone(), zero)); v };
        match &l.kind {
            LayerKind::Footage { id } => {
                let Some(data) = file(*id) else { continue };
                let (a, b) = (a.max(zero), b.min(zero + data.frames() as f64 / RATE as f64));
                if b > a { out.push(Piece { data, from: a, to: b, zero, volume: volume() }); }
            }
            LayerKind::Precomp { comp: id } if depth < MAX_DEPTH && *id != comp.id => {
                if let Some(c) = proj.comp(*id) { collect(proj, file, c, (zero, a.max(zero), b.min(zero + c.duration)), &volume(), depth + 1, out); }
            }
            _ => {}
        }
    }
}

/// The sound of [t0, t0 + frames) into `out` (stereo, as loud as i16).
pub fn mix(pieces: &[Piece], t0: f64, frames: usize, out: &mut [f32]) {
    out[..frames * 2].fill(0.0);
    let rate = RATE as f64;
    let t1 = t0 + frames as f64 / rate;
    for p in pieces.iter().filter(|p| p.to > t0 && p.from < t1) {
        let (s, total) = (p.data.samples(), p.data.frames() as i64);
        let first = (((p.from - t0) * rate).round().max(0.0) as usize).min(frames);
        let last = (((p.to - t0) * rate).round().max(0.0) as usize).min(frames);
        let src = ((t0 - p.zero) * rate).round() as i64;
        let volume = |i: usize| p.volume.iter().fold(1.0, |g, (v, zero)| g * (v.at(t0 + i as f64 / rate - zero)[0] / 100.0).max(0.0));
        let moving = p.volume.iter().any(|v| v.0.animated());
        let mut i = first;
        while i < last {
            // an animated volume is looked at now and then, with a straight line in between
            let n = if moving { VOL_BLOCK.min(last - i) } else { last - i };
            let g0 = volume(i);
            let step = if moving { (volume(i + n) - g0) / n as f32 } else { 0.0 };
            for k in 0..n {
                let j = src + (i + k) as i64;
                if j < 0 || j >= total { continue; }
                let t = t0 + (i + k) as f64 / rate;
                let edge = ((t - p.from).min(p.to - t) / EDGE).clamp(0.0, 1.0) as f32;
                let g = (g0 + step * k as f32) * edge;
                let j = j as usize * 2;
                out[(i + k) * 2] += s[j] as f32 * g;
                out[(i + k) * 2 + 1] += s[j + 1] as f32 * g;
            }
            i += n;
        }
    }
}

// ---------------------------------------------------------------------------------------- playback

struct Speaker(AudioOut);
// XAudio2 may be used from any thread, and only the one that holds the lock uses it
unsafe impl Send for Speaker {}

#[derive(Default)]
struct State {
    pieces: Arc<Vec<Piece>>,
    out: Option<Speaker>,
    /// Play from this time, which was right at that moment.
    start: Option<(f64, Instant)>,
    playing: bool,
    quit: bool,
}

/// Plays what `set` gave it. The window keeps its own clock and only compares it with `clock`.
#[derive(Default)]
pub struct Player { state: Arc<(Mutex<State>, Condvar)>, thread: Option<std::thread::JoinHandle<()>>, any: bool }

impl Player {
    fn lock(&self) -> MutexGuard<'_, State> { self.state.0.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn set(&mut self, p: Vec<Piece>) { self.any = !p.is_empty(); self.lock().pieces = Arc::new(p); }
    /// Is there anything to hear?
    pub fn any(&self) -> bool { self.any }

    pub fn start(&mut self, t: f64) {
        { let mut s = self.lock(); s.start = Some((t, Instant::now())); s.playing = true; }
        if self.thread.is_none() {
            let state = self.state.clone();
            self.thread = std::thread::Builder::new().name("sound".into()).spawn(move || run(&state)).ok();
        }
        self.state.1.notify_all();
    }

    pub fn stop(&mut self) {
        let mut s = self.lock();
        (s.playing, s.start) = (false, None);
        if let Some(o) = &mut s.out { o.0.stop(); }
    }

    /// The time that is heard now. None while there is no sound device.
    pub fn clock(&self) -> Option<f64> {
        let s = self.lock();
        s.out.as_ref().filter(|o| s.start.is_none() && s.playing && !o.0.lost).map(|o| o.0.clock())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.lock().quit = true;
        self.state.1.notify_all();
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

fn run(state: &(Mutex<State>, Condvar)) {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut tried: Option<Instant> = None;
    loop {
        {
            let mut s = state.0.lock().unwrap_or_else(|e| e.into_inner());
            while !s.playing && !s.quit { s = state.1.wait(s).unwrap_or_else(|e| e.into_inner()); }
            if s.quit { s.out = None; return; }
            // headphones pulled out: go on with the next device, from where the picture is
            if s.out.as_ref().is_some_and(|o| o.0.lost) {
                let t = s.out.take().map_or(0.0, |o| o.0.clock());
                s.start.get_or_insert((t, Instant::now()));
            }
            if s.out.is_none() && tried.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                tried = Some(Instant::now());
                drop(s); // takes a moment, and the window mustn't wait for it
                let o = AudioOut::new().map(Speaker);
                s = state.0.lock().unwrap_or_else(|e| e.into_inner());
                s.out = o;
                if !s.playing { continue; }
            }
            let s = &mut *s;
            if let Some(o) = &mut s.out {
                if let Some((t, at)) = s.start.take() { o.0.start(t + at.elapsed().as_secs_f64()); }
                let p = s.pieces.clone();
                o.0.pump(|t, n, out| mix(&p, t, n, out));
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Key;

    /// One second: the left side counts up, the right side is silent.
    fn ramp(n: usize) -> Arc<AudioData> {
        let p = std::env::temp_dir().join(format!("motion-sound-{}-{n}.pcm", std::process::id()));
        std::fs::write(&p, (0..n).flat_map(|i| [(i % 30000) as i16, 0]).flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        Arc::new(AudioData::open(&p).unwrap())
    }
    fn layer(c: &Comp, id: u64, kind: LayerKind, start: f64, (a, b): (f64, f64)) -> Layer { let mut l = Layer::new(id, "x".into(), kind, c); (l.start, l.in_pt, l.out_pt) = (start, a, b); l }
    fn at(p: &[Piece], t: f64) -> f32 { let mut o = [0.0; 2]; mix(p, t, 1, &mut o); o[0] }

    #[test]
    fn nested_layers_are_heard_at_the_right_time() {
        let n = RATE as usize;
        let data = ramp(n);
        let mut inner = Comp::new(2, "in".into(), 100, 100, 30.0, 5.0);
        inner.layers.push(layer(&inner, 10, LayerKind::Footage { id: 7 }, 1.0, (1.25, 3.0))); // the file's first quarter is cut off
        let mut outer = Comp::new(1, "out".into(), 100, 100, 30.0, 10.0);
        let mut pre = layer(&outer, 11, LayerKind::Precomp { comp: 2 }, 2.0, (2.0, 3.5));
        pre.volume = Prop::f(50.0);
        outer.layers.push(pre);
        let mut proj = Project { name: "p".into(), comps: vec![outer, inner], footage: vec![], next_id: 20, open_comp: 1 };
        let get = |p: &Project| { let mut o = Vec::new(); collect(p, &|id| (id == 7).then(|| data.clone()), &p.comps[0], (0.0, 0.0, 10.0), &[], 0, &mut o); o };
        let v = get(&proj);
        assert_eq!(v.len(), 1);
        // file 0 is at 2 + 1 = 3 s; heard from 3.25 to 3.5 s at half volume
        assert_eq!((v[0].from, v[0].to, v[0].zero), (3.25, 3.5, 3.0));
        assert_eq!((at(&v, 3.2), at(&v, 3.3), at(&v, 3.6)), (0.0, (0.3f64 * RATE as f64).round() as f32 * 0.5, 0.0));
        // in blocks it is the same as sample by sample
        let mut block = vec![0.0; 2048];
        mix(&v, 3.3, 1024, &mut block);
        assert!((block[2 * 500] - at(&v, 3.3 + 500.0 / RATE as f64)).abs() < 1.0);
        // hidden is still heard, switched off or beside a soloed layer isn't
        proj.comps[0].layers[0].visible = false;
        assert_eq!(get(&proj).len(), 1);
        proj.comps[0].layers[0].audio = false;
        assert!(get(&proj).is_empty());
        proj.comps[0].layers[0].audio = true;
        let mut other = layer(&proj.comps[0], 12, LayerKind::Null, 0.0, (0.0, 1.0));
        other.solo = true;
        proj.comps[0].layers.push(other);
        assert!(get(&proj).is_empty());
    }

    #[test]
    fn volume_keys_fade() {
        let data = ramp(RATE as usize);
        let key = |t: f64, v: f32| Key { t, v: [v, 0.0, 0.0, 0.0], id: 0, i_in: Default::default(), i_out: Default::default(), e_in: Default::default(), e_out: Default::default(), tan_in: [0.0; 2], tan_out: [0.0; 2] };
        let mut vol = Prop::f(100.0);
        vol.keys = vec![key(0.0, 0.0), key(1.0, 100.0)];
        let p = [Piece { data, from: 0.0, to: 1.0, zero: 0.0, volume: vec![(vol, 0.0)] }];
        let mut o = vec![0.0; RATE as usize * 2];
        mix(&p, 0.0, RATE as usize, &mut o);
        for i in [12000usize, 24000, 29000] { let g = o[i * 2] / i as f32; assert!((g - i as f32 / RATE as f32).abs() < 0.12, "{i}: {g}"); }
        assert!(o[24000] < o[58000]);
    }
}
