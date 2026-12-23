//! Keyframe animation: per-clip animatable values (transform, opacity, crop, volume, effect
//! parameters) with keyframes in clip-local frames and Premiere-style easing.
//!
//! One generic mechanism: a channel (`Chan`) names a single number on a clip; when it has
//! keyframes its value comes from the curve, otherwise from the clip's normal field (the "base").
//! Evaluation is a binary search plus at most a few Newton steps on a cubic bezier: no allocation,
//! so the compositor and the audio mixer can call it for every frame / audio block.
//!
//! Keyframe times are whole frames counted from the clip's start. Preview and export both
//! evaluate at the frame the timeline time rounds to, so an exported frame matches the preview
//! of that frame exactly.

use serde::{Deserialize, Serialize};

use crate::model::{Clip, FxKind};

/// How the value moves around a keyframe (Premiere semantics: "in" = arriving at this keyframe,
/// "out" = leaving it). `Hold` keeps this keyframe's value until the next one (a jump).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Ease { #[default] Linear, In, Out, InOut, Hold }

impl Ease {
    fn eases_in(self) -> bool { matches!(self, Ease::In | Ease::InOut) }
    fn eases_out(self) -> bool { matches!(self, Ease::Out | Ease::InOut) }
    pub fn name(self) -> &'static str {
        match self { Ease::Linear => "Linear", Ease::In => "Ease in", Ease::Out => "Ease out", Ease::InOut => "Ease in-out", Ease::Hold => "Hold" }
    }
}

/// CSS / After Effects default ease: control point 42 % of the way along the segment.
pub const DEFAULT_INFLUENCE: f32 = 0.42;
/// Projects written by scripts may have times like 12.5 or 12.0: the nearest frame.
fn whole<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i32, D::Error> { f64::deserialize(d).map(|v| v.round() as i32) }
fn default_inf() -> [f32; 2] { [DEFAULT_INFLUENCE; 2] }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Frames from the clip's start.
    #[serde(deserialize_with = "whole")] pub t: i32,
    pub v: f32,
    #[serde(default)] pub ease: Ease,
    /// Ease handle lengths [incoming, outgoing] as a fraction of the neighbouring segment
    /// (the curve view's handles change them). Only used when `ease` eases that side.
    #[serde(default = "default_inf")] pub inf: [f32; 2],
}

impl Key {
    pub fn new(t: i32, v: f32) -> Self { Key { t, v, ease: Ease::Linear, inf: default_inf() } }
}

/// Clip-level animatable values. Speed is deliberately not animatable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Prop { PosX, PosY, Scale, Rotation, AnchorX, AnchorY, Opacity, CropL, CropT, CropR, CropB, Volume }

/// One animated value and its keyframes (sorted by time, one keyframe per frame at most).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anim<P> { pub p: P, pub keys: Vec<Key> }

/// Address of any animatable number on a clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chan { Clip(Prop), Fx(u16, u8) }

// ------------------------------------------------------------------------------------ curves

/// Value of a keyframe list at clip-local frame `f` (fractional frames allowed: the audio mixer
/// uses them for smooth volume ramps). Before the first / after the last keyframe the value holds.
pub fn eval(keys: &[Key], f: f64) -> f32 {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else { return 0.0 };
    if f <= first.t as f64 { return first.v; }
    if f >= last.t as f64 { return last.v; }
    let i = keys.partition_point(|k| (k.t as f64) <= f); // 1..len-1 here
    let (a, b) = (&keys[i - 1], &keys[i]);
    if a.ease == Ease::Hold { return a.v; }
    let u = ((f - a.t as f64) / (b.t - a.t).max(1) as f64) as f32;
    let x1 = if a.ease.eases_out() { a.inf[1].clamp(0.0, 1.0) } else { 0.0 };
    let x2 = if b.ease.eases_in() { 1.0 - b.inf[0].clamp(0.0, 1.0) } else { 1.0 };
    a.v + (b.v - a.v) * ease_curve(x1, x2, u)
}

