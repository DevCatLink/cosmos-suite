//! Editing operations on the project model (overwrite, split, ripple delete, trim, move) and undo.
//! Everything here is plain data manipulation so it can be unit-tested and reused by shortcuts and UI.

use crate::anim::{Chan, Prop};
use crate::model::*;

/// Snapshot undo: projects are small (clip metadata only), so whole copies are cheap and robust.
pub struct History { undo: Vec<Project>, redo: Vec<Project>, dropped: Vec<Project> }

impl History {
    pub fn new() -> Self { History { undo: Vec::new(), redo: Vec::new(), dropped: Vec::new() } }
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
    pub fn push(&mut self, p: &Project) {
        self.undo.push(p.clone());
        if self.undo.len() > 200 { self.undo.remove(0); }
        self.dropped = std::mem::take(&mut self.redo); // back again if nothing changed
    }
    pub fn undo(&mut self, p: &mut Project) -> bool {
        if let Some(prev) = self.undo.pop() { self.redo.push(std::mem::replace(p, prev)); true } else { false }
    }
    /// Drop the last snapshot without applying it (an interaction that changed nothing).
    pub fn cancel_last(&mut self) { if self.undo.pop().is_some() { self.redo = std::mem::take(&mut self.dropped); } }
    pub fn redo(&mut self, p: &mut Project) -> bool {
        if let Some(next) = self.redo.pop() { self.undo.push(std::mem::replace(p, next)); true } else { false }
    }
}

/// Clear [t0, t1) on a track, trimming or splitting clips that overlap (Resolve "overwrite").
pub fn overwrite_region(p: &mut Project, track: usize, t0: f64, t1: f64, keep: &[u32]) {
    if t1 <= t0 { return; }
    let eps = 1e-6;
    let fps = p.fps.max(1.0);
    let frames = |d: f64| (d * fps).round() as i32;
    let mut new_clips = Vec::new();
    let mut remove = Vec::new();
    for c in p.clips.iter_mut() {
        if c.track != track || keep.contains(&c.id) { continue; }
        let (s, e) = (c.start, c.end());
        if e <= t0 + eps || s >= t1 - eps { continue; }
        if s >= t0 - eps && e <= t1 + eps {
            remove.push(c.id);
        } else if s < t0 && e > t1 {
            // split: keep the head, create a tail after t1
            let mut tail = c.clone();
            tail.src_in += (t1 - s) * tail.rate();
            tail.start = t1;
            tail.dur = e - t1;
            tail.fade_in = 0.0;
            tail.shift_keys(frames(t1 - s), fps); // keyframes stay where they were on the timeline
            c.dur = t0 - s;
            c.fade_out = 0.0;
            c.shift_keys(0, fps);
            new_clips.push(tail);
        } else if s < t0 {
            c.dur = t0 - s;
            c.shift_keys(0, fps);
        } else {
            let cut = t1 - s;
            c.src_in += cut * c.rate();
            c.start = t1;
            c.dur -= cut;
            c.shift_keys(frames(cut), fps);
        }
        fit_fades(c);
    }
    p.clips.retain(|c| !remove.contains(&c.id));
    for mut c in new_clips {
        c.id = p.alloc_id();
        c.link = 0;
        fit_fades(&mut c);
        p.clips.push(c);
    }
}

/// Transitions can't be longer than the clip.
fn fit_fades(c: &mut Clip) {
    c.fade_in = c.fade_in.min(c.dur as f32);
    c.fade_out = c.fade_out.min(c.dur as f32);
}

