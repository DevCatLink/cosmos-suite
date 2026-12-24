//! Icon motion after OpenTaskbar (magnification, hop, bounce, swing, appear, vanish,
//! press squish). The curves are ported from OpenTaskbar's `dock/effects.rs` and
//! `dock/layout/sizing.rs` (MIT License, Copyright (c) 2026 OpenTaskbar contributors), so the
//! icons move exactly like there. Distances are points; `Pose` is what an effect adds in one frame.
//! Times are egui seconds (f64), so everything is driven by the bar's own clock.

use crate::config::{AppearAnim, AppearEffect, EventAnim, IconEffect, Motion, VanishAnim, VanishEffect};

/// Heights of a 100 % jump for each event (OpenTaskbar's stock values).
pub const MOUSEOVER_JUMP: f32 = 8.0;
pub const LAUNCH_JUMP: f32 = 13.0;
pub const RESTORE_JUMP: f32 = 3.0;
pub const ATTENTION_JUMP: f32 = 6.5;
/// Rest between two plays of the attention effect.
pub const ATTENTION_PAUSE: f64 = 0.95;
/// Share of the magnified growth that widens the icon's slot (the bar grows with it).
pub const SLOT_EXPANSION: f32 = 0.95;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Away from the screen edge (up), points.
    pub lift: f32,
    /// Along the bar, points.
    pub shift: f32,
    /// Towards the screen edge, as a fraction of the icon size.
    pub sink: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub angle_deg: f32,
    pub opacity: f32,
}

impl Pose {
    pub const REST: Pose = Pose { lift: 0.0, shift: 0.0, sink: 0.0, scale_x: 1.0, scale_y: 1.0, angle_deg: 0.0, opacity: 1.0 };

    /// Two effects on one icon at the same time.
    pub fn combine(self, o: Pose) -> Pose {
        Pose {
            lift: self.lift + o.lift, shift: self.shift + o.shift, sink: self.sink + o.sink,
            scale_x: self.scale_x * o.scale_x, scale_y: self.scale_y * o.scale_y,
            angle_deg: self.angle_deg + o.angle_deg, opacity: self.opacity * o.opacity,
        }
    }

    fn scaled(s: f32) -> Pose { Pose { scale_x: s, scale_y: s, ..Pose::REST } }
}

fn parabolic_arc(u: f32, peak: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    4.0 * peak * u * (1.0 - u)
}

/// Two-arc launch bounce: a 13 pt jump for the first 62 %, then a 4.8 pt rebound.
pub fn launch_bounce(t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 || t >= 1.0 { 0.0 } else if t < 0.62 { parabolic_arc(t / 0.62, 13.0) } else { parabolic_arc((t - 0.62) / 0.38, 4.8) }
}

/// One 3 pt hop.
pub fn restore_hop(t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 || t >= 1.0 { 0.0 } else { parabolic_arc(t, 3.0) }
}