/// Cubic bezier P0=(0,0) P1=(x1,0) P2=(x2,1) P3=(1,1): progress for time fraction `u`.
/// (x1 = 0, x2 = 1 is exactly linear; 0.42 / 0.58 are the CSS ease-in / ease-out curves.)
pub fn ease_curve(x1: f32, x2: f32, u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    if x1 <= 0.0 && x2 >= 1.0 { return u; }
    let bx = |s: f32| { let m = 1.0 - s; 3.0 * m * m * s * x1 + 3.0 * m * s * s * x2 + s * s * s };
    let dbx = |s: f32| { let m = 1.0 - s; 3.0 * m * m * x1 + 6.0 * m * s * (x2 - x1) + 3.0 * s * s * (1.0 - x2) };
    // Newton from s = u; x(s) is monotonic for x1, x2 in [0, 1], bisection is the safety net
    let mut s = u;
    for _ in 0..6 {
        let e = bx(s) - u;
        if e.abs() < 1e-6 { break; }
        let d = dbx(s);
        if d.abs() < 1e-5 { break; }
        s = (s - e / d).clamp(0.0, 1.0);
    }
    if (bx(s) - u).abs() > 1e-4 {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..30 {
            s = 0.5 * (lo + hi);
            if bx(s) < u { lo = s } else { hi = s }
        }
    }
    let m = 1.0 - s;
    3.0 * m * s * s + s * s * s
}

/// Insert or replace the keyframe at `t` (keeps the list sorted); returns its index.
pub fn upsert(keys: &mut Vec<Key>, k: Key) -> usize {
    match keys.binary_search_by_key(&k.t, |x| x.t) {
        Ok(i) => { let (ease, inf) = (keys[i].ease, keys[i].inf); keys[i] = Key { ease, inf, ..k }; i }
        Err(i) => { keys.insert(i, k); i }
    }
}

/// Keep only what can affect frames 0..=len: keyframes inside, plus the nearest one on each side
/// (interpolation only looks at the two neighbours, so the curve inside is unchanged).
pub fn trim_keys(keys: &mut Vec<Key>, len: i32) {
    let lo = keys.iter().rposition(|k| k.t < 0);
    let hi = keys.iter().position(|k| k.t > len);
    let (a, b) = (lo.unwrap_or(0), hi.map_or(keys.len(), |h| h + 1));
    keys.truncate(b);
    keys.drain(..a);
}

// ------------------------------------------------------------------------- clip channels

/// Evaluated picture values of a clip at one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xf { pub pos: [f32; 2], pub zoom: f32, pub rot: f32, pub anchor: [f32; 2], pub opacity: f32, pub crop: [f32; 4] }

impl Xf {
    /// Centre of the (uncropped) picture in project pixels, +Y up: the anchor point sits at `pos`
    /// and the picture scales / rotates around it.
    pub fn center(&self) -> [f32; 2] {
        let a = self.rot.to_radians();
        let (s, c) = a.sin_cos();
        let (dx, dy) = (-self.anchor[0] * self.zoom, -self.anchor[1] * self.zoom);
        [self.pos[0] + dx * c - dy * s, self.pos[1] + dx * s + dy * c]
    }
}

impl Prop {
    pub fn name(self) -> &'static str {
        match self {
            Prop::PosX => "Position X", Prop::PosY => "Position Y", Prop::Scale => "Zoom", Prop::Rotation => "Rotation",
            Prop::AnchorX => "Anchor X", Prop::AnchorY => "Anchor Y", Prop::Opacity => "Opacity",
            Prop::CropL => "Crop left", Prop::CropT => "Crop top", Prop::CropR => "Crop right", Prop::CropB => "Crop bottom", Prop::Volume => "Volume",
        }
    }
}

impl Clip {
    /// Clip-local frame for timeline time `t` (rounded to the frame grid; may lie outside the clip).
    pub fn local_frame(&self, t: f64, fps: f64) -> f64 { ((t - self.start) * fps).round() }
    /// Last frame index of the clip.
    pub fn last_frame(&self, fps: f64) -> i32 { ((self.dur * fps).round() as i32 - 1).max(0) }
    /// Keyframe position for the playhead: its frame, clamped into the clip.
    pub fn key_frame_at(&self, t: f64, fps: f64) -> i32 { (self.local_frame(t, fps) as i32).clamp(0, self.last_frame(fps)) }