/// Play `ids` at `speed`. The same part of the source stays in use, so the clip gets longer or
/// shorter on the timeline; clips after it on the same tracks (and what is linked to them) move
/// along, so nothing is covered and no gap opens. Keyframes stay on their picture.
pub fn set_speed(p: &mut Project, ids: &[u32], speed: f64) {
    let speed = speed.clamp(SPEED_MIN, SPEED_MAX);
    let fps = p.fps.max(1.0);
    let ids: Vec<u32> = ids.iter().copied().filter(|id| p.clip(*id).is_some_and(|c| !p.tracks[c.track].lock)).collect();
    let mut moves: Vec<(u32, f64)> = Vec::new();
    for id in &ids {
        let Some(c) = p.clip_mut(*id) else { continue };
        let old = c.dur;
        // rounded down to whole frames, so the clip never asks for more source than it had
        let dur = ((old * c.rate() / speed * fps + 1e-6).floor() / fps).max(1.0 / fps);
        c.speed = speed;
        c.dur = dur;
        c.fade_in = c.fade_in.min(dur as f32 * 0.5);
        c.fade_out = c.fade_out.min(dur as f32 * 0.5);
        let k = dur / old;
        c.for_each_keys(|keys| {
            for x in keys.iter_mut() { x.t = (x.t as f64 * k).round() as i32; }
            keys.dedup_by_key(|x| x.t);
        });
        let (track, end, by) = (c.track, c.start + old, dur - old);
        let after: Vec<u32> = p.clips.iter().filter(|o| o.track == track && !ids.contains(&o.id) && o.start >= end - 1e-6).map(|o| o.id).collect();
        for a in with_links(p, &after) {
            if ids.contains(&a) || moves.iter().any(|m| m.0 == a) || p.clip(a).is_none_or(|c| p.tracks[c.track].lock) { continue; }
            moves.push((a, by));
        }
    }
    for (id, by) in moves { if let Some(c) = p.clip_mut(id) { c.start = (c.start + by).max(0.0); } }
}

/// Change the project's frame rate: everything stays where it is in time, on the new frames.
pub fn set_fps(p: &mut Project, fps: f64) {
    let (old, fps) = (p.fps.max(1.0), fps.clamp(1.0, 240.0));
    if (old - fps).abs() < 1e-6 { return; }
    p.fps = fps;
    for c in &mut p.clips {
        let (s, e) = ((c.start * fps).round() / fps, (c.end() * fps).round() / fps);
        let shift = (s - c.start) * c.rate();
        c.src_in = (c.src_in + shift).max(0.0);
        c.start = s;
        c.dur = (e - s).max(1.0 / fps);
        c.for_each_keys(|keys| {
            for x in keys.iter_mut() { x.t = (x.t as f64 * fps / old).round() as i32; }
            keys.dedup_by_key(|x| x.t);
        });
    }
    for m in &mut p.markers { m.t = (m.t * fps).round() / fps; }
    p.sort_markers();
}

/// What "Paste attributes" takes over from the copied clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attributes { pub effects: bool, pub transform: bool, pub crop: bool, pub opacity: bool, pub volume: bool }

/// Give `ids` the chosen attributes of the copied clips, with their keyframes (counted from each
/// clip's start). Pictures take them from the first copied picture, sound from the first copied sound.
/// Clips on locked tracks stay as they are. Returns how many clips it reached.
pub fn paste_attributes(p: &mut Project, from: &[Clip], ids: &[u32], a: Attributes) -> usize {
    let picture = from.iter().find(|c| c.kind != ClipKind::Audio);
    let sound = from.iter().find(|c| c.kind == ClipKind::Audio);
    let mut n = 0;
    for c in p.clips.iter_mut().filter(|c| ids.contains(&c.id) && !p.tracks[c.track].lock) {
        // values and keyframes of `props`, as in `f`
        fn take(c: &mut Clip, f: &Clip, props: &[Prop]) {
            for q in props { c.set_base(Chan::Clip(*q), f.base(Chan::Clip(*q))); }
            c.anim.retain(|x| !props.contains(&x.p));
            c.anim.extend(f.anim.iter().filter(|x| props.contains(&x.p)).cloned());
        }
        let mut hit = false;
        if c.kind == ClipKind::Audio {
            if let Some(f) = sound.filter(|_| a.volume) { take(c, f, &[Prop::Volume]); hit = true; }
        } else if let Some(f) = picture {
            // a screen effect covers the whole picture: it has no place or crop of its own
            let place = c.kind != ClipKind::Adjust && f.kind != ClipKind::Adjust;
            if a.effects { c.fx.clone_from(&f.fx); hit = true; }
            if a.opacity { take(c, f, &[Prop::Opacity]); hit = true; }
            if a.transform && place {
                take(c, f, &[Prop::PosX, Prop::PosY, Prop::Scale, Prop::Rotation, Prop::AnchorX, Prop::AnchorY]);
                c.flip = f.flip;
                hit = true;
            }
            if a.crop && place { take(c, f, &[Prop::CropL, Prop::CropT, Prop::CropR, Prop::CropB]); hit = true; }
        }
        n += hit as usize;
    }
    n
}