pub fn cubic_ease_out(t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// One play of `a` at normalized time `t`; starts and ends at rest. `jump` is the 100 % height.
pub fn effect_pose(a: &EventAnim, jump: f32, t: f32) -> Pose {
    use std::f32::consts::{PI, TAU};
    if !t.is_finite() || t <= 0.0 || t >= 1.0 { return Pose::REST; }
    let s = a.strength as f32 / 100.0;
    let decay = 1.0 - t;
    match a.effect {
        IconEffect::None => Pose::REST,
        IconEffect::Hop => Pose { lift: restore_hop(t) / 3.0 * jump * s, ..Pose::REST },
        IconEffect::Bounce => Pose { lift: launch_bounce(t) / 13.0 * jump * s, ..Pose::REST },
        IconEffect::Pulse => Pose::scaled(1.0 + 0.25 * s * (PI * t).sin()),
        IconEffect::Swing => Pose { angle_deg: 22.0 * s * (TAU * 2.0 * t).sin() * decay, ..Pose::REST },
        IconEffect::Spin => {
            // whole turns only, so the icon always lands upright
            let turns = (a.strength / 100).max(1) as f32;
            Pose { angle_deg: 360.0 * turns * (t * t * (3.0 - 2.0 * t)), ..Pose::REST }
        }
        IconEffect::Jelly => {
            let w = 0.22 * s * (TAU * 2.0 * t).sin() * decay;
            Pose { scale_x: (1.0 + w).max(0.1), scale_y: (1.0 - w).max(0.1), ..Pose::REST }
        }
        IconEffect::Shake => Pose { shift: 6.0 * s * (TAU * 4.0 * t).sin() * decay, ..Pose::REST },
        IconEffect::Blink => Pose { opacity: 1.0 - (0.45 * s).min(0.9) * (TAU * t).sin().abs(), ..Pose::REST },
    }
}

fn play_s(a: &EventAnim) -> f64 { a.duration_ms.max(1) as f64 / 1000.0 }

/// How long all plays of an event take, pauses included (0 for None).
pub fn event_total(a: &EventAnim, pause: f64) -> f64 {
    if a.effect == IconEffect::None { 0.0 } else { (play_s(a) + pause) * a.repeat.max(1) as f64 }
}

/// Pose `elapsed` seconds into an event, or None once it has played out.
pub fn event_pose(a: &EventAnim, jump: f32, pause: f64, elapsed: f64) -> Option<Pose> {
    if elapsed < 0.0 || elapsed >= event_total(a, pause) { return None; }
    let into = elapsed % (play_s(a) + pause);
    Some(effect_pose(a, jump, (into / play_s(a)) as f32))
}

/// A new icon arriving, at linear progress `p` (1 = at rest).
pub fn appear_pose(a: &AppearAnim, p: f32) -> Pose {
    let p = p.clamp(0.0, 1.0);
    if p >= 1.0 { return Pose::REST; }
    let s = a.strength as f32 / 100.0;
    let eased = cubic_ease_out(p);
    let fade_in = (p * 1.4).clamp(0.0, 1.0);
    let grown = (1.0 - 0.55 * s * (1.0 - eased)).max(0.0);
    match a.effect {
        AppearEffect::None => Pose::REST,
        AppearEffect::GrowRise => Pose { lift: -8.0 * s * (1.0 - eased), opacity: fade_in, ..Pose::scaled(grown) },
        AppearEffect::Fade => Pose { opacity: eased, ..Pose::REST },
        AppearEffect::Pop => {
            // overshoots past full size before settling ("ease out back")
            let o = 1.7 * s;
            let u = p - 1.0;
            let back = 1.0 + (o + 1.0) * u * u * u + o * u * u;
            Pose { opacity: (p * 2.0).clamp(0.0, 1.0), ..Pose::scaled((0.3 + 0.7 * back).max(0.0)) }
        }
        AppearEffect::Spin => Pose { angle_deg: -360.0 * (1.0 - eased), opacity: fade_in, ..Pose::scaled(grown) },
    }
}

/// An icon leaving the bar, at close progress `c` (1 = gone).
pub fn vanish_pose(a: &VanishAnim, c: f32) -> Pose {
    let c = c.clamp(0.0, 1.0);
    let s = a.strength as f32 / 100.0;
    let remaining = 1.0 - c;
    let fade_out = 1.0 - c * c;
    match a.effect {
        VanishEffect::None => Pose { opacity: 0.0, ..Pose::REST },
        VanishEffect::ShrinkFade => Pose { sink: 0.22 * s * c, opacity: fade_out, ..Pose::scaled(remaining) },
        VanishEffect::Fade => Pose { opacity: remaining, ..Pose::REST },
        VanishEffect::Drop => Pose { sink: 1.2 * s * c, opacity: fade_out, ..Pose::scaled(1.0 - 0.3 * c) },
        VanishEffect::Spin => Pose { angle_deg: 360.0 * c, opacity: fade_out, ..Pose::scaled(remaining) },
    }
}

/// The dip a pinned icon makes when its last window closes (it stays in the bar).
pub fn pinned_close_pose(a: &VanishAnim, c: f32) -> Pose {
    if a.effect == VanishEffect::None { return Pose::REST; }
    let s = a.strength as f32 / 100.0;
    let pulse = (c.clamp(0.0, 1.0) * std::f32::consts::PI).sin().max(0.0);
    Pose { sink: 0.08 * s * pulse, ..Pose::scaled((1.0 - 0.16 * s * pulse).max(0.0)) }
}

pub fn appear_s(a: &AppearAnim) -> f64 { if a.effect == AppearEffect::None { 0.0 } else { a.duration_ms.max(1) as f64 / 1000.0 } }
pub fn vanish_s(a: &VanishAnim) -> f64 { if a.effect == VanishEffect::None { 0.0 } else { a.duration_ms.max(1) as f64 / 1000.0 } }

/// Raised-cosine falloff: 1 at the pointer, 0 at and beyond `radius`.
pub fn falloff(distance: f32, radius: f32) -> f32 {
    if !distance.is_finite() || !radius.is_finite() || radius <= 0.0 { return 0.0; }
    let d = distance.abs();
    if d >= radius { 0.0 } else { (1.0 + (std::f32::consts::PI * d / radius).cos()) / 2.0 }
}

/// Reach of the magnification for slots `stride` points apart (OpenTaskbar's free-dock radius).
pub fn magnify_radius(stride: f32, range_pct: u32) -> f32 {
    110.0_f32.max(stride * 2.8) * range_pct as f32 / 100.0
}

/// Target scale of an icon whose centre is `distance` points from the pointer.
pub fn magnify_target(m: &Motion, distance: f32, stride: f32) -> f32 {
    let max = m.magnify_size as f32 / 100.0;
    if !m.magnify || max <= 1.0 { return 1.0; }
    1.0 + (max - 1.0) * falloff(distance, magnify_radius(stride, m.magnify_range))
}

/// Lift of a magnified icon: full `magnify_lift` at the peak, none at rest, never past `headroom`.
pub fn magnify_lift(m: &Motion, scale: f32, headroom: f32) -> f32 {
    let max = m.magnify_size as f32 / 100.0;
    if max <= 1.0 { return 0.0; }
    (m.magnify_lift as f32 * ((scale - 1.0) / (max - 1.0)).clamp(0.0, 1.0)).min(headroom.max(0.0))
}

/// Seconds the scale needs to follow the pointer (OpenTaskbar's spring, sped up by `magnify_speed`).
pub fn magnify_follow_s(m: &Motion, hovering: bool) -> f32 {
    let base = if hovering { 0.09 } else { 0.22 };
    base / (m.magnify_speed.max(10) as f32 / 100.0)
}

/// Scale of a held icon and the first squish after the click (press depth 14 = stock feel).
pub fn press_scale(depth: u32) -> f32 { 1.0 - depth.min(25) as f32 / 100.0 }

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Motion { Motion::default() }

    #[test]
    fn motion_is_off_until_switched_on_with_tuned_values() {
        let m = m();
        assert!(!m.enabled && m.magnify);
        assert_eq!((m.magnify_size, m.magnify_range, m.magnify_speed, m.magnify_lift, m.press_depth), (130, 80, 120, 6, 14));
        assert_eq!((m.mouseover.effect, m.mouseover.strength, m.mouseover.duration_ms, m.mouseover.repeat), (IconEffect::Hop, 150, 600, 2));
        assert_eq!((m.launch.effect, m.launch.duration_ms), (IconEffect::Bounce, 680));
        assert_eq!((m.restore.effect, m.restore.duration_ms), (IconEffect::Hop, 260));
        assert_eq!((m.attention.effect, m.attention.repeat), (IconEffect::Swing, 3));
        assert_eq!((m.appear.effect, m.appear.duration_ms), (AppearEffect::GrowRise, 220));
        assert_eq!((m.vanish.effect, m.vanish.duration_ms), (VanishEffect::ShrinkFade, 240));
    }

    #[test]
    fn every_effect_starts_and_ends_at_rest() {
        for e in [IconEffect::Hop, IconEffect::Bounce, IconEffect::Pulse, IconEffect::Swing, IconEffect::Jelly, IconEffect::Shake, IconEffect::Blink] {
            let a = EventAnim { effect: e, strength: 100, duration_ms: 500, repeat: 1 };
            assert_eq!(effect_pose(&a, 8.0, 0.0), Pose::REST, "{e:?}");
            assert_eq!(effect_pose(&a, 8.0, 1.0), Pose::REST, "{e:?}");
            assert_eq!(effect_pose(&a, 8.0, f32::NAN), Pose::REST, "{e:?}");
        }
    }

    #[test]
    fn hover_hop_peaks_at_jump_times_strength() {
        let a = m().mouseover;
        let p = effect_pose(&a, MOUSEOVER_JUMP, 0.5);
        assert!((p.lift - 12.0).abs() < 1e-4, "{}", p.lift); // 8 pt × 150 %
    }

    #[test]
    fn launch_bounce_has_two_arcs() {
        assert!((launch_bounce(0.31) - 13.0).abs() < 1e-3);
        assert!((launch_bounce(0.81) - 4.8).abs() < 1e-3);
        assert_eq!(launch_bounce(0.62), 0.0);
    }

    #[test]
    fn events_end_after_all_plays() {
        let a = m().mouseover; // 2 × 0.6 s
        assert!((event_total(&a, 0.0) - 1.2).abs() < 1e-9);
        assert!(event_pose(&a, 8.0, 0.0, 0.9).is_some());
        assert!(event_pose(&a, 8.0, 0.0, 1.2).is_none());
        let at = m().attention; // 3 × (0.55 + 0.95 pause)
        assert!((event_total(&at, ATTENTION_PAUSE) - 4.5).abs() < 1e-9);
        assert_eq!(event_pose(&at, 6.5, ATTENTION_PAUSE, 0.8), Some(Pose::REST)); // in the pause
    }

    #[test]
    fn magnify_peaks_under_pointer_and_fades_with_distance() {
        let m = m();
        assert!((magnify_target(&m, 0.0, 44.0) - 1.3).abs() < 1e-5);
        let r = magnify_radius(44.0, 80); // max(110, 123.2) × 0.8
        assert!((r - 98.56).abs() < 1e-3);
        assert_eq!(magnify_target(&m, r, 44.0), 1.0);
        let mid = magnify_target(&m, r / 2.0, 44.0);
        assert!((mid - 1.15).abs() < 1e-5);
        let off = Motion { magnify: false, ..m };
        assert_eq!(magnify_target(&off, 0.0, 44.0), 1.0);
    }

    #[test]
    fn magnify_lift_follows_scale_within_headroom() {
        let m = m();
        assert!((magnify_lift(&m, 1.3, 20.0) - 6.0).abs() < 1e-5);
        assert_eq!(magnify_lift(&m, 1.0, 20.0), 0.0);
        assert_eq!(magnify_lift(&m, 1.3, 2.0), 2.0);
    }

    #[test]
    fn appear_and_vanish_end_where_they_should() {
        let m = m();
        assert_eq!(appear_pose(&m.appear, 1.0), Pose::REST);
        assert_eq!(appear_pose(&m.appear, 0.0).opacity, 0.0);
        let gone = vanish_pose(&m.vanish, 1.0);
        assert_eq!((gone.opacity, gone.scale_x), (0.0, 0.0));
        assert_eq!(pinned_close_pose(&m.vanish, 0.0), Pose::REST);
    }

    #[test]
    fn config_without_motion_gets_the_defaults_and_previews() {
        let c: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.motion, Motion::default());
        assert!(c.window_previews);
        let partial: Motion = serde_json::from_str(r#"{"magnify":false}"#).unwrap();
        assert!(!partial.magnify && partial.magnify_size == 130);
    }
}