    pub fn keys(&self, ch: Chan) -> &[Key] {
        let v = match ch {
            Chan::Clip(p) => self.anim.iter().find(|a| a.p == p).map(|a| &a.keys),
            Chan::Fx(i, pi) => self.fx.get(i as usize).and_then(|e| e.anim.iter().find(|a| a.p == pi)).map(|a| &a.keys),
        };
        v.map_or(&[], |k| k.as_slice())
    }

    /// Keyframe list of a channel, created empty if needed (None for an effect that doesn't exist).
    pub fn keys_mut(&mut self, ch: Chan) -> Option<&mut Vec<Key>> {
        match ch {
            Chan::Clip(p) => {
                let i = match self.anim.iter().position(|a| a.p == p) { Some(i) => i, None => { self.anim.push(Anim { p, keys: Vec::new() }); self.anim.len() - 1 } };
                Some(&mut self.anim[i].keys)
            }
            Chan::Fx(i, pi) => {
                let e = self.fx.get_mut(i as usize)?;
                if pi as usize >= crate::model::fx_def(e.kind).params.len() { return None; }
                let j = match e.anim.iter().position(|a| a.p == pi) { Some(j) => j, None => { e.anim.push(Anim { p: pi, keys: Vec::new() }); e.anim.len() - 1 } };
                Some(&mut e.anim[j].keys)
            }
        }
    }

    pub fn animated(&self, ch: Chan) -> bool { !self.keys(ch).is_empty() }
    pub fn any_animated(&self) -> bool { self.anim.iter().any(|a| !a.keys.is_empty()) || self.fx.iter().any(|e| e.anim.iter().any(|a| !a.keys.is_empty())) }

    /// The channel's value without animation (the clip's normal field).
    pub fn base(&self, ch: Chan) -> f32 {
        match ch {
            Chan::Clip(p) => match p {
                Prop::PosX => self.pos[0], Prop::PosY => self.pos[1], Prop::Scale => self.zoom, Prop::Rotation => self.rot,
                Prop::AnchorX => self.anchor[0], Prop::AnchorY => self.anchor[1], Prop::Opacity => self.opacity,
                Prop::CropL => self.crop[0], Prop::CropT => self.crop[1], Prop::CropR => self.crop[2], Prop::CropB => self.crop[3],
                Prop::Volume => self.volume,
            },
            Chan::Fx(i, pi) => self.fx.get(i as usize).map_or(0.0, |e| e.p[(pi as usize).min(3)]),
        }
    }

    pub fn set_base(&mut self, ch: Chan, v: f32) {
        match ch {
            Chan::Clip(p) => {
                let f = match p {
                    Prop::PosX => &mut self.pos[0], Prop::PosY => &mut self.pos[1], Prop::Scale => &mut self.zoom, Prop::Rotation => &mut self.rot,
                    Prop::AnchorX => &mut self.anchor[0], Prop::AnchorY => &mut self.anchor[1], Prop::Opacity => &mut self.opacity,
                    Prop::CropL => &mut self.crop[0], Prop::CropT => &mut self.crop[1], Prop::CropR => &mut self.crop[2], Prop::CropB => &mut self.crop[3],
                    Prop::Volume => &mut self.volume,
                };
                *f = v;
            }
            Chan::Fx(i, pi) => if let Some(e) = self.fx.get_mut(i as usize) { e.p[(pi as usize).min(3)] = v; },
        }
    }

    /// Value at clip-local frame `f`: the curve if animated, else the base value.
    #[inline]
    pub fn value(&self, ch: Chan, f: f64) -> f32 {
        let k = self.keys(ch);
        if k.is_empty() { self.base(ch) } else { eval(k, f) }
    }

    #[inline]
    fn pv(&self, p: Prop, f: f64) -> f32 {
        // fast path: most clips have no animation at all
        if self.anim.is_empty() { self.base(Chan::Clip(p)) } else { self.value(Chan::Clip(p), f) }
    }