/// Put copies of `from` on the timeline, the earliest starting at `t`, over what is there. Each goes
/// to its old track if that still fits, otherwise to the first one that does. Returns the new ids.
pub fn paste_clips(p: &mut Project, from: &[Clip], t: f64) -> Vec<u32> {
    let first = from.iter().map(|c| c.start).fold(f64::MAX, f64::min);
    let t = p.snap_frame(t.max(0.0));
    let mut links = std::collections::HashMap::new();
    let mut new = Vec::new();
    for c in from {
        let audio = c.kind == ClipKind::Audio;
        let fits = |i: usize| p.tracks.get(i).is_some_and(|x| x.audio == audio && !x.lock);
        let track = if fits(c.track) { c.track } else { (0..p.tracks.len()).find(|i| fits(*i)).unwrap_or(usize::MAX) };
        let track = if track == usize::MAX { p.add_track(audio, false) } else { track };
        let mut c = c.clone();
        c.id = p.alloc_id();
        if c.link != 0 { c.link = *links.entry(c.link).or_insert_with(|| p.alloc_link()); }
        c.start = p.snap_frame(t + (c.start - first));
        c.track = track;
        new.push(c);
    }
    let ids: Vec<u32> = new.iter().map(|c| c.id).collect();
    for c in &new { overwrite_region(p, c.track, c.start, c.end(), &[]); }
    p.clips.extend(new);
    ids
}

/// Which clips S / Ctrl+B cut at `t` (Resolve/Premiere behaviour):
/// * the selected clips that cross `t`, if any do (plus their linked partners when `linked`);
/// * otherwise every clip under `t` on unlocked tracks that are switched on (video not hidden,
///   audio not muted), the razor "cut everything here", plus their linked partners, so a video
///   and its audio always stay cut at the same frame.
///
/// Locked tracks are never cut (split_at filters them again).
pub fn split_targets(p: &Project, t: f64, sel: &[u32], linked: bool) -> Vec<u32> {
    let t = p.snap_frame(t);
    let crosses = |c: &Clip| c.start < t - 1e-6 && c.end() > t + 1e-6 && !p.tracks[c.track].lock;
    let picked: Vec<u32> = p.clips.iter().filter(|c| sel.contains(&c.id) && crosses(c)).map(|c| c.id).collect();
    if !picked.is_empty() && !linked { return picked; }
    let base = if picked.is_empty() {
        let on = |c: &Clip| { let tr = &p.tracks[c.track]; if tr.audio { !tr.mute } else { !tr.hide } };
        p.clips.iter().filter(|c| crosses(c) && on(c)).map(|c| c.id).collect()
    } else { picked };
    let mut ids = with_links(p, &base);
    ids.retain(|id| p.clip(*id).is_some_and(&crosses));
    ids
}

/// Split the given clips (or every clip under the playhead on unlocked tracks) at time t.
/// Both halves keep effects and keyframes (the right half's keyframes are re-based to its new
/// start, so the animation stays where it was on the timeline). The cut itself gets no
/// transition: the left half loses its fade-out, the right half its fade-in; the outer
/// transitions stay, shortened if the cut landed inside them.
pub fn split_at(p: &mut Project, t: f64, only: Option<&[u32]>) -> Vec<u32> {
    let t = p.snap_frame(t);
    let mut created = Vec::new();
    let ids: Vec<u32> = p.clips.iter()
        .filter(|c| c.start < t - 1e-6 && c.end() > t + 1e-6)
        .filter(|c| !p.tracks[c.track].lock)
        .filter(|c| only.is_none_or(|o| o.contains(&c.id)))
        .map(|c| c.id).collect();
    // keep linked pairs linked after the split: map old link -> new link for the tails
    let mut link_map: std::collections::HashMap<u32, u32> = Default::default();
    for id in ids {
        let nid = p.alloc_id();
        let fps = p.fps.max(1.0);
        let c = p.clip_mut(id).unwrap();
        let mut tail = c.clone();
        let cut = t - c.start;
        c.dur = cut;
        c.fade_out = 0.0;
        c.fade_out_gl = None;
        c.fade_in = c.fade_in.min(cut as f32);
        c.shift_keys(0, fps);
        tail.id = nid;
        tail.start = t;
        tail.src_in += cut * tail.rate();
        tail.dur -= cut;
        tail.fade_in = 0.0;
        tail.fade_in_gl = None;
        tail.fade_out = tail.fade_out.min(tail.dur as f32);
        // both halves keep the animation exactly where it was on the timeline
        let fps = p.fps.max(1.0);
        tail.shift_keys((cut * fps).round() as i32, fps);
        if tail.link != 0 {
            let old = tail.link;
            let nl = *link_map.entry(old).or_insert_with(|| { let l = p.next_link; p.next_link += 1; l });
            tail.link = nl;
        }
        created.push(nid);
        p.clips.push(tail);
    }
    created
}

