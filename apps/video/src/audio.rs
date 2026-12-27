//! Timeline audio: a mixer, shared by playback (speaker.rs) and export.
//! Mixing runs on the UI thread in small chunks, so the project is never shared across threads.

use crate::media::Library;
use crate::anim::{Chan, Prop};
use crate::model::*;

#[path = "../../common/media/speaker.rs"]
mod speaker;
pub use speaker::{AudioOut, RATE, to_i16};

/// Samples between volume keyframe evaluations (~1.3 ms).
const VOL_BLOCK: usize = 64;

/// Add timeline audio for [t0, t0 + frames) into `out` (stereo interleaved f32).
pub fn mix(proj: &Project, lib: &Library, t0: f64, frames: usize, out: &mut [f32]) {
    out[..frames * 2].fill(0.0);
    let t1 = t0 + frames as f64 / RATE as f64;
    let solo_none = true;
    for c in &proj.clips {
        if c.kind != ClipKind::Audio || !c.enabled || c.end() <= t0 || c.start >= t1 { continue; }
        let tr = &proj.tracks[c.track];
        if tr.mute && solo_none { continue; }
        let Some(m) = c.media.and_then(|i| lib.items.get(i)) else { continue };
        let Some(a) = &m.audio else { continue };
        let s = a.samples();
        let total = a.frames() as i64;
        let first = (((c.start.max(t0) - t0) * RATE as f64).round() as usize).min(frames);
        let last = (((c.end().min(t1) - t0) * RATE as f64).round() as usize).min(frames);
        let at = c.src_at(t0 + first as f64 / RATE as f64) * RATE as f64;
        let src0 = at.round() as i64;
        // changed speed: read between the samples (the pitch follows the speed, like a tape)
        let rate = c.rate();
        let resample = (rate - 1.0).abs() > 1e-9;
        let fi = c.fade_in.max(0.0) as f64;
        let fo = c.fade_out.max(0.0) as f64;
        // keyframed volume: evaluated every VOL_BLOCK samples and ramped linearly in between
        // (smooth, no zipper noise, a few curve evaluations per chunk; identical in export)
        let vol_keys = c.keys(Chan::Clip(Prop::Volume));
        let fps = proj.fps.max(1.0);
        let vol_at = |i: usize| crate::anim::eval(vol_keys, (t0 + i as f64 / RATE as f64 - c.start) * fps);
        let mut ramp = (usize::MAX, 0.0f32, 0.0f32); // (block start, gain at start, gain step per sample)
        for i in first..last {
            let pos = at + (i - first) as f64 * rate;
            let si = if resample { pos.floor() as i64 } else { src0 + (i - first) as i64 };
            if si < 0 || si >= total { continue; }
            let t = t0 + i as f64 / RATE as f64;
            let mut g = if vol_keys.is_empty() { c.volume } else {
                let b0 = i - (i - first) % VOL_BLOCK;
                if ramp.0 != b0 { let (g0, g1) = (vol_at(b0), vol_at(b0 + VOL_BLOCK)); ramp = (b0, g0, (g1 - g0) / VOL_BLOCK as f32); }
                ramp.1 + ramp.2 * (i - b0) as f32
            };
            if fi > 0.0 && t - c.start < fi { g *= ((t - c.start) / fi) as f32; }
            if fo > 0.0 && c.end() - t < fo { g *= ((c.end() - t) / fo) as f32; }
            let k = si as usize * 2;
            if resample {
                let f = (pos - si as f64) as f32;
                let n = if si + 1 < total { k + 2 } else { k };
                out[i * 2] += (s[k] as f32 * (1.0 - f) + s[n] as f32 * f) * g;
                out[i * 2 + 1] += (s[k + 1] as f32 * (1.0 - f) + s[n + 1] as f32 * f) * g;
                continue;
            }
            out[i * 2] += s[k] as f32 * g;
            out[i * 2 + 1] += s[k + 1] as f32 * g;
        }
    }
}