    /// Picture values at clip-local frame `f`.
    pub fn xf(&self, f: f64) -> Xf {
        Xf {
            pos: [self.pv(Prop::PosX, f), self.pv(Prop::PosY, f)], zoom: self.pv(Prop::Scale, f), rot: self.pv(Prop::Rotation, f),
            anchor: [self.pv(Prop::AnchorX, f), self.pv(Prop::AnchorY, f)], opacity: self.pv(Prop::Opacity, f),
            crop: [self.pv(Prop::CropL, f), self.pv(Prop::CropT, f), self.pv(Prop::CropR, f), self.pv(Prop::CropB, f)],
        }
    }

    /// Picture values at timeline time `t`.
    pub fn xf_at(&self, t: f64, fps: f64) -> Xf { self.xf(self.local_frame(t, fps)) }

    /// Effect `i`'s four parameters at clip-local frame `f`.
    pub fn fx_params(&self, i: usize, f: f64) -> [f32; 4] {
        let e = &self.fx[i];
        let mut p = e.p;
        for a in &e.anim { if !a.keys.is_empty() && (a.p as usize) < 4 { p[a.p as usize] = eval(&a.keys, f); } }
        p
    }

    /// Change a value at frame `frame`: with animation on this adds/updates the keyframe there
    /// (auto-key), otherwise it sets the normal value.
    pub fn set_value(&mut self, ch: Chan, frame: i32, v: f32) {
        if self.animated(ch) {
            if let Some(k) = self.keys_mut(ch) { upsert(k, Key::new(frame, v)); }
        } else {
            self.set_base(ch, v);
        }
    }

    /// Stopwatch: turn animation on (first keyframe at `frame` with the current value) or off
    /// (keyframes removed, the value at `frame` stays).
    pub fn toggle_anim(&mut self, ch: Chan, frame: i32) {
        if self.animated(ch) {
            let v = self.value(ch, frame as f64);
            if let Some(k) = self.keys_mut(ch) { k.clear(); }
            self.set_base(ch, v);
        } else {
            let v = self.base(ch);
            if let Some(k) = self.keys_mut(ch) { k.push(Key::new(frame, v)); }
        }
        self.prune_anim();
    }

    /// ◆ / K: add a keyframe at `frame` (current value), or remove the one that is there.
    pub fn toggle_key(&mut self, ch: Chan, frame: i32) {
        if self.keys(ch).iter().any(|k| k.t == frame) { self.remove_key(ch, frame); }
        else {
            let v = self.value(ch, frame as f64);
            if let Some(k) = self.keys_mut(ch) { upsert(k, Key::new(frame, v)); }
        }
        self.prune_anim();
    }

    /// Remove the keyframe at `frame`. Removing the last one turns animation off and keeps its value.
    pub fn remove_key(&mut self, ch: Chan, frame: i32) {
        let Some(k) = self.keys_mut(ch) else { return };
        let Some(i) = k.iter().position(|x| x.t == frame) else { return };
        let gone = k.remove(i);
        if k.is_empty() { self.set_base(ch, gone.v); }
        self.prune_anim();
    }

    /// Drop empty keyframe lists so un-animated clips stay on the fast path (and save as before).
    pub fn prune_anim(&mut self) {
        self.anim.retain(|a| !a.keys.is_empty());
        for e in &mut self.fx { e.anim.retain(|a| !a.keys.is_empty()); }
    }

    /// Every animated channel (UI and editing only; allocates).
    pub fn anim_chans(&self) -> Vec<Chan> {
        let mut v: Vec<Chan> = self.anim.iter().filter(|a| !a.keys.is_empty()).map(|a| Chan::Clip(a.p)).collect();
        for (i, e) in self.fx.iter().enumerate() {
            for a in e.anim.iter().filter(|a| !a.keys.is_empty()) { v.push(Chan::Fx(i as u16, a.p)); }
        }
        v
    }