/// Delete clips; with `ripple`, close the gap on each affected track.
pub fn delete(p: &mut Project, ids: &[u32], ripple: bool) {
    let mut gaps: Vec<(usize, f64, f64)> = Vec::new();
    for c in p.clips.iter().filter(|c| ids.contains(&c.id)) {
        if !p.tracks[c.track].lock { gaps.push((c.track, c.start, c.dur)); }
    }
    p.clips.retain(|c| !(ids.contains(&c.id) && !p.tracks[c.track].lock));
    if ripple {
        // process later gaps first so earlier shifts don't disturb them
        gaps.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        for (track, start, dur) in gaps {
            for c in p.clips.iter_mut().filter(|c| c.track == track && c.start >= start - 1e-6) {
                c.start = (c.start - dur).max(0.0);
            }
        }
    }
}

/// Expand a selection with linked partners.
pub fn with_links(p: &Project, ids: &[u32]) -> Vec<u32> {
    let links: Vec<u32> = p.clips.iter().filter(|c| ids.contains(&c.id) && c.link != 0).map(|c| c.link).collect();
    let mut out: Vec<u32> = ids.to_vec();
    for c in &p.clips {
        if c.link != 0 && links.contains(&c.link) && !out.contains(&c.id) { out.push(c.id); }
    }
    out
}

/// Edit points for Up/Down navigation (Resolve): the start, and every clip boundary on unlocked tracks.
pub fn edit_points(p: &Project) -> Vec<f64> {
    let mut v: Vec<f64> = vec![0.0];
    for c in p.clips.iter().filter(|c| !p.tracks[c.track].lock) { v.push(c.start); v.push(c.end()); }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip(p: &mut Project, track: usize, s: f64, d: f64) -> u32 {
        let id = p.alloc_id();
        p.clips.push(Clip::new(id, ClipKind::Video, track, s, d));
        id
    }

    #[test]
    fn a_cancelled_edit_keeps_redo() {
        let mut p = Project::default();
        let mut h = History::new();
        h.push(&p);
        clip(&mut p, 0, 0.0, 1.0);
        assert!(h.undo(&mut p));
        h.push(&p); // an interaction that changes nothing
        h.cancel_last();
        assert!(h.redo(&mut p) && p.clips.len() == 1);
    }

    #[test]
    fn overwriting_shortens_transitions_with_the_clip() {
        let mut p = Project::default();
        let id = clip(&mut p, 0, 0.0, 4.0);
        p.clip_mut(id).unwrap().fade_in = 2.0;
        overwrite_region(&mut p, 0, 1.0, 6.0, &[]);
        assert_eq!((p.clips[0].dur, p.clips[0].fade_in), (1.0, 1.0));
    }
    #[test]
    fn split_and_ripple() {
        let mut p = Project::default();
        let a = clip(&mut p, 0, 0.0, 10.0);
        let _b = clip(&mut p, 0, 10.0, 5.0);
        split_at(&mut p, 4.0, None);
        assert_eq!(p.clips.len(), 3);
        delete(&mut p, &[a], true);
        let mut starts: Vec<f64> = p.clips.iter().map(|c| c.start).collect();
        starts.sort_by(|x, y| x.partial_cmp(y).unwrap());
        assert_eq!(starts, vec![0.0, 6.0]);
    }
    #[test]
    fn split_keeps_animation() {
        use crate::anim::{Chan, Prop};
        let mut p = Project::default(); // 30 fps
        let a = clip(&mut p, 0, 0.0, 10.0);
        let ch = Chan::Clip(Prop::Opacity);
        let c = p.clip_mut(a).unwrap();
        c.toggle_anim(ch, 0);
        c.set_value(ch, 299, 0.0);
        let before: Vec<f32> = (0..300).map(|f| p.clip(a).unwrap().value(ch, f as f64)).collect();
        let tail = split_at(&mut p, 4.0, None)[0];
        for f in 0..300 {
            let t = f as f64 / 30.0;
            let c = p.clips.iter().find(|c| c.active_at(t)).unwrap();
            assert!((c.value(ch, c.local_frame(t, 30.0)) - before[f]).abs() < 1e-5, "frame {f}");
        }
        assert!(p.clip(tail).unwrap().animated(ch));
    }
    /// What App::split does: cut what split_targets picks. Returns the new right-hand clips.
    fn split_clips(p: &mut Project, t: f64, sel: &[u32], linked: bool) -> Vec<u32> {
        let ids = split_targets(p, t, sel, linked);
        if ids.is_empty() { return Vec::new(); }
        split_at(p, t, Some(&ids))
    }

    /// A video clip on V1 with its linked audio on A1 (like an imported phone video).
    fn linked_pair(p: &mut Project, s: f64, d: f64) -> (u32, u32) {
        let link = p.alloc_link();
        let v = clip(p, 0, s, d);
        let id = p.alloc_id();
        let mut a = Clip::new(id, ClipKind::Audio, 1, s, d);
        a.link = link;
        p.clips.push(a);
        p.clip_mut(v).unwrap().link = link;
        (v, id)
    }

    #[test]
    fn razor_cuts_everything_and_rebases_keyframes() {
        use crate::anim::{Chan, Prop};
        let mut p = Project::default(); // 30 fps, V1 = track 0, A1 = track 1
        let (v, a) = linked_pair(&mut p, 0.0, 10.0);
        let v2 = p.add_track(false, false);
        let title = clip(&mut p, v2, 2.0, 6.0);
        // zoom keyframes at frames 0, 150 and 299; an effect parameter keyed at 200
        let ch = Chan::Clip(Prop::Scale);
        {
            let c = p.clip_mut(v).unwrap();
            c.toggle_anim(ch, 0);
            c.set_value(ch, 150, 2.0);
            c.set_value(ch, 299, 3.0);
            c.fx.push(Effect::new(FxKind::Blur));
            c.toggle_anim(Chan::Fx(0, 0), 200);
            c.fade_in = 0.5;
            c.fade_out = 1.0;
            c.fade_out_gl = Some("cube".into());
        }
        let before: Vec<f32> = (0..300).map(|f| p.clip(v).unwrap().value(ch, f as f64)).collect();
        // nothing selected: every clip under 4 s on unlocked, visible tracks is cut
        let tails = split_clips(&mut p, 4.0, &[], true);
        assert_eq!(tails.len(), 3);
        assert_eq!(p.clips.len(), 6);
        let head = p.clip(v).unwrap();
        let tail = p.clips.iter().find(|c| c.track == 0 && c.id != v).unwrap();
        assert!((head.dur - 4.0).abs() < 1e-9 && (tail.start - 4.0).abs() < 1e-9 && (tail.src_in - 4.0).abs() < 1e-9);
        // the right half's keyframes are re-based: frame 150 of the clip is frame 30 of the tail
        assert!(tail.keys(ch).iter().any(|k| k.t == 30));
        assert!(tail.keys(ch).iter().any(|k| k.t == 179));
        assert!(tail.keys(Chan::Fx(0, 0)).iter().any(|k| k.t == 80));
        assert_eq!(tail.fx.len(), 1);
        for f in 0..300 {
            let t = f as f64 / 30.0;
            let c = p.clips.iter().find(|c| c.track == 0 && c.active_at(t)).unwrap();
            assert!((c.value(ch, c.local_frame(t, 30.0)) - before[f]).abs() < 1e-4, "frame {f}");
        }
        // no transition at the cut; the outer ones stay
        assert_eq!((head.fade_in, head.fade_out, head.fade_out_gl.is_none()), (0.5, 0.0, true));
        assert_eq!((tail.fade_in, tail.fade_out, tail.fade_out_gl.as_deref()), (0.0, 1.0, Some("cube")));
        // linked video + audio: heads share the old link, tails share a new one
        let a_head = p.clip(a).unwrap();
        let a_tail = p.clips.iter().find(|c| c.track == 1 && c.id != a).unwrap();
        assert_eq!(head.link, a_head.link);
        assert_eq!(tail.link, a_tail.link);
        assert_ne!(head.link, tail.link);
        assert!((a_tail.start - 4.0).abs() < 1e-9);
        assert!(p.clip(title).is_some_and(|c| (c.dur - 2.0).abs() < 1e-9));
    }

    #[test]
    fn split_selected_only_with_links_and_skips_locked() {
        let mut p = Project::default();
        let (v, a) = linked_pair(&mut p, 0.0, 10.0);
        let v2 = p.add_track(false, false);
        let other = clip(&mut p, v2, 0.0, 10.0);
        // selected video crossing the cut: only it and its linked audio are cut
        let tails = split_clips(&mut p, 5.0, &[v], true);
        assert_eq!(tails.len(), 2);
        assert!(p.clip(other).is_some_and(|c| (c.dur - 10.0).abs() < 1e-9));
        assert!(p.clip(a).is_some_and(|c| (c.dur - 5.0).abs() < 1e-9));
        // linked selection off: only the selected clip
        let tails = split_clips(&mut p, 2.0, &[v], false);
        assert_eq!(tails.len(), 1);
        assert!(p.clip(a).is_some_and(|c| (c.dur - 5.0).abs() < 1e-9));
        // a selection that doesn't cross the cut falls back to the razor; locked tracks stay whole
        p.tracks[v2].lock = true;
        let tails = split_clips(&mut p, 7.0, &[v], true);
        assert_eq!(tails.len(), 2); // the right halves on V1 and A1
        assert!(p.clip(other).is_some_and(|c| (c.dur - 10.0).abs() < 1e-9));
        // hidden tracks aren't razored on their own, but a linked partner there is cut with its pair
        p.tracks[0].hide = true;
        assert_eq!(split_targets(&p, 8.0, &[], true).len(), 2);
        for c in p.clips.iter_mut() { c.link = 0; }
        let ids = split_targets(&p, 8.0, &[], true);
        assert_eq!(ids.len(), 1);
        assert_eq!(p.clip(ids[0]).unwrap().track, 1);
    }

    #[test]
    fn edit_points_skip_locked_tracks() {
        let mut p = Project::default();
        clip(&mut p, 0, 0.0, 4.0);
        let v2 = p.add_track(false, false);
        clip(&mut p, v2, 1.0, 1.5);
        p.tracks[v2].lock = true;
        assert_eq!(edit_points(&p), vec![0.0, 4.0]);
    }

    #[test]
    fn overwrite_middle() {
        let mut p = Project::default();
        clip(&mut p, 0, 0.0, 10.0);
        overwrite_region(&mut p, 0, 3.0, 5.0, &[]);
        assert_eq!(p.clips.len(), 2);
        let total: f64 = p.clips.iter().map(|c| c.dur).sum();
        assert!((total - 8.0).abs() < 1e-9);
    }

    #[test]
    fn attributes_go_to_the_right_clips() {
        let mut p = Project::default();
        let (a, b, s, locked) = (clip(&mut p, 0, 0.0, 2.0), clip(&mut p, 0, 2.0, 2.0), clip(&mut p, 1, 0.0, 2.0), clip(&mut p, 0, 4.0, 1.0));
        p.clip_mut(s).unwrap().kind = ClipKind::Audio;
        let t = p.add_track(false, true);
        p.tracks[t].lock = true;
        p.clip_mut(locked).unwrap().track = t;
        let c = p.clip_mut(a).unwrap();
        (c.zoom, c.opacity, c.crop[0], c.flip[0]) = (2.0, 0.5, 0.25, true);
        c.fx.push(Effect::new(FxKind::Blur));
        c.keys_mut(Chan::Clip(Prop::Scale)).unwrap().push(serde_json::from_str(r#"{"t":3,"v":1.5}"#).unwrap());
        let from = vec![p.clip(a).unwrap().clone()];
        let all = Attributes { effects: true, transform: true, crop: true, opacity: true, volume: true };
        // sound has nothing to take from a picture, the locked clip stays as it is
        assert_eq!(paste_attributes(&mut p, &from, &[b, s, locked], all), 1);
        let c = p.clip(b).unwrap();
        assert_eq!((c.zoom, c.opacity, c.crop[0], c.flip[0], c.fx.len(), c.start), (2.0, 0.5, 0.25, true, 1, 2.0));
        assert_eq!(c.keys(Chan::Clip(Prop::Scale)).len(), 1);
        assert_eq!((p.clip(locked).unwrap().zoom, p.clip(s).unwrap().volume), (1.0, 1.0));
        // only what was chosen, and pasting again doesn't double keyframes
        let some = Attributes { effects: false, crop: false, opacity: false, ..all };
        p.clip_mut(b).unwrap().opacity = 0.9;
        assert_eq!(paste_attributes(&mut p, &from, &[b], some), 1);
        let c = p.clip(b).unwrap();
        assert_eq!((c.opacity, c.anim.len(), c.keys(Chan::Clip(Prop::Scale)).len()), (0.9, 1, 1));
    }

    #[test]
    fn pasted_clips_keep_their_distance_and_get_new_links() {
        let mut p = Project::default();
        let (a, s, b) = (clip(&mut p, 0, 1.0, 1.0), clip(&mut p, 1, 1.0, 1.0), clip(&mut p, 0, 3.0, 1.0));
        p.clip_mut(s).unwrap().kind = ClipKind::Audio;
        for i in [a, s] { p.clip_mut(i).unwrap().link = 7; }
        p.next_link = 8;
        let mut from: Vec<Clip> = [a, s, b].iter().map(|i| p.clip(*i).unwrap().clone()).collect();
        let ids = paste_clips(&mut p, &from, 3.5);
        let c: Vec<&Clip> = ids.iter().map(|i| p.clip(*i).unwrap()).collect();
        assert_eq!((c[0].start, c[1].start, c[2].start), (3.5, 3.5, 5.5));
        assert!(c[0].link == c[1].link && c[0].link != 7 && c[0].link != 0 && c[2].link == 0);
        assert_eq!(p.clip(b).unwrap().dur, 0.5); // made room
        // its track is gone or locked: another one, or a new one
        from[0].track = 99;
        p.tracks[0].lock = true;
        let ids = paste_clips(&mut p, &from[..1], 0.0);
        assert_eq!((p.clip(ids[0]).unwrap().track, p.tracks.len()), (2, 3));
    }

    #[test]
    fn markers_stay_on_frames_and_in_order() {
        let mut p = Project { fps: 30.0, ..Default::default() };
        for t in [2.0, 1.0, 1.001, f64::NAN, -1.0] { p.markers.push(Marker { t, name: String::new(), color: 9 }); }
        p.sanitize(0);
        assert_eq!(p.markers.iter().map(|m| (m.t, m.color)).collect::<Vec<_>>(), [(1.0, 1), (2.0, 1)]);
        assert!(p.marker_at(1.01).is_some() && p.marker_at(1.1).is_none());
        p.markers[0].t = 31.0 / 30.0;
        set_fps(&mut p, 24.0);
        assert_eq!(p.markers[0].t, 25.0 / 24.0);
        // a project without markers is written as before
        p.markers.clear();
        assert!(!String::from_utf8(p.to_json().unwrap()).unwrap().contains("markers"));
    }
}

#[cfg(test)]
mod track_tests {
    use super::*;
    #[test]
    fn compact_keeps_used_and_base() {
        let mut p = Project::default();
        let v2 = p.add_track(false, false);
        let _v3 = p.add_track(false, false);
        let mut c = Clip::new(1, ClipKind::Video, v2, 0.0, 1.0);
        c.id = p.alloc_id();
        p.clips.push(c);
        p.compact_tracks();
        assert_eq!(p.tracks.len(), 3); // V1, A1, V2(used)
        assert_eq!(p.tracks[p.clips[0].track].name, "Video 2");
    }

    fn two_clips(link: bool) -> Project {
        let mut p = Project::default();
        for (id, start, dur) in [(1, 1.0, 2.0), (2, 3.0, 1.0)] {
            let mut v = Clip::new(id, ClipKind::Video, 0, start, dur);
            v.src_in = 5.0;
            let mut a = Clip::new(id + 10, ClipKind::Audio, 1, start, dur);
            a.src_in = 5.0;
            if link { v.link = id; a.link = id; }
            p.clips.push(v);
            p.clips.push(a);
        }
        p.next_id = 20;
        p.next_link = 5;
        p
    }

    #[test]
    fn slower_clip_keeps_its_source_and_moves_the_rest() {
        let mut p = two_clips(true);
        let end = p.clip(1).unwrap().src_at(3.0);
        set_speed(&mut p, &[1, 11], 0.25);
        for id in [1, 11] {
            let c = p.clip(id).unwrap();
            assert!((c.start - 1.0).abs() < 1e-9 && (c.dur - 8.0).abs() < 1e-9);
            assert!((c.src_at(c.end()) - end).abs() < 1e-9);
        }
        for id in [2, 12] { assert!((p.clip(id).unwrap().start - 9.0).abs() < 1e-9, "moved once"); }
        set_speed(&mut p, &[1, 11], 1.0);
        assert!((p.clip(1).unwrap().dur - 2.0).abs() < 1e-9 && (p.clip(12).unwrap().start - 3.0).abs() < 1e-9);
    }

    #[test]
    fn odd_speeds_stay_on_frames_and_inside_the_source() {
        for s in [0.05, 0.13, 0.333, 0.7, 1.5, 3.0, 7.7] {
            let mut p = two_clips(false);
            set_speed(&mut p, &[1], s);
            let c = p.clip(1).unwrap();
            assert!((c.dur * 30.0 - (c.dur * 30.0).round()).abs() < 1e-6, "{s}");
            assert!(c.src_at(c.end()) <= 7.0 + 1e-9, "{s}");
            assert!((p.clip(2).unwrap().start - c.end()).abs() < 1e-9 && (p.clip(12).unwrap().start - 3.0).abs() < 1e-9);
        }
    }

    #[test]
    fn cuts_in_a_slow_clip_continue_the_picture() {
        let mut p = two_clips(false);
        set_speed(&mut p, &[1], 0.5);
        let at = |p: &Project, t: f64| p.clips.iter().find(|c| c.track == 0 && c.active_at(t)).map(|c| c.src_at(t));
        let before: Vec<_> = (0..130).map(|f| at(&p, 1.0 + f as f64 / 30.0)).collect();
        split_at(&mut p, 2.5, None);
        let after: Vec<_> = (0..130).map(|f| at(&p, 1.0 + f as f64 / 30.0)).collect();
        for (a, b) in before.iter().zip(&after) { assert!((a.unwrap() - b.unwrap()).abs() < 1e-9); }
        overwrite_region(&mut p, 0, 3.0, 4.0, &[]);
        assert!((at(&p, 4.0).unwrap() - before[90].unwrap()).abs() < 1e-9);
        overwrite_region(&mut p, 0, 0.0, 1.5, &[]);
        assert!((at(&p, 1.5).unwrap() - before[15].unwrap()).abs() < 1e-9);
    }

    #[test]
    fn locked_tracks_keep_their_speed() {
        let mut p = two_clips(true);
        p.tracks[1].lock = true;
        set_speed(&mut p, &[1, 11], 0.5);
        assert!(p.clip(11).unwrap().speed == 1.0 && (p.clip(12).unwrap().start - 3.0).abs() < 1e-9);
        assert!((p.clip(2).unwrap().start - 5.0).abs() < 1e-9);
    }

    #[test]
    fn frame_rate_change_keeps_time_and_neighbours() {
        let mut p = two_clips(true);
        set_fps(&mut p, 60.0);
        assert!((p.clip(1).unwrap().start - 1.0).abs() < 1e-9 && (p.clip(2).unwrap().end() - 4.0).abs() < 1e-9);
        for f in [24000.0 / 1001.0, 25.0, 60000.0 / 1001.0] {
            set_fps(&mut p, f);
            let (a, b) = (p.clip(1).unwrap(), p.clip(2).unwrap());
            assert!((a.end() - b.start).abs() < 1e-9, "no gap at {f}");
            assert!((a.start - 1.0).abs() < 0.1);
        }
    }

    #[test]
    fn old_projects_play_at_normal_speed() {
        let c: Clip = {
            let mut v = serde_json::to_value(Clip::new(1, ClipKind::Video, 0, 0.0, 1.0)).unwrap();
            v.as_object_mut().unwrap().remove("speed");
            v.as_object_mut().unwrap().remove("smooth");
            serde_json::from_value(v).unwrap()
        };
        assert!(c.speed == 1.0 && c.smooth == Smooth::Off);
    }
}