    /// Sorted, de-duplicated keyframe times of all channels (the timeline's diamonds).
    pub fn key_times(&self) -> Vec<i32> {
        let mut v: Vec<i32> = self.anim.iter().flat_map(|a| a.keys.iter().map(|k| k.t))
            .chain(self.fx.iter().flat_map(|e| e.anim.iter().flat_map(|a| a.keys.iter().map(|k| k.t)))).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Apply `f` to every keyframe list of the clip.
    pub fn for_each_keys(&mut self, mut f: impl FnMut(&mut Vec<Key>)) {
        for a in &mut self.anim { f(&mut a.keys); }
        for e in &mut self.fx { for a in &mut e.anim { f(&mut a.keys); } }
    }

    /// The clip's head moved by `frames` (trim or split tail): keyframes keep their place on the
    /// source/timeline, then anything that can no longer matter is dropped.
    pub fn shift_keys(&mut self, frames: i32, fps: f64) {
        if !self.any_animated() { return; }
        let len = self.last_frame(fps);
        self.for_each_keys(|k| { for x in k.iter_mut() { x.t -= frames; } trim_keys(k, len); });
    }

    /// Move the keyframes at times `from` to `from + d` (all channels); keyframes they land on are
    /// replaced. Returns false if nothing moved.
    pub fn move_keys(&mut self, from: &[i32], d: i32) -> bool {
        if d == 0 || from.is_empty() { return false; }
        let mut moved = false;
        self.for_each_keys(|k| {
            let (mv, mut stay): (Vec<Key>, Vec<Key>) = k.drain(..).partition(|x| from.contains(&x.t));
            moved |= !mv.is_empty();
            stay.retain(|x| !mv.iter().any(|m| m.t + d == x.t));
            for mut m in mv { m.t += d; stay.push(m); }
            stay.sort_by_key(|x| x.t);
            *k = stay;
        });
        moved
    }

    /// Remove all keyframes at the given times (all channels), keeping values of channels that end up empty.
    pub fn delete_keys_at(&mut self, times: &[i32]) {
        for ch in self.anim_chans() { for &t in times { self.remove_key(ch, t); } }
    }

    /// Set the ease of all keyframes at the given times.
    pub fn set_ease_at(&mut self, times: &[i32], ease: Ease) {
        self.for_each_keys(|k| for x in k.iter_mut().filter(|x| times.contains(&x.t)) { x.ease = ease; });
    }
}

/// Copied keyframes: channel (+ the effect kind, so a paste only lands on the same effect),
/// time relative to the first copied keyframe, and the keyframe.
#[derive(Clone, Debug)]
pub struct KeyClip { pub ch: Chan, pub fx: Option<FxKind>, pub dt: i32, pub key: Key }

pub fn copy_keys(c: &Clip, times: &[i32]) -> Vec<KeyClip> {
    let t0 = times.iter().copied().min().unwrap_or(0);
    let mut out = Vec::new();
    for ch in c.anim_chans() {
        let fx = match ch { Chan::Fx(i, _) => c.fx.get(i as usize).map(|e| e.kind), _ => None };
        for k in c.keys(ch).iter().filter(|k| times.contains(&k.t)) { out.push(KeyClip { ch, fx, dt: k.t - t0, key: *k }); }
    }
    out
}

/// Paste at clip-local frame `at`; returns how many keyframes landed.
pub fn paste_keys(c: &mut Clip, clip: &[KeyClip], at: i32) -> usize {
    let mut n = 0;
    for kc in clip {
        if let Chan::Fx(i, _) = kc.ch && c.fx.get(i as usize).map(|e| e.kind) != kc.fx { continue; }
        if c.kind == crate::model::ClipKind::Audio && kc.ch != Chan::Clip(Prop::Volume) { continue; }
        if let Some(k) = c.keys_mut(kc.ch) {
            let i = upsert(k, Key { t: at + kc.dt, ..kc.key });
            k[i].ease = kc.key.ease;
            k[i].inf = kc.key.inf;
            n += 1;
        }
    }
    c.prune_anim();
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn keys(e0: Ease) -> Vec<Key> { vec![Key { ease: e0, ..Key::new(10, 0.0) }, Key::new(20, 100.0)] }

    #[test]
    fn linear_and_outside() {
        let k = keys(Ease::Linear);
        assert_eq!(eval(&k, 0.0), 0.0);      // before first: holds
        assert_eq!(eval(&k, 10.0), 0.0);
        assert!((eval(&k, 15.0) - 50.0).abs() < 1e-4);
        assert_eq!(eval(&k, 20.0), 100.0);
        assert_eq!(eval(&k, 99.0), 100.0);   // after last: holds
        assert_eq!(eval(&[], 3.0), 0.0);
        assert_eq!(eval(&[Key::new(5, 7.0)], 1.0), 7.0);
    }

    #[test]
    fn hold() {
        let k = keys(Ease::Hold);
        assert_eq!(eval(&k, 19.9), 0.0);
        assert_eq!(eval(&k, 20.0), 100.0);
    }

    #[test]
    fn eases() {
        // ease out on the first key: slow start (below the line early), same end points
        let out = keys(Ease::Out);
        assert!(eval(&out, 12.0) < 20.0 - 1.0);
        assert!((eval(&out, 20.0) - 100.0).abs() < 1e-4);
        // ease in on the second key: slow arrival (above the line late)
        let mut inn = keys(Ease::Linear);
        inn[1].ease = Ease::In;
        assert!(eval(&inn, 18.0) > 80.0 + 1.0);
        // in-out on both: symmetric S curve
        let mut io = keys(Ease::InOut);
        io[1].ease = Ease::InOut;
        assert!((eval(&io, 15.0) - 50.0).abs() < 0.5);
        assert!(eval(&io, 12.0) < 20.0 && eval(&io, 18.0) > 80.0);
        // monotonic and inside the range
        let mut last = -1.0;
        for i in 0..=100 {
            let v = eval(&io, 10.0 + i as f64 * 0.1);
            assert!(v >= last - 1e-4 && (-1e-3..=100.001).contains(&v));
            last = v;
        }
        // CSS ease-in-out(0.42, 0, 0.58, 1) at x = 0.25 is ~0.1291
        assert!((ease_curve(0.42, 0.58, 0.25) - 0.1291).abs() < 2e-3);
        // CSS ease-in(0.42, 0, 1, 1) at x = 0.5 is ~0.3153
        assert!((ease_curve(0.42, 1.0, 0.5) - 0.3153).abs() < 2e-3);
    }

    #[test]
    fn auto_key_and_stopwatch() {
        let mut c = Clip::new(1, ClipKind::Video, 0, 0.0, 10.0);
        let ch = Chan::Clip(Prop::PosX);
        c.set_value(ch, 0, 5.0); // not animated: plain value
        assert_eq!(c.pos[0], 5.0);
        assert!(c.anim.is_empty());
        c.toggle_anim(ch, 0); // on: key at 0 with 5
        c.set_value(ch, 30, 105.0); // auto-key
        assert_eq!(c.keys(ch).len(), 2);
        assert!((c.value(ch, 15.0) - 55.0).abs() < 1e-4);
        assert!((c.xf(15.0).pos[0] - 55.0).abs() < 1e-4);
        c.toggle_key(ch, 30); // remove
        assert_eq!(c.keys(ch).len(), 1);
        c.toggle_anim(ch, 0); // off: value at playhead stays
        assert!(!c.any_animated());
        assert_eq!(c.pos[0], 5.0);
    }

    #[test]
    fn fx_params_and_split() {
        let mut c = Clip::new(1, ClipKind::Video, 0, 0.0, 4.0);
        c.fx.push(Effect::new(FxKind::Blur));
        let ch = Chan::Fx(0, 0);
        c.toggle_anim(ch, 0);
        c.set_value(ch, 100, 80.0);
        let mid = c.fx_params(0, 50.0)[0];
        assert!((mid - (12.0 + 80.0) / 2.0).abs() < 1e-3);
        // a split tail keeps the same curve on the timeline
        let mut tail = c.clone();
        tail.start = 2.0; tail.dur = 2.0;
        tail.shift_keys(60, 30.0);
        assert!((tail.fx_params(0, 0.0)[0] - c.fx_params(0, 60.0)[0]).abs() < 1e-4);
        assert!((tail.fx_params(0, 30.0)[0] - c.fx_params(0, 90.0)[0]).abs() < 1e-4);
    }

    /// Export renders frame k at t = k / fps; the paused preview shows the playhead snapped to the
    /// frame grid. Both must evaluate keyframes at the same clip-local frame.
    #[test]
    fn preview_matches_export_frames() {
        for fps in [23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0] {
            let mut p = Project::default();
            p.fps = fps;
            let mut c = Clip::new(1, ClipKind::Video, 0, p.snap_frame(1.2345), 20.0);
            c.toggle_anim(Chan::Clip(Prop::Opacity), 0);
            c.set_value(Chan::Clip(Prop::Opacity), 500, 0.0);
            for k in 0..1500u64 {
                let t_export = k as f64 / fps;
                let t_preview = p.snap_frame(t_export + 0.4 / fps); // a click somewhere inside the frame
                assert_eq!(c.local_frame(t_export, fps), c.local_frame(t_preview, fps), "fps {fps} frame {k}");
                assert_eq!(c.xf_at(t_export, fps), c.xf_at(t_preview, fps));
            }
        }
    }

    #[test]
    fn trim_keeps_neighbours() {
        let mut k: Vec<Key> = [-20, -10, 5, 50, 60, 70].iter().map(|&t| Key::new(t, t as f32)).collect();
        trim_keys(&mut k, 55);
        assert_eq!(k.iter().map(|x| x.t).collect::<Vec<_>>(), vec![-10, 5, 50, 60]);
    }

    #[test]
    fn move_copy_paste_delete() {
        let mut c = Clip::new(1, ClipKind::Video, 0, 0.0, 10.0);
        for p in [Prop::Scale, Prop::Opacity] {
            c.toggle_anim(Chan::Clip(p), 0);
            c.set_value(Chan::Clip(p), 20, 0.5);
        }
        assert_eq!(c.key_times(), vec![0, 20]);
        assert!(c.move_keys(&[20], 10));
        assert_eq!(c.key_times(), vec![0, 30]);
        c.set_ease_at(&[0], Ease::InOut);
        assert_eq!(c.keys(Chan::Clip(Prop::Scale))[0].ease, Ease::InOut);
        let cl = copy_keys(&c, &[0, 30]);
        assert_eq!(cl.len(), 4);
        let mut d = Clip::new(2, ClipKind::Video, 0, 0.0, 10.0);
        assert_eq!(paste_keys(&mut d, &cl, 100), 4);
        assert_eq!(d.key_times(), vec![100, 130]);
        assert_eq!(d.keys(Chan::Clip(Prop::Scale))[0].ease, Ease::InOut);
        c.delete_keys_at(&[0, 30]);
        assert!(!c.any_animated());
        assert_eq!(c.zoom, 0.5); // the last removed keyframe's value stays
    }

    #[test]
    fn anchor_center() {
        let x = Xf { pos: [100.0, 0.0], zoom: 2.0, rot: 90.0, anchor: [10.0, 0.0], opacity: 1.0, crop: [0.0; 4] };
        let c = x.center();
        assert!((c[0] - 100.0).abs() < 1e-3 && (c[1] + 20.0).abs() < 1e-3);
        let x0 = Xf { anchor: [0.0; 2], ..x };
        assert_eq!(x0.center(), [100.0, 0.0]);
    }

    #[test]
    fn serialization_round_trip() {
        let mut p = Project::default();
        let mut c = Clip::new(p.alloc_id(), ClipKind::Video, 0, 0.0, 5.0);
        c.fx.push(Effect::new(FxKind::Vignette));
        c.toggle_anim(Chan::Clip(Prop::Rotation), 0);
        c.set_value(Chan::Clip(Prop::Rotation), 40, 90.0);
        c.toggle_anim(Chan::Fx(0, 1), 10);
        c.set_ease_at(&[0], Ease::Hold);
        p.clips.push(c);
        let s = serde_json::to_string(&p).unwrap();
        let q: Project = serde_json::from_str(&s).unwrap();
        assert_eq!(q.version, PROJECT_VERSION);
        assert_eq!(q.clips[0].anim, p.clips[0].anim);
        assert_eq!(q.clips[0].fx[0].anim, p.clips[0].fx[0].anim);
        assert_eq!(serde_json::to_string(&q).unwrap(), s);
        // clips without animation write no keyframe fields at all
        let plain = Clip::new(9, ClipKind::Video, 0, 0.0, 1.0);
        let js = serde_json::to_string(&plain).unwrap();
        assert!(!js.contains("\"anim\""));
    }

    /// A project saved by Cosmos Video 1.0 / Splice (no version, no anchor, no keyframes).
    const OLD_PROJECT: &str = r#"{"name":"Trip","width":1920,"height":1080,"fps":30.0,"auto_format":false,
      "tracks":[{"name":"Video 1","audio":false,"mute":false,"lock":false,"hide":false},{"name":"Audio 1","audio":true,"mute":false,"lock":false,"hide":false,"pinned":false}],
      "clips":[{"id":1,"kind":"Video","media":0,"track":0,"start":0.0,"src_in":1.5,"dur":4.0,"link":1,"enabled":true,
        "zoom":1.2,"pos":[10.0,-5.0],"rot":3.0,"opacity":0.9,"flip":[false,false],"crop":[0.1,0.0,0.0,0.0],
        "fade_in":0.5,"fade_out":0.0,"fade_in_kind":"Dissolve","fade_out_kind":"Dissolve",
        "fx":[{"kind":"Blur","enabled":true,"p":[12.0,0.0,0.0,0.0],"color":[0.0,0.85,0.2]}],"title":null,"volume":1.0},
       {"id":2,"kind":"Audio","media":0,"track":1,"start":0.0,"src_in":1.5,"dur":4.0,"link":1,"enabled":true,
        "zoom":1.0,"pos":[0.0,0.0],"rot":0.0,"opacity":1.0,"flip":[false,false],"crop":[0.0,0.0,0.0,0.0],
        "fade_in":0.0,"fade_out":0.0,"fade_in_kind":"Dissolve","fade_out_kind":"Dissolve","fade_in_gl":null,"fade_out_gl":null,
        "fx":[],"title":null,"volume":0.5}],
      "media_paths":["C:\\Videos\\a.mp4"],"next_id":3,"next_link":2}"#;

    #[test]
    fn old_project_loads_unchanged() {
        let mut p: Project = serde_json::from_str(OLD_PROJECT).unwrap();
        assert_eq!(p.version, 0);
        let c = &p.clips[0];
        assert!(!c.any_animated());
        assert_eq!(c.anchor, [0.0, 0.0]);
        let x = c.xf(60.0);
        assert_eq!((x.zoom, x.pos, x.rot, x.opacity, x.crop), (1.2, [10.0, -5.0], 3.0, 0.9, [0.1, 0.0, 0.0, 0.0]));
        assert_eq!(c.fx_params(0, 30.0), [12.0, 0.0, 0.0, 0.0]);
        assert_eq!(p.clips[1].value(Chan::Clip(Prop::Volume), 10.0), 0.5);
        // saving it again only adds the format version
        let v: serde_json::Value = serde_json::from_slice(&p.to_json().unwrap()).unwrap();
        assert_eq!(v["version"], PROJECT_VERSION);
        assert!(v["clips"][0].get("anim").is_none());
    }

    /// Evaluation must not allocate and must be cheap: 6 animated values on 3 clips, per frame.
    #[test]
    fn eval_cost() {
        let mut clips = Vec::new();
        for i in 0..3 {
            let mut c = Clip::new(i, ClipKind::Video, 0, 0.0, 10.0);
            c.fx.push(Effect::new(FxKind::Vignette));
            for ch in [Chan::Clip(Prop::PosX), Chan::Clip(Prop::PosY), Chan::Clip(Prop::Scale), Chan::Clip(Prop::Rotation), Chan::Clip(Prop::Opacity), Chan::Fx(0, 0)] {
                c.toggle_anim(ch, 0);
                for (j, t) in [60, 150, 299].iter().enumerate() { c.set_value(ch, *t, j as f32 + 0.5); }
            }
            c.set_ease_at(&[0, 60], Ease::InOut);
            clips.push(c);
        }
        let n = 30_000;
        let t0 = std::time::Instant::now();
        let mut acc = 0.0f32;
        for f in 0..n {
            for c in &clips { let x = c.xf((f % 300) as f64); acc += x.pos[0] + x.zoom + c.fx_params(0, (f % 300) as f64)[0]; }
        }
        let per_frame_us = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
        eprintln!("keyframe evaluation: {per_frame_us:.3} µs per frame (3 clips × 6 animated values), checksum {acc}");
        assert!(per_frame_us < 200.0);
    }
}
